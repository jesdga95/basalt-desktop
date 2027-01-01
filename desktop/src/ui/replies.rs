use super::{
    select::{Place, selectable},
    shell::*,
    step_row::*,
    *,
};
use basalt_desktop::entry::Suggestion;
use std::ops::Range;

/// The label in a suggest_config card's bar: "Engine", "Server", or "Model" for a model entry.
fn config_card_label(target: &str) -> String {
    match target {
        "engine" => "Engine",
        "server" => "Server",
        _ => "Model",
    }
    .into()
}

/// A notice after an answer: nothing of the reply before it, and the reply it may start is one of its own.
fn apart(turns: &[V], at: usize) -> bool {
    let answered = |t: &V| t["role"] != "tool" && list(&t["tool_calls"]).is_empty();
    turns[at]["role"] == "notice" && at.checked_sub(1).is_none_or(|before| answered(&turns[before]))
}
pub(super) fn groups(turns: &[V]) -> impl Iterator<Item = Range<usize>> + '_ {
    let mut at = 0;
    std::iter::from_fn(move || {
        let start = at;
        // a question or a summary of earlier messages stands alone; the reply is what follows a question
        let alone = matches!(turns.get(at)?["role"].as_str(), Some("user" | "summary")) || apart(turns, at);
        at += 1;
        if !alone {
            while at < turns.len()
                && !matches!(turns[at]["role"].as_str(), Some("user" | "summary"))
                && !apart(turns, at)
            {
                at += 1;
            }
        }
        Some(start..at)
    })
}

pub(super) enum Item<'a> {
    Thought(&'a str, usize, bool),
    /// What the model said on the way, and the turn it said it on.
    Note(&'a str, usize),
    Step(&'a V, &'a V),
    /// A command in the background ended.
    Notice(&'a V),
}
impl Item<'_> {
    fn waits(&self) -> bool {
        matches!(self,Self::Step(_,r) if r["pending"].is_object() && r["decided"].is_null())
    }
}
#[derive(Default)]
pub(super) struct Reply<'a> {
    fold: Vec<Item<'a>>,
    waiting: Vec<Item<'a>>,
    answer: Option<usize>,
    pub(super) thinking: bool,
    tools: usize,
}
fn plan(group: &[V], live: bool) -> Reply<'_> {
    let mut reply = Reply::default();
    let results: HashMap<_, _> =
        group.iter().filter(|t| t["role"] == "tool").filter_map(|t| Some((t["tool_call_id"].as_str()?, t))).collect();
    for (i, t) in group.iter().enumerate().filter(|(_, t)| t["role"] == "assistant" || t["role"] == "notice") {
        if t["role"] == "notice" {
            reply.fold.push(Item::Notice(t));
            continue;
        }
        let calls = list(&t["tool_calls"]);
        let (reason, body, _) = markdown::split(text(&t["reasoning"]), text(&t["content"]));
        if !reason.is_empty() {
            reply.thinking = live && i + 1 == group.len() && body.is_empty() && calls.is_empty();
            reply.fold.push(Item::Thought(reason, i, reply.thinking));
        }
        // what leads up to an open question is to be read before it is answered
        let asks = !live
            && !body.trim().is_empty()
            && group[i + 1..].iter().all(|r| r["role"] == "tool")
            && group[i + 1..].iter().any(|r| r["ask"].is_object() && r["ask"]["answer"].is_null());
        if i + 1 == group.len() && calls.is_empty() || asks || t["error"].is_string() || t["stopped"] == true {
            reply.answer = Some(i);
        } else if !body.trim().is_empty() {
            reply.fold.push(Item::Note(body, i));
        }
        for call in calls {
            reply.tools += 1;
            let result = results.get(text(&call["id"])).copied().unwrap_or(&V::Null);
            let item = Item::Step(call, result);
            if item.waits() {
                reply.waiting.push(item);
            } else {
                reply.fold.push(item);
            }
        }
    }
    reply
}
const ASKING: u32 = 0xd9a35a;
/// The turn is held for the person's decision: it must not look idle, so it says who it waits for.
fn waiting_label() -> Div {
    row()
        .gap(px(8.))
        .items_center()
        .child(steps::pulsing_hexagon(ASKING, 10., 11.))
        .child(label("Waiting for you", 13., ASKING).line_height(px(20.15)))
}
/// Why a reply waits to be asked for again, or why its first text was replaced. The Agent words it.
fn retry_line(retry: &V) -> Option<Div> {
    let why = text(&retry["why"]);
    let line = row()
        .gap(px(8.))
        .items_center()
        .debug_selector(|| "reply-retry".into())
        .when(retry["waiting"] == true, |d| d.child(steps::spinner()))
        .child(label(why.to_owned(), 13., SOFT).line_height(px(20.15)));
    (!why.is_empty()).then_some(line)
}
pub(super) fn thought_text(at: &At, thought: &str, nested: bool, stream: &streaming::Stream) -> Stateful<Div> {
    div()
        .id(SharedString::from(format!("{}/thought", at.key)))
        .max_h(px(240.))
        .overflow_y_scroll()
        .track_scroll(&stream.opened(&at.key))
        .when(nested, |d| d.pl(px(26.)).pt(px(2.)))
        .child(selectable(&at.place, thought.to_owned(), 14., 0x84878e).line_height(px(21.7)))
}

#[derive(Default)]
pub struct ThoughtClock {
    active: Option<(String, usize, Instant)>,
}
impl ThoughtClock {
    pub fn observe(&mut self, s: &mut State, salty: bool) {
        let c = s.conv(salty);
        let current = c
            .turns
            .last()
            .filter(|t| {
                if !c.streaming
                    || !c.writing.is_empty()
                    || t["role"] != "assistant"
                    || !list(&t["tool_calls"]).is_empty()
                {
                    return false;
                }
                let (reason, body, _) = markdown::split(text(&t["reasoning"]), text(&t["content"]));
                !reason.is_empty() && body.is_empty()
            })
            .map(|_| (c.id.clone(), c.turns.len() - 1));
        if self.active.as_ref().map(|(id, i, _)| (id, *i)) == current.as_ref().map(|(id, i)| (id, *i)) {
            return;
        }
        if let Some((id, i, start)) = self.active.take()
            && id == c.id
        {
            s.cache.insert(format!("thought/{salty}/{id}/{i}"), json!(start.elapsed().as_secs_f64()));
        }
        self.active = current.map(|(id, i)| (id, i, Instant::now()));
    }
}

pub(super) fn count(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}
pub(super) fn duration(t: f64) -> String {
    if t > 0. { format!(" for {:.0} s", t.round().max(1.)) } else { String::new() }
}
impl Desktop {
    fn activity_item(&self, a: &Activity, i: usize, cx: &Cx) -> Div {
        let at = a.at.at(i);
        let key = at.key.clone();
        let first_kind = |test: fn(&Item) -> bool| !a.items[..i].iter().any(test);
        match &a.items[i] {
            Item::Step(call, r) => self.tool_row(call, r, at, a, first_kind(|x| matches!(x, Item::Step(..))), cx),
            Item::Note(note, _) => markdown::message(note, &key, at.place, true, cx).pt(px(4.)).pb(px(6.)),
            Item::Notice(t) => self.notice(t, at, a.salty, cx),
            Item::Thought(thought, turn, thinking) => {
                let open = self.s.data(&key) == true;
                let stream = &self.streams[usize::from(a.salty)];
                if !open {
                    stream.closed(&key);
                }
                let t =
                    number(self.s.data(&format!("thought/{}/{}/{}", a.salty, self.s.conv(a.salty).id, a.first + turn)));
                let verb = if *thinking { "Thinking".to_owned() } else { format!("Thought{}", duration(t)) };
                let line = row_label(
                    Step { verb, target: String::new(), symbol: "bulb", meta: String::new(), running: *thinking },
                    a.salty,
                    open,
                    true,
                )
                .when(first_kind(|x| matches!(x, Item::Thought(..))), |d| d.measure("activity-thought", cx));
                col()
                    .flex_none()
                    .min_w_0()
                    .child(toggle(cx, key.clone(), line, open))
                    .when(open, |d| d.child(detail(thought_text(&at, thought, true, stream), cx)))
            }
        }
    }
    fn activity_list(&self, a: &Activity, cx: &Cx) -> Div {
        let mut body =
            col().measure("activity-list", cx).flex_none().min_w_0().gap(px(1.)).pt(px(6.)).pl(px(if a.salty {
                18.
            } else {
                22.
            }));
        if let [Item::Thought(thought, ..)] = a.items {
            let at = At { key: a.at.key.clone(), place: a.at.place.at(0) };
            return body.child(thought_text(&at, thought, false, &self.streams[usize::from(a.salty)]));
        }
        let grouped = a.items.iter().any(|x| matches!(x, Item::Note(..)));
        let mut i = 0;
        while i < a.items.len() {
            let start = i;
            i += 1;
            if grouped && !matches!(a.items[start], Item::Note(..)) {
                while i < a.items.len() && !matches!(a.items[i], Item::Note(..)) {
                    i += 1
                }
            }
            if i == start + 1 {
                body = body.child(self.activity_item(a, start, cx));
                continue;
            }
            let key = format!("{}/run/{start}", a.at.key);
            let open = self.s.data(&key).as_bool().unwrap_or(a.live && i == a.items.len());
            let mut names = vec![];
            let mut tools = 0;
            for item in &a.items[start..i] {
                if let Item::Step(call, r) = item {
                    tools += 1;
                    let name = description(call, r, false, a.salty, "").verb;
                    if !names.contains(&name) {
                        names.push(name)
                    }
                }
            }
            let verb = [(tools, "tool"), (i - start - tools, "thought")]
                .into_iter()
                .filter(|(n, _)| *n > 0)
                .map(|(n, w)| count(n, w))
                .collect::<Vec<_>>()
                .join(", ");
            let line = row_label(
                Step { verb, target: String::new(), symbol: "stack", meta: names.join(", "), running: false },
                a.salty,
                open,
                true,
            );
            body = body.child(col().flex_none().child(toggle(cx, key, line, open)).when(open, |d| {
                d.child(
                    col()
                        .pt(px(1.))
                        .pb(px(4.))
                        .pl(px(26.))
                        .gap(px(1.))
                        .children((start..i).map(|j| self.activity_item(a, j, cx))),
                )
            }));
        }
        body
    }
    /// Where the model's view of the chat starts from a summary: the messages above it are still here to read.
    fn summary_marker(&self, salty: bool, at: usize, place: Place, summary: &str, cx: &Cx) -> Div {
        let key = format!("summary/{salty}/{}/{at}", self.s.conv(salty).id);
        let open = self.s.data(&key) == true;
        let marker = &self.s.conv(salty).turns[at];
        let title = match marker["covers"].as_u64() {
            Some(1) => "Summarized 1 earlier turn".to_owned(),
            Some(n) => format!("Summarized {n} earlier turns"),
            None => "Earlier messages summarized".to_owned(),
        };
        let line = row().group("summary").gap(px(8.)).py(px(2.)).child(arrow(open)).child(
            label(title, 13., SOFT).line_height(px(20.15)).group_hover("summary", |d| d.text_color(rgb(0xe9eaec))),
        );
        col().w_full().flex_none().child(row().child(toggle(cx, key, line, open))).when(open, |d| {
            let text = selectable(&place, summary.to_owned(), 13., SOFT);
            let detail = if marker["mid"] == true {
                "The model keeps the current question with this summary. Earlier messages remain in the chat."
            } else {
                "The model uses this summary in place of earlier messages. You can still read them above."
            };
            d.child(label(detail, 13., SOFT).pl(px(26.)).pt(px(4.)))
                .child(text.line_height(px(20.)).pl(px(26.)).pt(px(4.)))
        })
    }
    /// One row of the transcript: a question, a summary, or a reply with the steps that led to it.
    pub(super) fn transcript_row(&self, salty: bool, range: Range<usize>, width: f32, cx: &Cx) -> Div {
        let c = self.s.conv(salty);
        let first = range.start;
        let group = &c.turns[range.clone()];
        let place = self.selecting[usize::from(salty)].place(first);
        if group[0]["role"] == "summary" {
            return self.summary_marker(salty, first, place, text(&group[0]["content"]), cx);
        }
        if group[0]["role"] == "notice" {
            let at = At { key: format!("notice/{}/{first}", c.id), place };
            return col().w_full().flex_none().child(self.notice(&group[0], at, salty, cx));
        }
        if group[0]["role"] == "user" {
            return self.turn(salty, first, range.end, place, width, cx);
        }
        let live = c.streaming && range.end == c.turns.len();
        let retry = &group[group.len() - 1]["retry"];
        let waits = live && retry["waiting"] == true;
        let writes = live && self.writes(salty);
        // a file being written comes after the thinking, though the turn has no answer yet
        let mut reply = plan(group, live && !writes);
        if live && let Some(i) = reply.answer {
            let t = &group[i];
            let empty = markdown::split(text(&t["reasoning"]), text(&t["content"])).1.is_empty();
            if self.streams[usize::from(salty)].waiting(first + i)
                || (empty && !t["error"].is_string() && t["stopped"] != true)
            {
                reply.answer = None;
            }
        }
        let key = format!("work/{salty}/{}/{first}", c.id);
        let at = At { key: key.clone(), place: place.at(0) };
        // words that lead up to a file stand above it, as they will once the call is there
        if writes && let Some(i) = reply.answer.take() {
            reply.fold.push(Item::Note(markdown::split(text(&group[i]["reasoning"]), text(&group[i]["content"])).1, i));
        }
        let activity = Activity { at, first, salty, live, items: &reply.fold, shows: !salty };
        let mut d = col().w_full().min_w_0().flex_none().gap(px(if salty { 20. } else { 12. }));
        // the line above the steps says so already
        let mut told = false;
        let active = live
            && !waits
            && reply.waiting.is_empty()
            && reply
                .answer
                .is_none_or(|i| markdown::split(text(&group[i]["reasoning"]), text(&group[i]["content"])).1.is_empty());
        if !salty && (active || !reply.fold.is_empty()) {
            // a reply that went on after an answer took both times
            let took = group.iter().filter_map(|t| t["took"].as_f64()).sum();
            let standing = work_view::Standing { active, writes: self.written().filter(|_| writes) };
            told = active;
            d = d.child(self.work_view(&activity, &reply, took, &standing, width, cx));
        } else if !reply.fold.is_empty() {
            let open = self.s.data(&key) == true;
            let steps = reply.fold.iter().filter(|x| !matches!(x, Item::Note(..) | Item::Notice(_))).count();
            let running = reply.fold.iter().rev().find_map(|x| match x {
                Item::Step(call, r) if active && text(&r["content"]).is_empty() => {
                    Some(description(call, r, true, salty, text(&self.s.chat.folder["name"])))
                }
                _ => None,
            });
            let asking = live && !reply.waiting.is_empty();
            let mut line = row().group("activity").gap(px(8.)).min_w_0().py(px(2.)).measure("activity-header", cx);
            if asking {
                line = line
                    .child(waiting_label())
                    .child(label(count(steps, "step"), 13., 0x84878e).flex_none())
                    .child(arrow(open));
            } else if active {
                if running.is_some() {
                    line = line.flex_1();
                }
                let only = matches!(&reply.fold[..], [Item::Thought(..)]);
                line = line
                    .child(steps::spinner())
                    .child(if let Some(step) = running {
                        title_line(step.verb, step.target, 13.).flex_1()
                    } else {
                        label(if reply.thinking { "Thinking" } else { "Working" }, 13., SOFT)
                            .line_height(px(20.15))
                            .group_hover("activity", |d| d.text_color(rgb(0xe9eaec)))
                    })
                    .when(!only, |d| d.child(label(count(steps, "step"), 13., 0x84878e).flex_none()))
                    .child(arrow(open));
            } else {
                let title = if reply.fold.iter().any(|x| matches!(x, Item::Step(..))) {
                    // a reply that went on after an answer took both times
                    let took = group.iter().filter_map(|t| t["took"].as_f64()).sum();
                    format!("Worked{} · {}", duration(took), count(steps, "step"))
                } else {
                    let seconds = reply
                        .fold
                        .iter()
                        .filter_map(|item| match item {
                            Item::Thought(_, i, _) => {
                                Some(number(self.s.data(&format!("thought/{salty}/{}/{}", c.id, first + i))))
                            }
                            _ => None,
                        })
                        .sum();
                    format!("Thought{}", duration(seconds))
                };
                line = line.child(arrow(open)).child(
                    label(title, 13., SOFT)
                        .line_height(px(20.15))
                        .truncate()
                        .group_hover("activity", |d| d.text_color(rgb(0xe9eaec))),
                );
            }
            d = d.child(
                col()
                    .w_full()
                    .flex_none()
                    .min_w_0()
                    .child(row().child(toggle(cx, key.clone(), line, open)))
                    .when(open, |d| d.child(self.activity_list(&activity, cx))),
            );
        }
        if live && !reply.waiting.is_empty() && (!salty || reply.fold.is_empty()) {
            d = d.child(waiting_label());
        }
        for (i, item) in reply.waiting.iter().enumerate() {
            if let Item::Step(call, r) = item {
                let at = At { key: format!("{key}/pending/{i}"), place: place.at(1).at(i) };
                d = d.child(self.tool_row(call, r, at, &activity, false, cx));
            }
        }
        // under the half reply while it waits, and over the one written again
        let retry = retry_line(retry);
        let (over, under) = if waits { (None, retry) } else { (retry, None) };
        d = d.children(over);
        if let Some(i) = reply.answer {
            let mut meta: Vec<String> = text(&group[i]["stats"])
                .split(" · ")
                .filter(|p| !p.is_empty() && !p.ends_with(" tokens"))
                .map(String::from)
                .collect();
            if reply.tools > 0 {
                meta.push(count(reply.tools, "tool call"))
            }
            // each config suggestion the reply made, as the card that saves it, under the answer
            let cards = reply.fold.iter().enumerate().filter_map(|(n, item)| match item {
                Item::Step(call, r)
                    if text(&call["function"]["name"]) == "suggest_config" && r["block"].is_object() =>
                {
                    let edit: V = serde_json::from_str(text(&call["function"]["arguments"])).unwrap_or_default();
                    let card = markdown::code_card(
                        format!("{key}/config/{n}"),
                        place.at(3).at(n),
                        config_card_label(text(&edit["target"])),
                        format!("{:#}", r["block"]),
                        Some(Suggestion::Edit(edit)),
                        cx,
                    );
                    Some(card.mt(px(18.)))
                }
                _ => None,
            });
            let answer = col()
                .w_full()
                .flex_none()
                .min_w_0()
                .child(self.turn(salty, first + i, range.end, place.at(2), width, cx))
                .children(cards)
                .when(salty && !live && !meta.is_empty(), |d| {
                    d.child(label(meta.join(" · "), 13., 0x84878e).mt(px(12.)).line_height(px(20.15)))
                })
                .when(salty && first == 1, |d| d.measure("salty-answer", cx));
            d = d.child(answer);
        } else if salty && live && !waits && reply.fold.is_empty() && reply.waiting.is_empty() && !writes {
            d = d.child(label("Working", 13., SOFT));
        }
        // a small change is told in the line above; a new file is worth watching
        if writes && (self.s.data(&key) == true || !self.writes_change()) {
            d = d.child(self.writing_view(width, told || waits, cx));
        }
        d.children(under)
    }
    /// Ends the thinking of the reply that runs.
    pub(super) fn answer_now(&self, cx: &Cx) -> Div {
        let link =
            div().py(px(2.)).flex_none().measure("answer-now", cx).child(underlined_label("Answer now", 13., SOFT));
        if self.s.chat.answering {
            div().child(link.opacity(0.5))
        } else {
            div().child(action(cx, "answer-now", link, State::answer_now))
        }
    }
    /// The reply that starts shows as much of its work as the last choice was.
    pub(super) fn begin_work(&mut self) {
        let c = &self.s.chat;
        let Some(reply) = groups(&c.turns).last().filter(|_| c.streaming) else { return };
        if c.turns[reply.start]["role"] == "assistant" {
            let key = format!("work/false/{}/{}", c.id, reply.start);
            self.s.begin_work(&key);
        }
    }
    /// A question is sent and nothing of its reply is here yet.
    pub(super) fn working_row(&self) -> Div {
        row().gap(px(8.)).child(steps::spinner()).child(label("Working", 13., SOFT))
    }
}
#[cfg(test)]
mod tests {
    use super::{Item, groups, json, plan};
    #[test]
    fn thoughts_notes_and_calls_fold_but_approvals_and_answers_stay_out() {
        let turns = vec![
            json!({"role":"user"}),
            json!({"role":"assistant","reasoning":"plan","content":"note","tool_calls":[{"id":"a"},{"id":"b"}]}),
            json!({"role":"tool","tool_call_id":"b","pending":{"id":"p"}}),
            json!({"role":"tool","tool_call_id":"a","content":"ok"}),
            json!({"role":"assistant","content":"answer"}),
            json!({"role":"user"}),
        ];
        assert_eq!(groups(&turns).collect::<Vec<_>>(), [0..1, 1..5, 5..6]);
        let mut turns = turns;
        turns.insert(5, json!({"role":"summary","content":"s"}));
        assert_eq!(groups(&turns).collect::<Vec<_>>(), [0..1, 1..5, 5..6, 6..7]);
        let reply = plan(&turns[1..5], false);
        assert_eq!(reply.answer, Some(3));
        assert_eq!(reply.fold.len(), 3);
        assert_eq!(reply.waiting.len(), 1);
        assert!(matches!(reply.fold[2],Item::Step(_,r) if r["content"]=="ok"));
    }
    #[test]
    fn live_thoughts_stop_timing_at_the_first_answer_and_reset_with_the_drawer() {
        use super::{State, ThoughtClock, duration, number};
        let mut s = State::default();
        s.salty.id = "thread".into();
        s.salty.streaming = true;
        s.salty.turns = vec![json!({"role":"user"}), json!({"role":"assistant","content":"<think>plan"})];
        let mut clock = ThoughtClock::default();
        clock.observe(&mut s, true);
        assert!(clock.active.is_some());
        const KEY: &str = "thought/true/thread/1";
        assert!(s.data(KEY).is_null());
        clock.active.as_mut().unwrap().2 -= std::time::Duration::from_millis(400);
        s.salty.turns[1]["content"] = json!("<think>plan</think>Answer");
        clock.observe(&mut s, true);
        let elapsed = number(s.data(KEY));
        assert!(elapsed >= 0.4);
        assert_eq!(duration(0.4), " for 1 s");
        assert_eq!(duration(0.), "");
        assert!(clock.active.is_none());
        s.salty.streaming = false;
        clock.observe(&mut s, true);
        assert_eq!(number(s.data(KEY)), elapsed);
        s.cache.insert("work/true/thread/1".into(), json!(true));
        s.cache.insert("work/false/thread/1".into(), json!(true));
        s.reset_salty();
        assert!(s.data(KEY).is_null());
        assert!(s.data("work/true/thread/1").is_null());
        assert_eq!(s.data("work/false/thread/1"), true);
    }
}

use super::{shell::*, *};
use basalt_desktop::entry::Suggestion;
use std::ops::Range;

/// The block a suggest_config call changes, as its activity row names it: "Engine", "Server", or the entry's pack file.
fn config_target(target: &str) -> String {
    match target {
        "engine" => "Engine".into(),
        "server" => "Server".into(),
        t => t.rsplit(['/', '\\']).next().unwrap_or_default().to_owned(),
    }
}

/// The label in a suggest_config card's bar: "Engine", "Server", or "Model" for a model entry.
fn config_card_label(target: &str) -> String {
    match target {
        "engine" => "Engine",
        "server" => "Server",
        _ => "Model",
    }
    .into()
}

fn groups(turns: &[V]) -> impl Iterator<Item = Range<usize>> + '_ {
    let mut at = 0;
    std::iter::from_fn(move || {
        let start = at;
        // a question or a summary of earlier messages stands alone; the reply is what follows a question
        let alone = matches!(turns.get(at)?["role"].as_str(), Some("user" | "summary"));
        at += 1;
        if !alone {
            while at < turns.len() && !matches!(turns[at]["role"].as_str(), Some("user" | "summary")) {
                at += 1;
            }
        }
        Some(start..at)
    })
}

enum Item<'a> {
    Thought(&'a str, usize, bool),
    Note(&'a str),
    Step(&'a V, &'a V),
}
impl Item<'_> {
    fn waits(&self) -> bool {
        matches!(self,Self::Step(_,r) if r["pending"].is_object() && r["decided"].is_null())
    }
}
#[derive(Default)]
struct Reply<'a> {
    fold: Vec<Item<'a>>,
    waiting: Vec<Item<'a>>,
    answer: Option<usize>,
    thinking: bool,
    tools: usize,
}
fn plan(group: &[V], live: bool) -> Reply<'_> {
    let mut reply = Reply::default();
    let results: HashMap<_, _> =
        group.iter().filter(|t| t["role"] == "tool").filter_map(|t| Some((t["tool_call_id"].as_str()?, t))).collect();
    for (i, t) in group.iter().enumerate().filter(|(_, t)| t["role"] == "assistant") {
        let calls = list(&t["tool_calls"]);
        let (reason, body, _) = markdown::split(text(&t["reasoning"]), text(&t["content"]));
        if !reason.is_empty() {
            reply.thinking = live && i + 1 == group.len() && body.is_empty() && calls.is_empty();
            reply.fold.push(Item::Thought(reason, i, reply.thinking));
        }
        if i + 1 == group.len() && calls.is_empty() || t["error"].is_string() || t["stopped"] == true {
            reply.answer = Some(i);
        } else if !body.trim().is_empty() {
            reply.fold.push(Item::Note(body));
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
struct Step {
    verb: String,
    target: String,
    symbol: &'static str,
    meta: String,
    running: bool,
}

fn description(call: &V, result: &V, live: bool, salty: bool, folder: &str) -> Step {
    let name = text(&call["function"]["name"]);
    let args: V = serde_json::from_str(text(&call["function"]["arguments"])).unwrap_or_default();
    let (done, doing, ask, key, symbol) = match name {
        "read_doc" | "read" => ("Read", "Reading", "Read", "path", "file"),
        "search_docs" => {
            ("Searched the docs for", "Searching the docs for", "Searched the docs for", "query", "search")
        }
        "suggest_config" => {
            ("Suggested a change to", "Suggesting a change to", "Suggested a change to", "target", "edit")
        }
        _ if salty => ("Read the live state", "Reading the live state", "Read the live state", "", "gauge"),
        "search" => ("Searched for", "Searching for", "Searched for", "query", "search"),
        "list" => ("Listed", "Listing", "Listed", "path", "folder"),
        "view_image" => ("Viewed", "Viewing", "Viewed", "path", "image"),
        "edit" if !text(&args["old"]).is_empty() => ("Edited", "Editing", "Edit", "path", "edit"),
        "write" | "edit" => ("Wrote", "Writing", "Write", "path", "edit"),
        "run" => ("Ran", "Running", "Run", "command", "run"),
        "task" => ("Asked a subagent", "Asking a subagent", "Asked a subagent", "task", "search"),
        _ => (name, name, name, "", "gauge"),
    };
    let mut target = text(&args[key]).to_owned();
    if target.is_empty() {
        target = text(&result["pending"][key]).into();
    }
    if name == "suggest_config" {
        target = config_target(&target);
    } else if name == "read_doc" && !text(&args["section"]).is_empty() {
        target = [target.as_str(), text(&args["section"])]
            .into_iter()
            .filter(|p| !p.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
    } else if name == "search" && !text(&args["path"]).is_empty() {
        target.push_str(&format!(" in {}", text(&args["path"])));
    } else if name == "list" {
        target = target.trim_start_matches("./").trim_end_matches('/').to_owned();
        if target.is_empty() || target == "." {
            target = if folder.is_empty() { "the folder" } else { folder }.into();
        }
    }
    let waits = result["pending"].is_object() && result["decided"].is_null();
    let running = live && !waits && text(&result["content"]).is_empty();
    let (verb, meta) = if waits {
        (ask.into(), "Waiting for you".into())
    } else if text(&result["content"]).starts_with("Error") {
        (ask.into(), "error".into())
    } else if result["decided"] == "denied" {
        (format!("Denied: {}", ask.to_lowercase()), String::new())
    } else if running {
        (doing.into(), String::new())
    } else if let Some(n) = result["edit"]["added"].as_u64() {
        let removed = result["edit"]["removed"].as_u64().unwrap_or_default();
        (done.into(), if removed > 0 { format!("+{n} −{removed}") } else { format!("+{n}") })
    } else {
        let note = text(&result["note"]);
        let short = if result["compacted"] == true { "shortened" } else { "" };
        (done.into(), [note, short].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · "))
    };
    Step { verb, target, symbol, meta, running }
}

fn toggle(cx: &Cx, key: String, body: Div, open: bool) -> Stateful<Div> {
    action(cx, SharedString::from(key.clone()), body, move |s| {
        s.cache.insert(key.clone(), json!(!open));
    })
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
fn arrow(open: bool) -> Svg {
    icon("chev")
        .size(px(14.))
        .text_color(rgb(0x5f6268))
        .when(open, |i| i.with_transformation(Transformation::rotate(radians(std::f32::consts::FRAC_PI_2))))
}
fn title_line(verb: String, target: String, font_size: f32) -> Div {
    row()
        .min_w_0()
        .overflow_hidden()
        .child(
            label(verb, font_size, SOFT)
                .flex_none()
                .line_height(px(font_size * 1.55))
                .group_hover("activity", |d| d.text_color(rgb(0xe9eaec)))
                .truncate(),
        )
        .when(!target.is_empty(), |d| {
            d.child(row().ml(px(font_size * 0.25)).min_w_0().flex_1().child(ellipsized(
                target,
                "Geist Mono",
                font_size,
                0xe9eaec,
            )))
        })
}
fn row_label(step: Step, salty: bool, open: bool, can: bool, elapsed: f32) -> Div {
    let pad = if salty { 8. } else { 10. };
    let size = if salty { 13. } else { 14. };
    let height = if salty { 28.15 } else { 33.7 };
    let color = if step.meta == "error" { RED } else { 0x74777e };
    row()
        .group("activity")
        .ml(px(-pad))
        .px(px(pad))
        .h(px(height))
        .flex_none()
        .min_w_0()
        .gap(px(10.))
        .rounded(px(8.))
        .when(can, |d| d.hover(|d| d.bg(rgb(CARD))))
        .when(step.running, |d| d.child(steps::spinner(elapsed)))
        .when(!step.running, |d| d.child(icon(step.symbol).size(px(16.)).text_color(rgb(0x5f6268))))
        .child(title_line(step.verb, step.target, size).flex_1())
        .child(label(step.meta, 13., color).line_height(px(20.15)).flex_none().max_w(relative(0.45)).truncate())
        .child(arrow(open).when(!can, |d| d.opacity(0.)))
}
fn detail(content: impl IntoElement, cx: &Cx) -> Div {
    col()
        .mt(px(2.))
        .mb(px(8.))
        .flex_none()
        .min_w_0()
        .rounded(px(8.))
        .overflow_hidden()
        .measure("activity-detail", cx)
        .child(content)
}
fn thought_text(id: &str, thought: &str, nested: bool) -> Stateful<Div> {
    div()
        .id(SharedString::from(format!("{id}/thought")))
        .max_h(px(240.))
        .overflow_y_scroll()
        .when(nested, |d| d.pl(px(26.)).pt(px(2.)))
        .child(label(thought.to_owned(), 14., 0x74777e).line_height(px(21.7)))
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
                if !c.streaming || t["role"] != "assistant" || !list(&t["tool_calls"]).is_empty() {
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

fn count(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}
fn duration(t: f64) -> String {
    if t > 0. { format!(" for {:.0} s", t.round().max(1.)) } else { String::new() }
}
struct Activity<'a> {
    key: String,
    first: usize,
    salty: bool,
    live: bool,
    items: &'a [Item<'a>],
}
impl Desktop {
    fn tool_row(&self, call: &V, r: &V, key: String, activity: &Activity, first: bool, cx: &Cx) -> Div {
        let salty = activity.salty;
        let step = description(call, r, activity.live, salty, text(&self.s.chat.folder["name"]));
        let nested = list(&r["steps"]);
        let name = text(&call["function"]["name"]);
        let result = text(&r["content"]);
        let running = step.running;
        let auto = running && (!nested.is_empty() || r["output"].is_string());
        let can = (!running || !nested.is_empty())
            && (!result.is_empty()
                || r["edit"]["diff"].is_string()
                || r["output"].is_string()
                || r["image"].is_string()
                || !nested.is_empty());
        let open = auto || can && self.s.data(&key) == true;
        let line = row_label(step, salty, open, can, self.started.elapsed().as_secs_f32())
            .when(first, |d| d.measure("activity-step", cx));
        let d = col().min_w_0().flex_none();
        let d = if can { d.child(toggle(cx, key.clone(), line, open)) } else { d.child(line) };
        if !open {
            return d;
        }
        let mut block = col().min_w_0();
        if !nested.is_empty() {
            block = block.child(
                col().pl(px(14.)).children(
                    nested
                        .iter()
                        .enumerate()
                        .map(|(i, s)| self.tool_row(&s["call"], &s["res"], format!("{key}/{i}"), activity, false, cx)),
                ),
            );
        }
        if r["image"].is_string() {
            block = block.child(attachments::picture(format!("{key}-image"), r, cx));
        } else if let Some(diff) = r["edit"]["diff"].as_str() {
            block = block.child(code_block(diff));
        } else {
            let value = if let Some(out) = r["output"].as_str() {
                format!("$ {}\n{out}", text(&r["command"])).trim_end().into()
            } else {
                let mut lines = result.split('\n');
                let mut value = lines.by_ref().take(60).collect::<Vec<_>>().join("\n");
                let extra = lines.count();
                if extra > 0 {
                    value.push_str(&format!("\n... {extra} more lines"))
                }
                value
            };
            if !value.is_empty() {
                let prose = matches!(name, "task" | "read_doc" | "search_docs") && !result.starts_with("Error");
                let font_size = if prose {
                    13.5
                } else if salty {
                    12.
                } else {
                    12.5
                };
                let line_height = font_size * if prose { 1.55 } else { 1.7 };
                let compact = salty && !prose;
                let py = if compact { 8. } else { 10. };
                let content = div()
                    .id(SharedString::from(format!("{key}/detail")))
                    .overflow_y_scroll()
                    .max_h(px(12. * line_height + py * 2.))
                    .bg(rgb(0x121315))
                    .py(px(py))
                    .px(px(if compact { 10. } else { 14. }));
                let styled = prose && (value.contains(['#', '*', '`', '[']) || value.contains("\n\n"));
                block = block.child(if styled {
                    content.child(markdown::message(&value, &key, true, cx))
                } else {
                    content.child(
                        label(value, font_size, if prose { SOFT } else { 0xc9ccd1 })
                            .line_height(px(line_height))
                            .when(!prose, |d| d.font_family("Geist Mono")),
                    )
                });
            }
        }
        d.child(detail(block, cx))
    }
    fn activity_item(&self, a: &Activity, i: usize, cx: &Cx) -> Div {
        let key = format!("{}/{i}", a.key);
        let first_kind = |test: fn(&Item) -> bool| !a.items[..i].iter().any(test);
        match &a.items[i] {
            Item::Step(call, r) => self.tool_row(call, r, key, a, first_kind(|x| matches!(x, Item::Step(..))), cx),
            Item::Note(note) => markdown::message(note, &key, true, cx).pt(px(4.)).pb(px(6.)),
            Item::Thought(thought, at, thinking) => {
                let open = self.s.data(&key) == true;
                let t =
                    number(self.s.data(&format!("thought/{}/{}/{}", a.salty, self.s.conv(a.salty).id, a.first + at)));
                let verb = if *thinking { "Thinking".to_owned() } else { format!("Thought{}", duration(t)) };
                let line = row_label(
                    Step { verb, target: String::new(), symbol: "bulb", meta: String::new(), running: *thinking },
                    a.salty,
                    open,
                    true,
                    self.started.elapsed().as_secs_f32(),
                )
                .when(first_kind(|x| matches!(x, Item::Thought(..))), |d| d.measure("activity-thought", cx));
                col()
                    .flex_none()
                    .min_w_0()
                    .child(toggle(cx, key.clone(), line, open))
                    .when(open, |d| d.child(detail(thought_text(&key, thought, true), cx)))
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
            return body.child(thought_text(&a.key, thought, false));
        }
        let grouped = a.items.iter().any(|x| matches!(x, Item::Note(_)));
        let mut i = 0;
        while i < a.items.len() {
            let start = i;
            i += 1;
            if grouped && !matches!(a.items[start], Item::Note(_)) {
                while i < a.items.len() && !matches!(a.items[i], Item::Note(_)) {
                    i += 1
                }
            }
            if i == start + 1 {
                body = body.child(self.activity_item(a, start, cx));
                continue;
            }
            let key = format!("{}/run/{start}", a.key);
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
                0.,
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
    fn summary_marker(&self, salty: bool, at: usize, summary: &str, cx: &Cx) -> Div {
        let key = format!("summary/{salty}/{}/{at}", self.s.conv(salty).id);
        let open = self.s.data(&key) == true;
        let line = row().group("summary").gap(px(8.)).py(px(2.)).child(arrow(open)).child(
            label("Earlier messages summarized", 13., SOFT)
                .line_height(px(20.15))
                .group_hover("summary", |d| d.text_color(rgb(0xe9eaec))),
        );
        col()
            .w_full()
            .flex_none()
            .child(row().child(toggle(cx, key, line, open)))
            .when(open, |d| d.child(label(summary.to_owned(), 13., SOFT).line_height(px(20.)).pl(px(26.)).pt(px(4.))))
    }
    pub fn transcript(&self, salty: bool, cx: &Cx) -> Vec<Div> {
        let c = self.s.conv(salty);
        let mut rows = vec![];
        for range in groups(&c.turns) {
            let first = range.start;
            let group = &c.turns[range.clone()];
            if group[0]["role"] == "summary" {
                rows.push(self.summary_marker(salty, first, text(&group[0]["content"]), cx));
                continue;
            }
            if group[0]["role"] == "user" {
                rows.push(self.turn(salty, first, range.end, cx));
                if c.streaming && range.end == c.turns.len() {
                    rows.push(
                        row()
                            .gap(px(8.))
                            .child(steps::spinner(self.started.elapsed().as_secs_f32()))
                            .child(label("Working", 13., SOFT)),
                    );
                }
                continue;
            }
            let live = c.streaming && range.end == c.turns.len();
            let mut reply = plan(group, live);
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
            let activity = Activity { key: key.clone(), first, salty, live, items: &reply.fold };
            let mut d = col().w_full().min_w_0().flex_none().gap(px(20.));
            if !reply.fold.is_empty() {
                let open = self.s.data(&key) == true;
                let steps = reply.fold.iter().filter(|x| !matches!(x, Item::Note(_))).count();
                let active = live
                    && reply.waiting.is_empty()
                    && reply.answer.is_none_or(|i| {
                        markdown::split(text(&group[i]["reasoning"]), text(&group[i]["content"])).1.is_empty()
                    });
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
                        .child(label(count(steps, "step"), 13., 0x74777e).flex_none())
                        .child(arrow(open));
                } else if active {
                    if running.is_some() {
                        line = line.flex_1();
                    }
                    let only = matches!(&reply.fold[..], [Item::Thought(..)]);
                    line = line
                        .child(steps::spinner(self.started.elapsed().as_secs_f32()))
                        .child(if let Some(step) = running {
                            title_line(step.verb, step.target, 13.).flex_1()
                        } else {
                            label(if reply.thinking { "Thinking" } else { "Working" }, 13., SOFT)
                                .line_height(px(20.15))
                                .group_hover("activity", |d| d.text_color(rgb(0xe9eaec)))
                        })
                        .when(!only, |d| d.child(label(count(steps, "step"), 13., 0x74777e).flex_none()))
                        .child(arrow(open));
                } else {
                    let title = if reply.fold.iter().any(|x| matches!(x, Item::Step(..))) {
                        let took =
                            group.iter().find_map(|t| t["took"].as_f64().filter(|s| *s > 0.)).unwrap_or_default();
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
                let header =
                    row().gap(px(16.)).child(toggle(cx, key.clone(), line, open)).when(reply.thinking && !salty, |d| {
                        let link = div().py(px(2.)).flex_none().measure("answer-now", cx).child(underlined_label(
                            "Answer now",
                            13.,
                            SOFT,
                        ));
                        if c.answering {
                            d.child(link.opacity(0.5))
                        } else {
                            d.child(action(cx, "answer-now", link, State::answer_now))
                        }
                    });
                d = d.child(
                    col()
                        .w_full()
                        .flex_none()
                        .min_w_0()
                        .child(header)
                        .when(open, |d| d.child(self.activity_list(&activity, cx))),
                );
            }
            if live && !reply.waiting.is_empty() && reply.fold.is_empty() {
                d = d.child(waiting_label());
            }
            for (i, item) in reply.waiting.iter().enumerate() {
                if let Item::Step(call, r) = item {
                    d = d.child(self.tool_row(call, r, format!("{key}/pending/{i}"), &activity, false, cx));
                }
            }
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
                    .child(self.turn(salty, first + i, range.end, cx))
                    .children(cards)
                    .when(salty && !live && !meta.is_empty(), |d| {
                        d.child(label(meta.join(" · "), 13., 0x74777e).mt(px(12.)).line_height(px(20.15)))
                    })
                    .when(salty && first == 1, |d| d.measure("salty-answer", cx));
                d = d.child(answer);
            } else if live && reply.fold.is_empty() && reply.waiting.is_empty() {
                d = d.child(label("Working", 13., SOFT));
            }
            rows.push(d);
        }
        rows
    }
}
#[cfg(test)]
mod tests {
    use super::{Item, description, groups, json, plan};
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
    #[test]
    fn salty_steps_keep_the_icon_verb_and_target_separate() {
        let result = json!({"content":"Done"});
        for (name, args, verb, target, icon) in [
            (
                "read_doc",
                json!({"path":"configuration/gpus.md","section":"Modes"}),
                "Read",
                "configuration/gpus.md · Modes",
                "file",
            ),
            ("search_docs", json!({"query":"GPU modes"}), "Searched the docs for", "GPU modes", "search"),
            ("state", json!({}), "Read the live state", "", "gauge"),
            (
                "suggest_config",
                json!({"target":"/m/Qwen4-35B-A3B.basalt","alias":"q"}),
                "Suggested a change to",
                "Qwen4-35B-A3B.basalt",
                "edit",
            ),
            (
                "suggest_config",
                json!({"target":"engine","changes":{"idle-sleep":300}}),
                "Suggested a change to",
                "Engine",
                "edit",
            ),
        ] {
            let call = json!({"function":{"name":name,"arguments":args.to_string()}});
            let info = description(&call, &result, false, true, "");
            assert_eq!((info.verb.as_str(), info.target.as_str(), info.symbol), (verb, target, icon));
            let active = description(&call, &json!(null), true, true, "");
            assert!(active.running);
            assert_ne!(active.verb, verb);
        }
    }
    #[test]
    fn denied_actions_are_not_reported_as_successful() {
        let call = json!({"function":{"name":"edit","arguments":"{\"path\":\"a.rs\",\"old\":\"x\"}"}});
        let result = description(&call, &json!({"decided":"denied"}), false, false, "");
        assert_eq!(format!("{} {}", result.verb, result.target), "Denied: edit a.rs");
    }
}

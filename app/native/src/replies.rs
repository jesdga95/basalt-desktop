use super::{shell::*, *};
use std::ops::Range;

fn groups(turns: &[V]) -> impl Iterator<Item = Range<usize>> + '_ {
    let mut at = 0;
    std::iter::from_fn(move || {
        let start = at;
        let question = turns.get(at)?["role"] == "user";
        at += 1;
        if !question {
            while at < turns.len() && turns[at]["role"] != "user" {
                at += 1;
            }
        }
        Some(start..at)
    })
}

enum Item<'a> {
    Thought(&'a str),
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
            reply.fold.push(Item::Thought(reason));
            reply.thinking = live && i + 1 == group.len() && body.is_empty() && calls.is_empty();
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
fn description(call: &V, result: &V, live: bool) -> (String, String) {
    let name = text(&call["function"]["name"]);
    let args: V = serde_json::from_str(text(&call["function"]["arguments"])).unwrap_or_default();
    let (done, doing, ask, key) = match name {
        "read" | "read_doc" => ("Read", "Reading", "Read", "path"),
        "search" => ("Searched for", "Searching for", "Search for", "query"),
        "search_docs" => ("Searched the docs for", "Searching the docs for", "Search the docs for", "query"),
        "list" => ("Listed", "Listing", "List", "path"),
        "view_image" => ("Viewed", "Viewing", "View", "path"),
        "write" => ("Wrote", "Writing", "Write", "path"),
        "edit" => ("Edited", "Editing", "Edit", "path"),
        "run" => ("Ran", "Running", "Run", "command"),
        "task" => ("Asked a subagent", "Asking a subagent", "Ask a subagent", "task"),
        _ => (name, name, name, ""),
    };
    let mut target = text(&args[key]);
    if target.is_empty() {
        target = text(&result["pending"][key]);
    }
    let (verb, meta) = if result["decided"] == "denied" {
        (format!("Denied: {}", ask.to_lowercase()), String::new())
    } else if result["pending"].is_object() && result["decided"].is_null() {
        (ask.into(), "Waiting for you".into())
    } else if text(&result["content"]).starts_with("Error") {
        (ask.into(), "error".into())
    } else if live && text(&result["content"]).is_empty() {
        (doing.into(), String::new())
    } else if let Some(n) = result["edit"]["added"].as_u64() {
        (done.into(), format!("+{n} −{}", result["edit"]["removed"].as_u64().unwrap_or_default()))
    } else {
        (done.into(), text(&result["note"]).into())
    };
    (format!("{verb} {target}").trim_end().into(), meta)
}
fn disclosure(cx: &Cx, key: String, line: Div) -> Stateful<Div> {
    action(cx, SharedString::from(key.clone()), line, move |s| {
        let value = s.data(&key) != true;
        s.cache.insert(key.clone(), json!(value));
    })
}
impl Desktop {
    fn tool_row(&self, call: &V, r: &V, key: String, live: bool, cx: &Cx) -> Div {
        let (title, meta) = description(call, r, live);
        let running = live && text(&r["content"]).is_empty() && !r["pending"].is_object();
        let nested = list(&r["steps"]);
        let open = self.s.data(&key) == true || running && (!nested.is_empty() || r["output"].is_string());
        let line = row()
            .min_w_0()
            .w_full()
            .child(control(if open { "down" } else { "chev" }, title).flex_1().min_w_0())
            .child(label(meta.clone(), 12., if meta == "error" { RED } else { SOFT }));
        let mut d = col().w_full().flex_none().child(disclosure(cx, key.clone(), line));
        if !open {
            return d;
        }
        if !nested.is_empty() {
            d = d.child(
                col().pl(px(14.)).children(
                    nested
                        .iter()
                        .enumerate()
                        .map(|(i, step)| self.tool_row(&step["call"], &step["res"], format!("{key}/{i}"), live, cx)),
                ),
            );
        }
        if r["image"].is_string() {
            return d.child(attachments::picture(format!("{key}-image"), r, cx));
        }
        if let Some(diff) = r["edit"]["diff"].as_str() {
            return d.child(code_block(diff));
        }
        if let Some(out) = r["output"].as_str() {
            return d.child(code_block(&format!("$ {}\n{out}", text(&r["command"]))));
        }
        let result = text(&r["content"]);
        if !result.is_empty() {
            let clipped: String = result.chars().take(12000).collect();
            let body = if clipped.len() < result.len() { format!("{clipped}\n…") } else { clipped };
            d = d.child(if matches!(text(&call["function"]["name"]), "task" | "read_doc" | "search_docs") {
                markdown::render(&body, &key, cx)
            } else {
                code_block(&body)
            });
        }
        d
    }
    pub fn transcript(&self, salty: bool, cx: &Cx) -> Vec<Div> {
        let c = self.s.conv(salty);
        let mut rows = vec![];
        for range in groups(&c.turns) {
            let first = range.start;
            let group = &c.turns[range.clone()];
            if group[0]["role"] == "user" {
                rows.push(self.turn(salty, first, range.end, cx));
                if c.streaming && range.end == c.turns.len() {
                    rows.push(
                        row()
                            .gap(px(8.))
                            .child(steps::spinner(self.started.elapsed().as_secs_f32()))
                            .child(label("Working", 14., SOFT)),
                    );
                }
                continue;
            }
            let live = c.streaming && range.end == c.turns.len();
            let reply = plan(group, live);
            let key = format!("work/{salty}/{}/{first}", c.id);
            let mut d = col().w_full().flex_none().gap(px(6.));
            if !reply.fold.is_empty() {
                let open = self.s.data(&key) == true;
                let steps = reply.fold.iter().filter(|x| !matches!(x, Item::Note(_))).count();
                let active = live
                    && reply.waiting.is_empty()
                    && reply.answer.is_none_or(|i| {
                        markdown::split(text(&group[i]["reasoning"]), text(&group[i]["content"])).1.is_empty()
                    });
                let title = if reply.thinking {
                    "Thinking".into()
                } else if active {
                    "Working".into()
                } else if reply.tools == 0 {
                    "Thought".into()
                } else {
                    let took = group
                        .iter()
                        .find_map(|t| t["took"].as_f64())
                        .filter(|s| *s > 0.)
                        .map(|s| format!(" for {:.0} s", s.round().max(1.)))
                        .unwrap_or_default();
                    format!("Worked{took} · {steps} step{}", if steps == 1 { "" } else { "s" })
                };
                let header = row()
                    .gap(px(6.))
                    .when(active, |d| d.child(steps::spinner(self.started.elapsed().as_secs_f32())))
                    .child(disclosure(cx, key.clone(), control(if open { "down" } else { "chev" }, title)))
                    .when(reply.thinking && !salty, |d| d.child(button(cx, "Answer now", State::answer_now)));
                d = d.child(header);
                if open {
                    for (i, item) in reply.fold.iter().enumerate() {
                        let id = format!("{key}/{i}");
                        d = d.child(match item {
                            Item::Thought(thought) => label((*thought).to_owned(), 14., SOFT),
                            Item::Note(note) => markdown::render(note, &id, cx),
                            Item::Step(call, r) => self.tool_row(call, r, id, live, cx),
                        });
                    }
                }
            }
            for (i, item) in reply.waiting.iter().enumerate() {
                if let Item::Step(call, r) = item {
                    d = d.child(self.tool_row(call, r, format!("{key}/pending/{i}"), live, cx));
                }
            }
            if let Some(i) = reply.answer {
                d = d.child(self.turn(salty, first + i, range.end, cx));
            } else if live && reply.fold.is_empty() && reply.waiting.is_empty() {
                d = d.child(label("Working", 14., SOFT));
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
        let reply = plan(&turns[1..5], false);
        assert_eq!(reply.answer, Some(3));
        assert_eq!(reply.fold.len(), 3);
        assert_eq!(reply.waiting.len(), 1);
        assert!(matches!(reply.fold[2],Item::Step(_,r) if r["content"]=="ok"));
    }
    #[test]
    fn denied_actions_are_not_reported_as_successful() {
        let call = json!({"function":{"name":"edit","arguments":"{\"path\":\"a.rs\"}"}});
        assert_eq!(description(&call, &json!({"decided":"denied"}), false).0, "Denied: edit a.rs");
    }
}

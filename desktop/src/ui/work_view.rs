//! What a reply in the chat did on its way to the answer. The model's messages stay where they were written; between
//! them the steps are one line that says what they did. One click on the reply's header shows all of them.
use super::{
    replies::{Item, Reply, count, duration, thought_text},
    shell::*,
    step_row::*,
    *,
};
use basalt_desktop::work::{STEPS, THINKING, part};
use std::ops::Range;

/// Seconds after which a command the reply waits for shows its time and can be moved aside or stopped.
const COMMAND_TOOLS: u64 = 3;
const LINE: f32 = 28.15;

/// How a reply stands, for the lines about it.
pub(super) struct Standing {
    /// It works, and nothing of its answer is there yet.
    pub(super) active: bool,
    /// The file it writes: what it does with it, and its path.
    pub(super) writes: Option<(&'static str, String)>,
}

/// A step that runs and has nothing to show yet.
fn idle(result: &V) -> bool {
    text(&result["content"]).is_empty() && list(&result["steps"]).is_empty() && !result["output"].is_string()
}
/// Steps in a row, with the thoughts between them; or one message or notice.
fn runs(items: &[Item]) -> Vec<Range<usize>> {
    let alone = |i: &Item| matches!(i, Item::Note(..) | Item::Notice(_));
    let mut runs: Vec<Range<usize>> = vec![];
    for (i, item) in items.iter().enumerate() {
        match runs.last_mut() {
            Some(run) if !alone(item) && !alone(&items[run.start]) => run.end = i + 1,
            _ => runs.push(i..i + 1),
        }
    }
    runs
}

#[derive(Debug, Default, PartialEq)]
struct Summary {
    symbol: &'static str,
    said: String,
    failed: usize,
}
/// What steps did, in a line: the files and commands by name while they are few.
fn summary(items: &[Item]) -> Summary {
    let (mut files, mut added, mut removed) = (vec![], 0, 0);
    let (mut commands, mut read, mut others) = (vec![], vec![], Vec::<(String, String, usize)>::new());
    let (mut failed, mut denied, mut symbol) = (0, 0, "");
    let once = |list: &mut Vec<String>, path: &str| {
        let path = path.trim_start_matches("./");
        if !list.iter().any(|p| p == path) {
            list.push(path.to_owned())
        }
    };
    for item in items {
        let Item::Step(call, r) = item else { continue };
        let step = description(call, r, false, false, "");
        failed += usize::from(went_wrong(r));
        if symbol.is_empty() {
            symbol = step.symbol;
        }
        if r["decided"] == "denied" {
            denied += 1;
            continue;
        }
        match text(&call["function"]["name"]) {
            "edit" | "write" => {
                once(&mut files, &step.target);
                added += r["edit"]["added"].as_u64().unwrap_or_default();
                removed += r["edit"]["removed"].as_u64().unwrap_or_default();
            }
            "run" => commands.push(short_command(&step.target)),
            "read" => once(&mut read, &step.target),
            _ => match others.iter_mut().find(|(verb, ..)| *verb == step.verb) {
                Some((_, _, n)) => *n += 1,
                None => others.push((step.verb, step.target, 1)),
            },
        }
    }
    let mut parts = vec![];
    if !files.is_empty() {
        symbol = "edit";
        let names = if files.len() < 3 { file_names(&files).join(", ") } else { format!("{} files", files.len()) };
        let change = [(added, '+'), (removed, '−')].into_iter().filter(|(n, _)| *n > 0);
        parts.push(change.fold(format!("edited {names}"), |said, (n, sign)| format!("{said} {sign}{n}")));
    }
    match &commands[..] {
        [] => {}
        [one] => parts.push(format!("ran {one}")),
        more => parts.push(format!("ran {}", count(more.len(), "command"))),
    }
    match &read[..] {
        [] => {}
        [_] => parts.push(format!("read {}", file_names(&read)[0])),
        more => parts.push(format!("read {} files", more.len())),
    }
    for (verb, target, n) in others {
        let verb = verb.to_lowercase();
        parts.push(match n {
            1 => format!("{verb} {target}").trim_end().to_owned(),
            n => format!("{} {n} times", verb.trim_end_matches(" for")),
        });
    }
    if denied > 0 {
        parts.push(format!("{denied} denied"));
    }
    let mut said = parts.join(" · ");
    if let Some(first) = said.get(..1).map(str::to_uppercase) {
        said.replace_range(..1, &first);
    }
    Summary { symbol, said, failed }
}
/// Files as a line names them: without their folders, unless two would read the same.
fn file_names(paths: &[String]) -> Vec<&str> {
    let start = |path: &str| path.rfind(['/', '\\']).map_or(0, |i| i + 1);
    let short: Vec<&str> = paths.iter().map(|p| &p[start(p)..]).collect();
    let same = |n: &str| short.iter().filter(|s| **s == n).count() > 1;
    short.iter().zip(paths).map(|(&n, path)| if same(n) { path } else { n }).collect()
}
/// A command as a line names it: without the folder it first goes to.
fn short_command(command: &str) -> String {
    let line = command.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.split_once(" && ") {
        Some((cd, rest)) if cd.starts_with("cd ") => rest.to_owned(),
        _ => line,
    }
}

impl Desktop {
    /// The header of a reply and all that comes before its answer.
    pub(super) fn work_view(
        &self,
        activity: &Activity,
        reply: &Reply,
        took: f64,
        standing: &Standing,
        width: f32,
        cx: &Cx,
    ) -> Div {
        let key = &activity.at.key;
        let items = activity.items;
        let (steps, thinking) = (self.s.data(&part(key, STEPS)) == true, self.s.data(&part(key, THINKING)) == true);
        let total = items.iter().filter(|i| matches!(i, Item::Step(..))).count();
        let thoughts = items.iter().any(|i| matches!(i, Item::Thought(..)));
        let mut d = col().w_full().min_w_0().flex_none().gap(px(12.));
        if total > 0 || thoughts {
            d = d.child(self.work_header(activity, reply, took, standing, (total, thoughts), (steps, thinking), cx));
        }
        let runs = runs(items);
        let last = runs.len();
        let mut told = total == 0 && thoughts;
        for (n, run) in runs.into_iter().enumerate() {
            let at = activity.at.at(run.start);
            match &items[run.start] {
                Item::Note(note, turn) => {
                    d = d.child(self.reply_body(false, activity.first + turn, at.place, note, width, cx));
                    continue;
                }
                Item::Notice(t) => {
                    d = d.child(self.notice(t, at, false, cx));
                    continue;
                }
                _ => {}
            }
            let now = n + 1 == last && standing.active && total > 0;
            told |= now;
            let here = format!("{key}/run/{}", run.start);
            let open = self.s.data(&here).as_bool().unwrap_or(steps);
            let has = items[run.clone()].iter().any(|i| matches!(i, Item::Step(..)));
            let mut block = col().w_full().min_w_0().flex_none();
            // open steps speak for themselves; the line stays where it is what closes them again
            let many = items[run.clone()].iter().filter(|i| matches!(i, Item::Step(..))).count() > 1;
            if has && !now && (!open || many && !steps) {
                block = block.child(summary_line(here, summary(&items[run.clone()]), open, cx));
            }
            let status = now.then(|| self.status_line(&items[run.clone()], open, reply.thinking, standing, cx));
            for i in run {
                match &items[i] {
                    // the line below tells of a step that runs, unless there is more of it to see
                    Item::Step(call, r) if open && !(now && idle(r)) => {
                        block = block.child(self.tool_row(call, r, activity.at.at(i), activity, false, cx))
                    }
                    Item::Thought(thought, ..) if thinking => {
                        let text = thought_text(&activity.at.at(i), thought, false, &self.streams[0]);
                        block = block.child(div().py(px(6.)).child(text));
                    }
                    _ => {}
                }
            }
            if now || has || thinking {
                d = d.child(block.children(status));
            }
        }
        d.when(standing.active && !told, |d| d.child(self.status_line(&[], false, reply.thinking, standing, cx)))
    }

    #[allow(clippy::too_many_arguments)]
    fn work_header(
        &self,
        activity: &Activity,
        reply: &Reply,
        took: f64,
        standing: &Standing,
        (total, thoughts): (usize, bool),
        (steps, thinking): (bool, bool),
        cx: &Cx,
    ) -> Div {
        let what = if total > 0 { STEPS } else { THINKING };
        let open = if total > 0 { steps } else { thinking };
        let title = if total > 0 {
            let does = if activity.live { "Working".into() } else { format!("Worked{}", duration(took)) };
            format!("{does} · {}", count(total, "step"))
        } else if standing.active && reply.thinking {
            "Thinking".into()
        } else {
            let of = |item: &Item| match item {
                Item::Thought(_, i, _) => {
                    let id = &self.s.conv(false).id;
                    number(self.s.data(&format!("thought/false/{id}/{}", activity.first + i)))
                }
                _ => 0.,
            };
            format!("Thought{}", duration(activity.items.iter().map(of).sum()))
        };
        let spins = total == 0 && standing.active;
        let line = row()
            .group("activity")
            .gap(px(8.))
            .min_w_0()
            .py(px(2.))
            .measure("activity-header", cx)
            .when(spins, |d| d.child(steps::spinner()))
            .when(!spins, |d| d.child(arrow(open)))
            .child(
                label(title, 13., SOFT)
                    .line_height(px(20.15))
                    .truncate()
                    .group_hover("activity", |d| d.text_color(rgb(0xe9eaec))),
            )
            .when(spins, |d| d.child(arrow(open)));
        let key = activity.at.key.clone();
        let show = move |cx: &Cx, id: &'static str, face: Div, what: &'static str, open: bool| {
            let of = key.clone();
            action(cx, SharedString::from(format!("{key}/{id}")), face, move |s| s.show_work(&of, what, !open))
        };
        row()
            .gap(px(16.))
            .child(show(cx, "header", line, what, open))
            .when(total > 0 && thoughts, |d| {
                let says = if thinking { "Hide thinking" } else { "Show thinking" };
                let link = div().group("thinking").py(px(2.)).flex_none().measure("show-thinking", cx).child(
                    label(says, 13., 0x84878e)
                        .line_height(px(20.15))
                        .group_hover("thinking", |d| d.text_color(rgb(0xe9eaec))),
                );
                d.child(show(cx, "thinking-link", link, THINKING, thinking))
            })
            .when(total == 0 && reply.thinking, |d| d.child(self.answer_now(cx)))
    }

    /// The one line that follows a reply at work: what it does now, or did last unless that step is in sight (`open`).
    fn status_line(&self, items: &[Item], open: bool, thinking: bool, standing: &Standing, cx: &Cx) -> Div {
        let folder = text(&self.s.chat.folder["name"]);
        let last = items.iter().rev().find_map(|i| if let Item::Step(call, r) = i { Some((*call, *r)) } else { None });
        let running = last.filter(|(_, r)| text(&r["content"]).is_empty());
        // how far a running step is, when it says so
        let mut progress = String::new();
        let (verb, target) = match (&standing.writes, running, last) {
            // some models name the file last
            (Some((does, path)), ..) if path.is_empty() => (format!("{does} a file"), String::new()),
            (Some((does, path)), ..) => ((*does).to_owned(), path.clone()),
            (_, Some((call, r)), _) => {
                let step = description(call, r, true, false, folder);
                progress = step.meta;
                (step.verb, step.target)
            }
            _ if thinking => ("Thinking".into(), String::new()),
            (_, _, Some((call, r))) if !open => {
                let step = description(call, r, false, false, folder);
                (step.verb, step.target)
            }
            _ => ("Working".into(), String::new()),
        };
        // the command it waits for, once that takes a while: how long it has run, and what the user can do about it
        let command = running.and_then(|(call, r)| {
            let ran = basalt_desktop::jobs::now().saturating_sub(r["started"].as_u64()?) / 1000;
            (ran >= COMMAND_TOOLS).then(|| (text(&call["id"]).to_owned(), basalt_desktop::jobs::clock(ran)))
        });
        row()
            .h(px(LINE))
            .w_full()
            .min_w_0()
            .flex_none()
            .gap(px(10.))
            .measure("work-status", cx)
            .child(steps::spinner())
            .child(title_line(verb, short_command(&target), 13.).flex_1())
            .when(!progress.is_empty(), |d| {
                d.child(label(progress, 13., 0x84878e).flex_none().measure("work-progress", cx))
            })
            .when_some(command, |d, (call, ran)| {
                d.child(label(ran, 13., 0x84878e).flex_none()).child(self.command_tools(&call, cx))
            })
            .when(thinking, |d| d.child(self.answer_now(cx)))
    }
}

fn summary_line(key: String, s: Summary, open: bool, cx: &Cx) -> Stateful<Div> {
    let line = row()
        .group("activity")
        .h(px(LINE))
        .w_full()
        .min_w_0()
        .flex_none()
        .gap(px(10.))
        .measure("work-summary", cx)
        .child(icon(s.symbol).size(px(16.)).flex_none().text_color(rgb(0x6c6f76)))
        .child(
            label(s.said, 13., 0x84878e)
                .line_height(px(20.15))
                .min_w_0()
                .truncate()
                .group_hover("activity", |d| d.text_color(rgb(0xe9eaec))),
        )
        .when(s.failed > 0, |d| {
            d.child(label(format!("{} failed", s.failed), 13., RED).line_height(px(20.15)).flex_none())
        });
    toggle(cx, key, line, open)
}

#[cfg(test)]
mod tests {
    use super::{Item, V, json, runs, short_command, summary};
    fn call(name: &str, args: V) -> V {
        json!({"id":"x","function":{"name":name,"arguments":args.to_string()}})
    }
    #[test]
    fn steps_between_two_messages_are_one_line_that_says_what_they_did() {
        let edit = |path: &str| call("edit", json!({"path":path,"old":"a","new":"b"}));
        let (a, b, c) = (edit("web/a.js"), edit("b.js"), edit("c.js"));
        let run = |command: &str| call("run", json!({"command":command}));
        let (test, build) = (run("cd /work/demo && node test.mjs"), run("make"));
        let read = call("read", json!({"path":"notes.md"}));
        let search = call("search", json!({"query":"hop","path":"a.js"}));
        let changed = json!({"content":"ok","edit":{"added":5,"removed":2}});
        let ok = json!({"content":"ok","note":"exit 0"});
        let bad = json!({"content":"no","note":"exit 2"});
        let said = |items: &[Item]| summary(items).said;
        assert_eq!(said(&[Item::Step(&a, &changed)]), "Edited a.js +5 −2");
        let items =
            [Item::Step(&read, &ok), Item::Step(&a, &changed), Item::Step(&a, &changed), Item::Step(&test, &ok)];
        assert_eq!(said(&items), "Edited a.js +10 −4 · ran node test.mjs · read notes.md");
        assert_eq!(summary(&items).symbol, "edit");
        let items = [
            Item::Step(&a, &changed),
            Item::Step(&b, &changed),
            Item::Step(&c, &changed),
            Item::Thought("hm", 0, false),
            Item::Step(&test, &ok),
            Item::Step(&build, &bad),
        ];
        assert_eq!(said(&items), "Edited 3 files +15 −6 · ran 2 commands");
        assert_eq!(summary(&items).failed, 1);
        assert_eq!(said(&[Item::Step(&search, &ok)]), "Searched for hop in a.js");
        assert_eq!(said(&[Item::Step(&search, &ok), Item::Step(&search, &ok)]), "Searched 2 times");
        assert_eq!(said(&[Item::Step(&a, &json!({"content":"no","decided":"denied"}))]), "1 denied");
        assert_eq!(short_command("ls  -la\n| head"), "ls -la | head");
    }
    #[test]
    fn files_of_one_name_in_two_folders_are_two_files() {
        let edit = |path: &str| call("edit", json!({"path":path,"old":"a","new":"b"}));
        let read = |path: &str| call("read", json!({"path":path}));
        let (agent, desktop) = (edit("agent/src/lib.rs"), edit("desktop/src/lib.rs"));
        let (again, other) = (edit("./agent/src/lib.rs"), edit("web/a.js"));
        let (one, two) = (read("agent/src/lib.rs"), read("desktop/src/lib.rs"));
        let changed = json!({"content":"ok","edit":{"added":5,"removed":2}});
        let ok = json!({"content":"ok"});
        let said = |items: &[Item]| summary(items).said;
        let both = [Item::Step(&agent, &changed), Item::Step(&desktop, &changed), Item::Step(&again, &changed)];
        assert_eq!(said(&both), "Edited agent/src/lib.rs, desktop/src/lib.rs +15 −6");
        assert_eq!(said(&[Item::Step(&agent, &changed), Item::Step(&again, &changed)]), "Edited lib.rs +10 −4");
        assert_eq!(said(&[Item::Step(&agent, &changed), Item::Step(&other, &changed)]), "Edited lib.rs, a.js +10 −4");
        let three = [Item::Step(&agent, &changed), Item::Step(&desktop, &changed), Item::Step(&other, &changed)];
        assert_eq!(said(&three), "Edited 3 files +15 −6");
        assert_eq!(said(&[Item::Step(&one, &ok), Item::Step(&two, &ok)]), "Read 2 files");
    }
    #[test]
    fn a_message_or_a_notice_stands_between_the_steps() {
        let (step, ok, end) = (call("run", json!({})), json!({"content":"ok"}), json!({"role":"notice"}));
        let items = [
            Item::Thought("hm", 0, false),
            Item::Step(&step, &ok),
            Item::Note("Now the test.", 1),
            Item::Step(&step, &ok),
            Item::Step(&step, &ok),
            Item::Notice(&end),
            Item::Step(&step, &ok),
        ];
        assert_eq!(runs(&items), [0..2, 2..3, 3..5, 5..6, 6..7]);
    }
}

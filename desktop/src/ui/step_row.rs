//! One step of a reply: a tool call in a line, and what it shows when it is opened.
use super::{
    replies::Item,
    select::{Place, selectable},
    shell::*,
    *,
};
use basalt_desktop::highlight::Lexer;

/// The block a suggest_config call changes, as its activity row names it: "Engine", "Server", or the entry's pack file.
fn config_target(target: &str) -> String {
    match target {
        "engine" => "Engine".into(),
        "server" => "Server".into(),
        t => t.rsplit(['/', '\\']).next().unwrap_or_default().to_owned(),
    }
}

pub(super) struct Step {
    pub(super) verb: String,
    pub(super) target: String,
    pub(super) symbol: &'static str,
    pub(super) meta: String,
    pub(super) running: bool,
}

pub(super) fn description(call: &V, result: &V, live: bool, salty: bool, folder: &str) -> Step {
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
        "ask" => ("Asked", "Asking", "Asks", "question", "ask"),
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
    let waits = result["pending"].is_object() && result["decided"].is_null()
        || result["ask"].is_object() && result["ask"]["answer"].is_null();
    let running = live && !waits && text(&result["content"]).is_empty();
    let (verb, meta) = if waits {
        (ask.into(), "Waiting for you".into())
    } else if text(&result["content"]).starts_with("Error") {
        let why = text(&result["note"]);
        (ask.into(), if why.is_empty() { "error" } else { why }.into())
    } else if result["decided"] == "denied" {
        (format!("Denied: {}", ask.to_lowercase()), String::new())
    } else if running {
        // a subagent that waits for the engine says so
        let why = text(&result["retry"]["why"]);
        let steps = list(&result["steps"]).len();
        let detail = if name == "task" && why.is_empty() && steps > 0 {
            format!("{} {}", steps, if steps == 1 { "step" } else { "steps" })
        } else {
            why.into()
        };
        (doing.into(), detail)
    } else if in_background(result) {
        ("Runs".into(), text(&result["note"]).into())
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

/// A command that went on in the background and has not ended.
fn in_background(result: &V) -> bool {
    result["job"].is_string() && result["note"] == "in the background"
}

fn task_detail(usage: &V) -> Option<String> {
    let calls = usage["calls"].as_u64()?;
    let counted = usage["counted"].as_u64()?;
    let rounds = if calls == 1 { "1 model call".into() } else { format!("{calls} model calls") };
    if counted == 0 {
        return Some(format!("{rounds} · Token counts unavailable"));
    }
    let input = usage["input"].as_u64()?;
    let output = usage["output"].as_u64()?;
    let coverage = if counted < calls { format!(" · Counts for {counted} of {calls} calls") } else { String::new() };
    Some(format!("{rounds} · {input} input tokens · {output} output tokens{coverage}"))
}

/// Whether a step did not do what it was for.
pub(super) fn went_wrong(result: &V) -> bool {
    let note = text(&result["note"]);
    text(&result["content"]).starts_with("Error")
        || note.strip_prefix("exit ").is_some_and(|code| code != "0")
        || note == "stopped at the time limit"
}
/// Among open steps, those show what they did that changed a little, ran, or went wrong. The others are a line.
fn shows(call: &V, result: &V) -> bool {
    const LINES: u64 = 40;
    let edit = &result["edit"];
    let changed = |key: &str| edit[key].as_u64().unwrap_or_default();
    went_wrong(result)
        || text(&call["function"]["name"]) == "run"
        || edit.is_object() && changed("added") + changed("removed") <= LINES
}

pub(super) fn toggle(cx: &Cx, key: String, body: Div, open: bool) -> Stateful<Div> {
    action(cx, SharedString::from(key.clone()), body, move |s| {
        s.cache.insert(key.clone(), json!(!open));
    })
}
pub(super) fn arrow(open: bool) -> Svg {
    icon("chev")
        .size(px(14.))
        .text_color(rgb(0x6c6f76))
        .when(open, |i| i.with_transformation(Transformation::rotate(radians(std::f32::consts::FRAC_PI_2))))
}
pub(super) fn title_line(verb: String, target: String, font_size: f32) -> Div {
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
pub(super) fn row_label(step: Step, salty: bool, open: bool, can: bool) -> Div {
    let pad = if salty { 8. } else { 10. };
    let size = if salty { 13. } else { 14. };
    let height = if salty { 28.15 } else { 33.7 };
    let color = if step.meta == "error" { RED } else { 0x84878e };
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
        .when(step.running, |d| d.child(steps::spinner()))
        .when(!step.running, |d| d.child(icon(step.symbol).size(px(16.)).text_color(rgb(0x6c6f76))))
        .child(title_line(step.verb, step.target, size).flex_1())
        .child(label(step.meta, 13., color).line_height(px(20.15)).flex_none().max_w(relative(0.45)).truncate())
        .child(arrow(open).when(!can, |d| d.opacity(0.)))
}
pub(super) fn detail(content: impl IntoElement, cx: &Cx) -> Div {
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
/// Names a part of a reply, for what is kept about it and for the text in it.
#[derive(Clone)]
pub(super) struct At {
    pub(super) key: String,
    pub(super) place: Place,
}
impl At {
    pub(super) fn at(&self, i: usize) -> Self {
        Self { key: format!("{}/{i}", self.key), place: self.place.at(i) }
    }
}
/// The steps of a reply as they are drawn: whose they are, and whether the reply still runs.
pub(super) struct Activity<'a> {
    pub(super) at: At,
    pub(super) first: usize,
    pub(super) salty: bool,
    pub(super) live: bool,
    pub(super) items: &'a [Item<'a>],
    /// Open steps show what they did, without a click on each.
    pub(super) shows: bool,
}
impl Desktop {
    /// The end of a command in the background, or what became of them all, as a line that opens.
    pub(super) fn notice(&self, t: &V, at: At, salty: bool, cx: &Cx) -> Div {
        let At { key, place } = at;
        let command = text(&t["command"]).split_whitespace().collect::<Vec<_>>().join(" ");
        let verb = match (command.is_empty(), text(&t["note"])) {
            (false, _) => "Ended:",
            (true, "copied") => "Commands run in the chat this was copied from",
            _ => "Commands ended with Basalt",
        };
        let meta = if command.is_empty() { String::new() } else { text(&t["note"]).to_owned() };
        let open = self.s.data(&key) == true;
        let step = Step { verb: verb.into(), target: command, symbol: "run", meta, running: false };
        // the model's words for it start with whom they are not from, which the user knows
        let said = text(&t["content"]).split_once("] ").map_or(text(&t["content"]), |(_, said)| said);
        // and how to read all of it, which is a button here
        let said = said.replace(&format!(" (all of it: read output:{})", text(&t["job"])), "");
        col().flex_none().min_w_0().child(toggle(cx, key, row_label(step, salty, open, true), open)).when(open, |d| {
            let more = t["job"].as_str().map(|name| self.whole_output(name, cx));
            let said = selectable(&place, said, 12.5, 0xc9ccd1);
            d.child(detail(col().child(jobs_view::printed(said)).children(more), cx))
        })
    }

    /// Leads to all a command printed.
    fn whole_output(&self, name: &str, cx: &Cx) -> Stateful<Div> {
        let open = name.to_owned();
        let face = row()
            .group("whole-output")
            .gap(px(8.))
            .px(px(12.))
            .h(px(30.))
            .child(icon("file").size(px(14.)).text_color(rgb(0x6c6f76)))
            .child(
                label("Open the whole output", 13., SOFT).group_hover("whole-output", |d| d.text_color(rgb(0xe9eaec))),
            );
        action(cx, SharedString::from(format!("whole-{name}")), face, move |s| s.open_output(&open))
            .debug_selector(|| "whole-output".into())
    }

    pub(super) fn tool_row(&self, call: &V, r: &V, at: At, activity: &Activity, first: bool, cx: &Cx) -> Div {
        let key = at.key.clone();
        let salty = activity.salty;
        let step = description(call, r, activity.live, salty, text(&self.s.chat.folder["name"]));
        let nested = list(&r["steps"]);
        let result = text(&r["content"]);
        let running = step.running;
        let auto = running && (!nested.is_empty() || r["output"].is_string());
        let can = (!running || !nested.is_empty())
            // the line says already that nothing was found
            && (!(result.is_empty() || result == "No matches.")
                || r["edit"]["diff"].is_string()
                || r["output"].is_string()
                || r["image"].is_string()
                || r["image_file"].is_string()
                || !nested.is_empty());
        let shows = activity.shows && shows(call, r);
        let open = auto || can && self.s.data(&key).as_bool().unwrap_or(shows);
        let line = row_label(step, salty, open, can).when(first, |d| d.measure("activity-step", cx));
        let d = col().min_w_0().flex_none();
        let d = if can { d.child(toggle(cx, key.clone(), line, open)) } else { d.child(line) };
        let stream = &self.streams[usize::from(salty)];
        if !open {
            stream.closed(&key);
            return d;
        }
        let mut block = col().min_w_0();
        if let Some(detail) = task_detail(&r["task_usage"]) {
            block = block.child(label(detail, 13., SOFT).pb(px(6.)));
        }
        if !nested.is_empty() {
            let inside = Activity { at: activity.at.clone(), shows: false, ..*activity };
            block = block.child(
                col().pl(px(14.)).children(
                    nested
                        .iter()
                        .enumerate()
                        .map(|(i, s)| self.tool_row(&s["call"], &s["res"], at.at(i), &inside, false, cx)),
                ),
            );
        }
        // after the steps inside this one
        let place = at.place.at(usize::MAX);
        let whole = r["job"].as_str().or(r["full"].as_str()).map(|name| self.whole_output(name, cx));
        d.child(detail(block.children(self.step_body(call, r, &key, place, salty, cx)).children(whole), cx))
    }
    /// What an open step shows of its result: the picture, the change, or the output.
    fn step_body(&self, call: &V, r: &V, key: &str, place: Place, salty: bool, cx: &Cx) -> Option<AnyElement> {
        let (name, stream) = (text(&call["function"]["name"]), &self.streams[usize::from(salty)]);
        let args: V = serde_json::from_str(text(&call["function"]["arguments"])).unwrap_or_default();
        let path = text(&args["path"]);
        if r["image"].is_string() {
            return Some(attachments::picture(format!("{key}-image"), r, cx).into_any_element());
        }
        if r["image_file"].is_string() {
            let gone = label("The image of this step is missing.", 13., SOFT).debug_selector(|| "image-missing".into());
            return Some(gone.into_any_element());
        }
        if let Some(diff) = r["edit"]["diff"].as_str() {
            let mark = kept::fingerprint(&r["edit"]["diff"]);
            let diff = stream.diffs.get(key, mark, || code::Diff::new(diff, path));
            return Some(diff.block(Some(&place)).into_any_element());
        }
        let result = text(&r["content"]);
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
        if value.is_empty() {
            return None;
        }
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
            .track_scroll(&stream.opened(key))
            .max_h(px(12. * line_height + py * 2.))
            .bg(rgb(0x121315))
            .py(px(py))
            .px(px(if compact { 10. } else { 14. }));
        let styled = prose && (value.contains(['#', '*', '`', '[']) || value.contains("\n\n"));
        let read = (name == "read" && !result.starts_with("Error")).then(|| Lexer::of_file(path)).flatten();
        let content = if styled {
            content.child(markdown::message(&value, key, place, true, cx))
        } else if let Some(lexer) = read {
            let code = code::Code::with(Some(lexer.numbered()), &value);
            place.holds(|| (value.into(), select::Form::Plain));
            content
                .text_size(px(font_size))
                .line_height(px(line_height))
                .text_color(rgb(0xc9ccd1))
                .font_family("Geist Mono")
                .child(code.whole(Some(&place)))
        } else {
            content.child(
                selectable(&place, value, font_size, if prose { SOFT } else { 0xc9ccd1 })
                    .line_height(px(line_height))
                    .when(!prose, |d| d.font_family("Geist Mono")),
            )
        };
        Some(content.into_any_element())
    }
}
#[cfg(test)]
mod tests {
    use super::{description, json};
    #[test]
    fn task_details_distinguish_missing_and_partial_usage() {
        assert!(super::task_detail(&json!(null)).is_none());
        assert_eq!(
            super::task_detail(&json!({"calls":1,"counted":0})).unwrap(),
            "1 model call · Token counts unavailable"
        );
        let summary = super::task_detail(&json!({"calls":3,"counted":2,"input":15,"output":3})).unwrap();
        assert!(summary.contains("15 input tokens") && summary.contains("Counts for 2 of 3 calls"));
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

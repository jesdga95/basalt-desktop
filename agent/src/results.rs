//! Tool results in words: the text the model reads, and the short note on the step.
use serde_json::Value;

use crate::size;

fn n(r: &Value, k: &str) -> f64 {
    r[k].as_f64().unwrap_or(0.0)
}

pub fn plural(c: usize, one: &str, many: &str) -> String {
    format!("{c} {}", if c == 1 { one } else { many })
}

/// A tool's result as the model reads it, in at most about `max` bytes, and the short note on its row. What is left out
/// is said, with the way to get at it.
pub fn describe(name: &str, r: &Value, max: usize) -> (String, String) {
    let max = max.min(size::PAGE_MAX);
    let text = |k: &str| r[k].as_str().unwrap_or("").to_string();
    match name {
        // `read` fills its page itself: it knows where the next one starts
        "read" => {
            let lines = n(r, "lines") as usize;
            let head = if n(r, "total") == 0.0 {
                format!("{} is empty", text("path"))
            } else {
                let last = n(r, "from") + n(r, "lines") - 1.0;
                format!("{} lines {}-{last} of {}\n{}", text("path"), n(r, "from"), n(r, "total"), text("text"))
            };
            let next = r["next"].as_u64().map(|l| format!("\n[go on with from: {l}]")).unwrap_or_default();
            (head + &next, plural(lines, "line", "lines"))
        }
        "search" => {
            let hits = r["hits"].as_array().map_or(&[][..], Vec::as_slice);
            let line = |h: &Value| {
                format!("{}:{}: {}", h["path"].as_str().unwrap_or(""), h["line"], h["text"].as_str().unwrap_or(""))
            };
            let (mut t, left) = size::lines(hits.iter().map(line), max);
            let more = r["more"] == true;
            if hits.is_empty() {
                t = "No matches.".into();
            } else if left > 0 || more {
                let shown = hits.len() - left;
                t += &format!("\n[only the first {shown} matches: search for more exact text, or in a subfolder]");
            }
            if let Some(passed) = r["passed"].as_array().filter(|p| !p.is_empty()) {
                let names: Vec<&str> = passed.iter().filter_map(Value::as_str).take(5).collect();
                let more = if passed.len() > 5 { " and others" } else { "" };
                t += &format!("\n[too big to search: {}{more}]", names.join(", "));
            }
            let plus = if more { "+" } else { "" };
            let mut note = format!("{}{plus} {}", hits.len(), if hits.len() == 1 { "match" } else { "matches" });
            if let (Some(looked), Some(of)) = (r["ended"][0].as_u64(), r["ended"][1].as_u64()) {
                t += &format!(
                    "\n[the search ended early: only {looked} of {of} files were searched. Search in a subfolder]"
                );
                note += &format!(" in {looked} of {of} files");
            }
            (t, note)
        }
        "list" => {
            let e = r["entries"].as_array().map_or(&[][..], Vec::as_slice);
            (listing(e, max), plural(e.len(), "entry", "entries"))
        }
        "view_image" => {
            let (w, h) = (n(r, "width"), n(r, "height"));
            let from = match r["from"].as_array() {
                Some(f) => format!(", scaled down from {}\u{d7}{}", f[0], f[1]),
                None => String::new(),
            };
            (format!("Image attached below: {} ({w}\u{d7}{h}{from})", text("path")), format!("{w}\u{d7}{h}"))
        }
        "write" | "edit" => (
            format!(
                "{} {} (+{} -{}).",
                if name == "write" { "Wrote" } else { "Edited" },
                text("path"),
                n(r, "added"),
                n(r, "removed")
            ),
            format!("+{} \u{2212}{}", n(r, "added"), n(r, "removed")),
        ),
        _ => (r.to_string(), String::new()),
    }
}

/// Files and folders, one a line. When they are too many, the ones deep down are left out first: the model sees what is
/// there and lists the folder it needs.
fn listing(entries: &[Value], max: usize) -> String {
    let path = |x: &Value| x["path"].as_str().unwrap_or("").to_string();
    let level = |x: &Value| path(x).matches('/').count();
    let (Some(top), Some(deep)) = (entries.iter().map(level).min(), entries.iter().map(level).max()) else {
        return "Empty.".into();
    };
    for d in (top..=deep).rev() {
        let shown = entries.iter().filter(|x| level(x) <= d);
        let line = |x: &Value| path(x) + if x["dir"] == true { "/" } else { "" };
        let count = shown.clone().count();
        let (t, left) = size::lines(shown.map(line), max);
        let more = entries.len() - count + left;
        match (more, left) {
            (0, _) => return t,
            (_, 0) => return format!("{t}\n[{more} more in the subfolders: list one of them]"),
            _ if d == top => return format!("{t}\n[{more} more: search for a name, or list a subfolder]"),
            _ => {}
        }
    }
    unreachable!("the top level returns")
}

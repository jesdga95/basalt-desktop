//! A reply that was running when the agent died (a crash, a power cut). While a reply runs, what the chat's file does not
//! hold yet is written beside it about once a second; the next time the chat is opened the two are put together, and
//! the calls that never got a result are settled, so nothing waits for an answer that cannot come.
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use basalt_common::util::write_once;

use crate::app::{App, Sess};
use crate::images;

const EVERY: Duration = Duration::from_secs(1);

/// The end of a chat while its reply runs. Its file lies there from the start of the reply to its end.
#[derive(Serialize, Deserialize, Debug)]
struct Part {
    /// The chat file it continues, by the time that file was saved: a file saved later holds more than this.
    base: u64,
    /// The turns from `at` on.
    at: usize,
    turns: Vec<Value>,
}

impl Part {
    /// What `turns` hold past the chat file saved at `base`: the reply being written and the results after it. The
    /// turns before are in the file, since it is saved after each round of calls.
    fn of(turns: &[Value], base: u64) -> Part {
        let at = turns.iter().rposition(|t| t["role"] == "assistant").unwrap_or(turns.len());
        Part { base, at, turns: turns[at..].to_vec() }
    }

    fn write(mut self, chat: &Path, stored: &images::Stored) -> Result<(), String> {
        images::store(&images::dir(chat), &mut self.turns, stored).map_err(|e| e.error)?;
        let text = serde_json::to_string(&self).map_err(|e| e.to_string())?;
        write_once(&file(chat), text.as_bytes()).map_err(|e| e.error)
    }
}

/// Beside the chat's file, under a name the list of chats does not read.
fn file(chat: &Path) -> PathBuf {
    chat.with_extension("part")
}

/// The names of the pictures the part beside `chat` refers to.
pub fn pictures(chat: &Path) -> std::io::Result<HashSet<String>> {
    let mut names = HashSet::new();
    match std::fs::read(file(chat)) {
        Ok(t) => {
            for mut t in serde_json::from_slice::<Part>(&t).into_iter().flat_map(|p| p.turns) {
                images::named(&mut t, &mut names);
            }
        }
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        Err(_) => {}
    }
    Ok(names)
}

pub fn remove(chat: &Path) {
    let _ = std::fs::remove_file(file(chat));
}

/// Keeps the part of one reply while it runs.
pub struct Keeper {
    app: Arc<App>,
    chat: Arc<Sess>,
    over: Arc<AtomicBool>,
}

impl Keeper {
    /// None for a chat that is not saved.
    pub fn start(app: &Arc<App>, chat: &Arc<Sess>) -> Option<Keeper> {
        if chat.ephemeral {
            return None;
        }
        let over = Arc::new(AtomicBool::new(false));
        let (a, s, o) = (app.clone(), chat.clone(), over.clone());
        tokio::spawn(async move {
            let mut last = None;
            while keep(&a, &s, &o, &mut last) {
                tokio::time::sleep(EVERY).await;
            }
        });
        Some(Keeper { app: app.clone(), chat: chat.clone(), over })
    }

    /// The reply has ended. Its part goes when the chat's file has all of it (`saved`).
    pub fn end(self, saved: bool) {
        let _io = self.app.chat_io.lock().unwrap();
        self.over.store(true, Ordering::SeqCst);
        if let (true, Ok(f)) = (saved, self.app.chats.path(&self.chat.id)) {
            remove(&f);
        }
    }
}

/// Write the part when the turns or the chat's file changed since `last`; false once the reply has ended or the chat is
/// gone.
fn keep(app: &App, s: &Arc<Sess>, over: &AtomicBool, last: &mut Option<(u64, u64)>) -> bool {
    let _io = app.chat_io.lock().unwrap();
    if over.load(Ordering::SeqCst) || !app.session(&s.id).is_some_and(|open| Arc::ptr_eq(&open, s)) {
        return false;
    }
    let now = (s.turns.changes(), s.saved.load(Ordering::SeqCst));
    if *last != Some(now) {
        let part = s.turns.read(|t| Part::of(t, now.1));
        // a full disk shows when the chat is saved, and a file that is held is written with the next look
        if app.chats.path(&s.id).and_then(|f| part.write(&f, &app.chats.stored)).is_ok() {
            *last = Some(now);
        }
    }
    true
}

const INTERRUPTED: &str = "The reply was interrupted here. Send a message to go on.";
const UNDECIDED: &str = "Error: not done. The app stopped before the user decided.";
const UNKNOWN: &str =
    "Error: the outcome is unknown. The app stopped while this ran, so it may have done some or all of \
its work. Check before you do it again.";
const NOT_RUN: &str = "Error: not run. The app stopped before this call's turn came.";

/// Put a chat read from its file, saved at `updated`, together with what a reply left beside it, and settle what that
/// reply had open. Answers whether a reply was running when the agent died: then the chat should be saved, and the part
/// removed. No reply runs in the chat now.
pub fn settle(turns: &mut Vec<Value>, updated: u64, chat: &Path) -> bool {
    let part = std::fs::read(file(chat)).ok();
    let died = part.is_some();
    let part: Option<Part> = part.and_then(|t| serde_json::from_slice(&t).ok());
    if let Some(mut p) = part.filter(|p| p.base == updated && p.at <= turns.len()) {
        images::restore(&images::dir(chat), &mut p.turns);
        turns.truncate(p.at);
        turns.extend(p.turns);
    }
    settle_calls(turns);
    if died {
        // a question the model asked waits for its answer as before
        let asks = turns.last().is_some_and(open_question);
        match turns.last_mut() {
            _ if asks => {}
            Some(t) if t["role"] == "assistant" && t["tool_calls"].is_null() => {
                // a reply that was whole keeps its good end
                if t["took"].is_null() && t["error"].is_null() && t["stopped"].is_null() {
                    t["error"] = json!(INTERRUPTED);
                }
            }
            _ => turns.push(json!({"role": "assistant", "content": "", "error": INTERRUPTED})),
        }
        for t in turns.iter_mut().rev().take_while(|t| t["role"] != "user") {
            if let Some(o) = t.as_object_mut().filter(|o| o.get("retry").is_some_and(|r| r["waiting"] == true)) {
                o.remove("retry");
            }
        }
    }
    died
}

fn open_question(t: &Value) -> bool {
    t["ask"].is_object() && t["ask"]["answer"].is_null()
}

/// Give every call of the last question a result. Results are never empty, so an empty one is a call that did not end.
fn settle_calls(turns: &mut Vec<Value>) {
    let from = turns.iter().rposition(|t| t["role"] == "user").unwrap_or(0);
    let mut i = from;
    while i < turns.len() {
        let calls: Vec<Value> =
            turns[i]["tool_calls"].as_array().into_iter().flatten().map(|c| c["id"].clone()).collect();
        i += 1;
        for id in calls {
            let Some(t) = turns.get_mut(i).filter(|t| t["role"] == "tool") else {
                turns.insert(i, json!({"role": "tool", "tool_call_id": id, "content": NOT_RUN}));
                i += 1;
                continue;
            };
            i += 1;
            settle_result(t);
            // a subagent's calls show on its step, and wait for the user there
            for s in t.get_mut("steps").and_then(Value::as_array_mut).into_iter().flatten() {
                settle_result(&mut s["res"]);
            }
        }
    }
}

fn settle_result(t: &mut Value) {
    if !t["content"].as_str().unwrap_or("").is_empty() || open_question(t) {
        return;
    }
    let undecided = t["pending"].is_object() && t["decided"].is_null();
    if undecided {
        t["decided"] = json!("lost");
    }
    t["content"] = json!(if undecided { UNDECIDED } else { UNKNOWN });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(q: &str) -> Value {
        json!({"role": "user", "content": q})
    }
    fn calls(ids: &[&str]) -> Value {
        let c: Vec<Value> =
            ids.iter().map(|i| json!({"id": i, "function": {"name": "run", "arguments": "{}"}})).collect();
        json!({"role": "assistant", "content": "", "tool_calls": c})
    }
    fn result(id: &str, text: &str) -> Value {
        json!({"role": "tool", "tool_call_id": id, "content": text})
    }
    fn chat() -> (tempfile::TempDir, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("c_1.json");
        (d, f)
    }

    #[test]
    fn a_reply_cut_by_a_crash_is_there_when_the_chat_is_opened_again() {
        let (_d, f) = chat();
        let saved = vec![user("q"), calls(&["a"]), result("a", "ok")];
        let mut live = saved.clone();
        live.push(json!({"role": "assistant", "content": "Half an ans", "reasoning": "hm", "retry": {"why": "x", "waiting": true}}));
        Part::of(&live, 5).write(&f, &Default::default()).unwrap();
        let mut t = saved.clone();
        assert!(settle(&mut t, 5, &f));
        assert_eq!(
            (t.len(), t[3]["content"].as_str(), t[3]["error"].as_str()),
            (4, Some("Half an ans"), Some(INTERRUPTED))
        );
        assert!(t[3]["retry"].is_null());
        // the chat was saved after the part was written: its file holds more
        let mut newer = vec![
            user("q"),
            calls(&["a"]),
            result("a", "ok"),
            json!({"role": "assistant", "content": "Half an answer"}),
        ];
        settle(&mut newer, 6, &f);
        assert_eq!(
            (newer.len(), newer[3]["content"].as_str(), newer[3]["error"].as_str()),
            (4, Some("Half an answer"), Some(INTERRUPTED))
        );
        // a part that cannot be read still says that a reply was running
        std::fs::write(f.with_extension("part"), "{").unwrap();
        let mut t = vec![user("q")];
        settle(&mut t, 5, &f);
        assert_eq!((t.len(), t[1]["error"].as_str()), (2, Some(INTERRUPTED)));
        // without one nothing changes
        remove(&f);
        let mut t = saved.clone();
        assert!(!settle(&mut t, 5, &f));
        assert_eq!(t, saved);
    }

    #[test]
    fn a_reply_that_was_whole_is_not_called_cut() {
        let (_d, f) = chat();
        let done = json!({"role": "assistant", "content": "Done.", "took": 1.5});
        Part::of(&[user("q"), done.clone()], 5).write(&f, &Default::default()).unwrap();
        let mut t = vec![user("q")];
        settle(&mut t, 5, &f);
        assert_eq!(t, [user("q"), done]);
    }

    #[test]
    fn calls_without_a_result_are_settled() {
        let (_d, f) = chat();
        let mut held = result("b", "");
        held["pending"] = json!({"id": "p", "kind": "run"});
        let mut t = vec![user("q"), calls(&["a", "b", "c"]), result("a", ""), held];
        assert!(!settle(&mut t, 5, &f), "no reply was running");
        let said: Vec<&str> = t[2..].iter().map(|t| t["content"].as_str().unwrap()).collect();
        assert_eq!(said, [UNKNOWN, UNDECIDED, NOT_RUN]);
        assert_eq!((t[3]["decided"].as_str(), t[4]["tool_call_id"].as_str()), (Some("lost"), Some("c")));
        let once = t.clone();
        settle(&mut t, 5, &f);
        assert_eq!(t, once);
    }

    #[test]
    fn what_a_subagent_held_for_the_user_no_longer_waits() {
        let (_d, f) = chat();
        let mut task = result("a", "");
        task["steps"] = json!([
            {"call": {"id": "s1"}, "res": {"role": "tool", "content": "a.txt"}},
            {"call": {"id": "s2"}, "res": {"role": "tool", "content": "", "pending": {"id": "p", "kind": "edit"}}},
            {"call": {"id": "s3"}, "res": null},
        ]);
        let mut t = vec![user("q"), calls(&["a"]), task];
        assert!(crate::turns::waiting(&t, true));
        settle(&mut t, 5, &f);
        assert!(!crate::turns::waiting(&t, true));
        assert_eq!(t[2]["content"], UNKNOWN);
        let said: Vec<&Value> = t[2]["steps"].as_array().unwrap().iter().map(|s| &s["res"]["content"]).collect();
        assert_eq!(said, ["a.txt", UNDECIDED, UNKNOWN]);
    }

    #[test]
    fn the_part_keeps_pictures_in_files() {
        let (_d, f) = chat();
        let url = "data:image/png;base64,AAAA";
        let mut seen = result("a", "ok");
        seen["image"] = json!(url);
        let live = vec![user("q"), calls(&["a"]), seen];
        Part::of(&live, 5).write(&f, &Default::default()).unwrap();
        assert!(!std::fs::read_to_string(file(&f)).unwrap().contains(url));
        assert_eq!(pictures(&f).unwrap().len(), 1);
        let mut t = vec![user("q")];
        assert!(settle(&mut t, 5, &f));
        assert_eq!(t[2]["image"], url);
    }

    #[test]
    fn a_question_to_the_user_still_waits_after_a_crash() {
        let (_d, f) = chat();
        let mut ask = result("a", "");
        ask["ask"] = json!({"question": "Which one?", "options": ["x", "y"]});
        let before = vec![user("q"), calls(&["a"]), ask];
        Part::of(&before, 5).write(&f, &Default::default()).unwrap();
        let mut t = before.clone();
        settle(&mut t, 5, &f);
        assert_eq!(t, before);
    }
}

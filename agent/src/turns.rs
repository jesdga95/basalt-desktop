//! A conversation's turns as the loop edits them, and the patches that tell the app what changed.
//!
//! A turn is one JSON object in the OpenAI message shape plus display fields (reasoning, stats, pending, ...), the same
//! shape the chat files hold. Edits mark the first turn they touched; a patch carries everything from there on, at
//! most every 30 ms while a reply streams.
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::sync::broadcast;

pub const PATCH_EVERY: Duration = Duration::from_millis(30);

pub struct Turns {
    v: Mutex<Vec<Value>>,
    dirty: Mutex<Option<usize>>,
    scheduled: AtomicBool,
    /// Where patches go, and the chat they belong to; a subagent's turns have none.
    emit: Option<(broadcast::Sender<Value>, String)>,
    /// A subagent's turns show their tool steps on the task turn of the chat they belong to: (that chat's turns, the turn).
    follow: Option<(Arc<Turns>, usize)>,
    /// The number of the last event this chat sent (turn patches and status changes), counted while the turns are
    /// locked: what a snapshot read under the same lock has seen is exactly the events up to its number. The app
    /// drops an event it has already seen and reads the chat again when one is missing.
    seq: AtomicU64,
    /// Whether a reply runs, as the last status event said.
    live: AtomicBool,
}

/// How much of a step's result a task turn keeps for the screen: the full text stays with the subagent.
const STEP_TEXT: usize = 1500;
const STEP_OUTPUT: usize = 4000;

fn tail(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut cut = s.len() - max;
    while !s.is_char_boundary(cut) {
        cut += 1;
    }
    s[cut..].to_string()
}

fn head(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

/// The tool steps of a subagent's turns: each call with its result turn (null while it has none), as the chat draws steps.
pub fn steps_of(v: &[Value]) -> Vec<Value> {
    let mut out = Vec::new();
    for t in v.iter().filter(|t| t["role"] == "assistant") {
        for c in t["tool_calls"].as_array().into_iter().flatten() {
            let res = v.iter().find(|r| r["role"] == "tool" && r["tool_call_id"] == c["id"]).map(|r| {
                let mut s = json!({"role": "tool", "tool_call_id": r["tool_call_id"], "content": head(r["content"].as_str().unwrap_or(""), STEP_TEXT)});
                for k in ["note", "pending", "decided", "edit", "command", "exit"] {
                    if !r[k].is_null() {
                        s[k] = r[k].clone();
                    }
                }
                if let Some(o) = r["output"].as_str() {
                    s["output"] = json!(tail(o, STEP_OUTPUT));
                }
                s
            });
            out.push(json!({"call": {"id": c["id"], "type": "function", "function": c["function"]}, "res": res}));
        }
    }
    out
}

/// Whether an edit or a command of the latest question (or of a subagent working on it) waits for the user.
pub fn waiting(turns: &[Value]) -> bool {
    let held = |t: &Value| t["pending"].is_object() && t["decided"].is_null();
    turns
        .iter()
        .rev()
        .take_while(|t| t["role"] != "user")
        .any(|t| held(t) || t["steps"].as_array().is_some_and(|s| s.iter().any(|s| held(&s["res"]))))
}

impl Turns {
    pub fn new(initial: Vec<Value>, emit: Option<(broadcast::Sender<Value>, String)>) -> Arc<Self> {
        Arc::new(Turns {
            v: Mutex::new(initial),
            dirty: Mutex::new(None),
            scheduled: AtomicBool::new(false),
            emit,
            follow: None,
            seq: AtomicU64::new(0),
            live: AtomicBool::new(false),
        })
    }

    /// A subagent's turns: their tool steps appear on turn `at` of `parent`, as they happen.
    pub fn following(initial: Vec<Value>, parent: &Arc<Turns>, at: usize) -> Arc<Self> {
        Arc::new(Turns {
            v: Mutex::new(initial),
            dirty: Mutex::new(None),
            scheduled: AtomicBool::new(false),
            emit: None,
            follow: Some((parent.clone(), at)),
            seq: AtomicU64::new(0),
            live: AtomicBool::new(false),
        })
    }

    /// A subagent's steps are already mirrored on the parent chat.
    pub fn checkpoint(&self, app: &crate::app::App) -> Result<(), String> {
        if let Some((parent, _)) = &self.follow {
            return parent.checkpoint(app);
        }
        if let Some((_, id)) = &self.emit {
            let session = app.session(id).ok_or("This chat was deleted.")?;
            return app.save(&session);
        }
        Ok(())
    }

    pub fn snapshot(&self) -> Vec<Value> {
        self.v.lock().unwrap().clone()
    }

    /// Run `f` on the turns without marking anything changed.
    pub fn read<T>(&self, f: impl FnOnce(&[Value]) -> T) -> T {
        f(&self.v.lock().unwrap())
    }

    /// Run `f` on the turns, and answer with the number of the last event sent up to this state: an event numbered
    /// above it is news to the reader, one at or below it is already in what `f` saw. `f` may take the chat's other
    /// locks (they are never held while waiting for the turns).
    pub fn observe<T>(&self, f: impl FnOnce(&[Value]) -> T) -> (T, u64) {
        let v = self.v.lock().unwrap();
        (f(&v), self.seq.load(Ordering::SeqCst))
    }

    /// Change what a status event reports (`change`, under the same lock a snapshot takes) and send the event.
    pub fn status(&self, streaming: bool, stopped: bool, change: impl FnOnce()) {
        let v = self.v.lock().unwrap();
        change();
        self.live.store(streaming, Ordering::SeqCst);
        let Some((tx, chat)) = &self.emit else { return };
        let seq = self.seq.fetch_add(1, Ordering::SeqCst) + 1;
        let _ = tx.send(json!({"type": "status", "chat": chat, "seq": seq, "streaming": streaming, "stopped": stopped,
                               "waiting": streaming && waiting(&v)}));
    }

    /// Add a turn; answers its index.
    pub fn push(self: &Arc<Self>, t: Value) -> usize {
        let i = {
            let mut v = self.v.lock().unwrap();
            v.push(t);
            v.len() - 1
        };
        self.touch(i);
        i
    }

    /// Change turn `i`.
    pub fn edit(self: &Arc<Self>, i: usize, f: impl FnOnce(&mut Value)) {
        {
            let mut v = self.v.lock().unwrap();
            if let Some(t) = v.get_mut(i) {
                f(t);
            }
        }
        self.touch(i);
    }

    /// Put a turn at `at`, before the one now there (the summary that stands for the turns before it).
    pub fn insert(self: &Arc<Self>, at: usize, t: Value) {
        {
            let mut v = self.v.lock().unwrap();
            let at = at.min(v.len());
            v.insert(at, t);
        }
        self.touch(at);
    }

    /// Drop every turn from `len` on.
    pub fn truncate(self: &Arc<Self>, len: usize) {
        self.v.lock().unwrap().truncate(len);
        self.touch(len);
    }

    /// Change every turn (compaction); marks the first one that did.
    pub fn each(self: &Arc<Self>, f: impl Fn(usize, &mut Value) -> bool) {
        let mut first = None;
        for (i, t) in self.v.lock().unwrap().iter_mut().enumerate() {
            if f(i, t) && first.is_none() {
                first = Some(i);
            }
        }
        if let Some(i) = first {
            self.touch(i);
        }
    }

    fn touch(self: &Arc<Self>, i: usize) {
        if let Some((parent, at)) = &self.follow {
            let steps = json!(steps_of(&self.v.lock().unwrap()));
            parent.edit(*at, |t| {
                if t["steps"] != steps {
                    t["steps"] = steps;
                }
            });
        }
        if self.emit.is_none() {
            return;
        }
        {
            let mut d = self.dirty.lock().unwrap();
            *d = Some(d.map_or(i, |x| x.min(i)));
        }
        if !self.scheduled.swap(true, Ordering::SeqCst) {
            let me = self.clone();
            tokio::spawn(async move {
                tokio::time::sleep(PATCH_EVERY).await;
                me.flush();
            });
        }
    }

    /// Send the pending patch now.
    pub fn flush(&self) {
        self.scheduled.store(false, Ordering::SeqCst);
        let Some((tx, chat)) = &self.emit else { return };
        let Some(from) = self.dirty.lock().unwrap().take() else { return };
        let v = self.v.lock().unwrap();
        let from = from.min(v.len());
        let live = self.live.load(Ordering::SeqCst);
        let seq = self.seq.fetch_add(1, Ordering::SeqCst) + 1;
        let _ = tx
            .send(json!({"type": "turns", "chat": chat, "seq": seq, "from": from, "len": v.len(), "turns": &v[from..],
                   "streaming": live, "waiting": live && waiting(&v)}));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn patches_start_at_the_first_changed_turn_and_cut_to_length() {
        let (tx, mut rx) = broadcast::channel(16);
        let t = Turns::new(vec![json!({"role": "user", "content": "a"})], Some((tx, "c".into())));
        let i = t.push(json!({"role": "assistant", "content": ""}));
        t.edit(i, |m| m["content"] = json!("hi"));
        let p = rx.recv().await.unwrap();
        assert_eq!((p["from"].as_u64(), p["len"].as_u64()), (Some(1), Some(2)));
        assert_eq!(p["turns"][0]["content"], "hi");
        t.truncate(1);
        let p = rx.recv().await.unwrap();
        assert_eq!(
            (p["from"].as_u64(), p["len"].as_u64(), p["turns"].as_array().unwrap().len()),
            (Some(1), Some(1), 0)
        );
    }
    #[tokio::test]
    async fn every_event_has_the_next_number_and_a_read_says_where_they_stand() {
        let (tx, mut rx) = broadcast::channel(16);
        let t = Turns::new(vec![], Some((tx, "c".into())));
        assert_eq!(t.observe(|v| v.len()), (0, 0));
        let i = t.push(json!({"role": "assistant", "content": "a"}));
        t.flush();
        let running = std::sync::Mutex::new(false);
        t.status(true, false, || *running.lock().unwrap() = true);
        t.edit(i, |m| m["content"] = json!("ab"));
        // the read sees the edit, which no event has carried yet, and the two events sent so far
        assert_eq!(t.observe(|v| (v[0]["content"].clone(), *running.lock().unwrap())), ((json!("ab"), true), 2));
        t.flush();
        t.status(false, true, || *running.lock().unwrap() = false);
        let seen: Vec<_> = (0..4).map(|_| rx.try_recv().unwrap()).collect();
        let order: Vec<_> = seen.iter().map(|e| (e["type"].as_str().unwrap(), e["seq"].as_u64().unwrap())).collect();
        assert_eq!(order, [("turns", 1), ("status", 2), ("turns", 3), ("status", 4)]);
        assert_eq!((seen[1]["streaming"].clone(), seen[3]["stopped"].clone()), (json!(true), json!(true)));
    }
}

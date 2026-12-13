//! A conversation's turns as the loop edits them, and the patches that tell the app what changed.
//!
//! A turn is one JSON object in the OpenAI message shape plus display fields (reasoning, stats, pending, ...), the same
//! shape the chat files hold. Edits mark the first turn they touched; a patch carries everything from there on, at
//! most every 30 ms while a reply streams.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::sync::broadcast;

pub const PATCH_EVERY: Duration = Duration::from_millis(30);

pub struct Turns {
    v: Mutex<Vec<Value>>,
    dirty: Mutex<Option<usize>>,
    scheduled: AtomicBool,
    /// Where patches go, and the chat they belong to; helpers' turns have none.
    emit: Option<(broadcast::Sender<Value>, String)>,
}

impl Turns {
    pub fn new(initial: Vec<Value>, emit: Option<(broadcast::Sender<Value>, String)>) -> Arc<Self> {
        Arc::new(Turns { v: Mutex::new(initial), dirty: Mutex::new(None), scheduled: AtomicBool::new(false), emit })
    }

    pub fn snapshot(&self) -> Vec<Value> {
        self.v.lock().unwrap().clone()
    }

    /// Run `f` on the turns without marking anything changed.
    pub fn read<T>(&self, f: impl FnOnce(&[Value]) -> T) -> T {
        f(&self.v.lock().unwrap())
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
        let _ = tx.send(json!({"type": "turns", "chat": chat, "from": from, "len": v.len(), "turns": &v[from..]}));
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
}

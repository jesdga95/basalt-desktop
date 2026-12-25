//! Conversations kept on this computer: one JSON file per chat, listed newest first. The files keep the shape the app
//! has always written: id, title, folder, updated (ms), named, and the turns.
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use basalt_common::util::write_atomic;

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Record {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub folder: Value,
    #[serde(default)]
    pub updated: u64,
    #[serde(default)]
    pub named: bool,
    #[serde(default)]
    pub turns: Vec<Value>,
}

#[derive(Serialize, Clone, Debug)]
pub struct Summary {
    pub id: String,
    pub title: String,
    pub folder: Value,
    pub updated: u64,
    pub named: bool,
}

#[derive(Serialize, Clone, Debug)]
pub struct Hit {
    #[serde(flatten)]
    pub summary: Summary,
    pub snippet: String,
}

struct Cached {
    mtime: u128,
    summary: Summary,
    text: String,
}

pub struct ChatStore {
    dir: PathBuf,
    cache: Mutex<HashMap<String, Cached>>,
}

/// `c_` and a UUID-shaped id, as the files are named.
pub fn valid_id(id: &str) -> bool {
    id.len() == 38
        && id.starts_with("c_")
        && id[2..].bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase() || b == b'-')
}

pub fn new_id() -> String {
    let h = basalt_common::util::random_token();
    format!("c_{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

/// The first question, squeezed to one line of at most 60 characters: a chat's title until a model names it.
pub fn title_of(turns: &[Value]) -> String {
    let q = turns.iter().find(|t| t["role"] == "user").and_then(|t| t["content"].as_str()).unwrap_or("New chat");
    q.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(60).collect()
}

impl ChatStore {
    pub fn new(dir: PathBuf) -> Result<Self, String> {
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        Ok(ChatStore { dir, cache: Mutex::new(HashMap::new()) })
    }

    fn file(&self, id: &str) -> Result<PathBuf, String> {
        if !valid_id(id) {
            return Err(format!("not a chat id: {id}"));
        }
        Ok(self.dir.join(format!("{id}.json")))
    }

    /// The chats on the disk; a file is parsed again only when its time changed.
    fn read(&self) -> std::sync::MutexGuard<'_, HashMap<String, Cached>> {
        let mut cache = self.cache.lock().unwrap();
        let mut seen = HashSet::new();
        for e in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if !name.ends_with(".json") {
                continue;
            }
            let mtime = e
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_nanos());
            seen.insert(name.clone());
            if cache.get(&name).is_some_and(|c| c.mtime == mtime) {
                continue;
            }
            let Some(rec) =
                std::fs::read_to_string(e.path()).ok().and_then(|t| serde_json::from_str::<Record>(&t).ok())
            else {
                continue;
            };
            let mut text = vec![rec.title.clone()];
            text.extend(
                rec.turns
                    .iter()
                    .filter(|t| t["role"] == "user" || t["role"] == "assistant")
                    .map(|t| t["content"].as_str().unwrap_or("").to_string()),
            );
            let summary =
                Summary { id: rec.id, title: rec.title, folder: rec.folder, updated: rec.updated, named: rec.named };
            cache.insert(name, Cached { mtime, summary, text: text.join("\n") });
        }
        cache.retain(|k, _| seen.contains(k));
        cache
    }

    /// Every chat, newest first.
    pub fn list(&self) -> Vec<Summary> {
        let mut v: Vec<_> = self.read().values().map(|c| c.summary.clone()).collect();
        v.sort_by_key(|c| std::cmp::Reverse(c.updated));
        v
    }

    /// Chats whose title or messages hold every word of `q` (case ignored), newest first, with the text around the
    /// first match. An empty query lists the newest chats.
    pub fn search(&self, q: &str, limit: usize) -> Vec<Hit> {
        let words: Vec<String> = q.to_lowercase().split_whitespace().map(String::from).collect();
        let mut out = Vec::new();
        let read = self.read();
        let mut chats: Vec<_> = read.values().collect();
        chats.sort_by_key(|c| std::cmp::Reverse(c.summary.updated));
        for Cached { summary, text, .. } in chats {
            let low = text.to_lowercase();
            if !words.iter().all(|w| low.contains(w.as_str())) {
                continue;
            }
            let at = words.first().and_then(|w| low.find(w.as_str()));
            // positions are bytes of the lowercase text; snippets are cut on character boundaries of the original
            let snippet = match at {
                Some(at) if at >= summary.title.len() && low.len() == text.len() => {
                    let from = floor(text, at.saturating_sub(40));
                    let to = floor(text, (at + 80).min(text.len()));
                    text[from..to].split_whitespace().collect::<Vec<_>>().join(" ")
                }
                _ => String::new(),
            };
            out.push(Hit { summary: summary.clone(), snippet });
            if out.len() >= limit {
                break;
            }
        }
        out
    }

    pub fn get(&self, id: &str) -> Result<Record, String> {
        let f = self.file(id)?;
        let t = std::fs::read_to_string(&f).map_err(|e| format!("{id}: {e}"))?;
        serde_json::from_str(&t).map_err(|e| format!("{}: {e}", f.display()))
    }

    /// Save a chat, stamping it now.
    pub fn put(&self, mut rec: Record) -> Result<Record, String> {
        rec.updated = std::time::SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
        let f = self.file(&rec.id)?;
        write_atomic(&f, serde_json::to_string(&rec).map_err(|e| e.to_string())?.as_bytes())?;
        Ok(rec)
    }

    pub fn remove(&self, id: &str) -> Result<(), String> {
        let f = self.file(id)?;
        match std::fs::remove_file(&f) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("{}: {e}", f.display())),
            _ => Ok(()),
        }
    }
}

fn floor(s: &str, mut i: usize) -> usize {
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rec(id: &str, title: &str, q: &str) -> Record {
        Record {
            id: id.into(),
            title: title.into(),
            turns: vec![json!({"role":"user","content":q})],
            ..Record::default()
        }
    }

    #[test]
    fn saves_lists_searches_and_removes() {
        let d = tempfile::tempdir().unwrap();
        let s = ChatStore::new(d.path().to_path_buf()).unwrap();
        let (a, b) = (new_id(), new_id());
        assert!(valid_id(&a) && !valid_id("../etc") && !valid_id("c_x"));
        s.put(rec(&a, "Kyoto trip", "plan three days in Kyoto for a food lover")).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        s.put(rec(&b, "GPU basics", "how does a GPU run a transformer")).unwrap();
        assert_eq!(s.list().iter().map(|c| c.title.as_str()).collect::<Vec<_>>(), ["GPU basics", "Kyoto trip"]);
        let hits = s.search("food kyoto", 30);
        assert_eq!(hits.len(), 1);
        assert!(hits[0].snippet.contains("food lover"), "{}", hits[0].snippet);
        assert_eq!(s.search("", 30).len(), 2);
        assert!(s.get("c_nope").is_err());
        s.remove(&a).unwrap();
        assert_eq!(s.list().len(), 1);
        assert_eq!(title_of(&[json!({"role":"user","content":"  a   b\nc "})]), "a b c");
    }

    #[test]
    fn reads_chat_files_the_app_wrote_before() {
        let d = tempfile::tempdir().unwrap();
        let id = new_id();
        let old = json!({"id": id, "title": "Old", "folder": {"machine": "m", "id": "f_1", "name": "x", "path": "/x"},
                         "turns": [{"role": "user", "content": "hello"}], "named": true, "updated": 5});
        std::fs::write(d.path().join(format!("{id}.json")), old.to_string()).unwrap();
        let s = ChatStore::new(d.path().to_path_buf()).unwrap();
        let r = s.get(&id).unwrap();
        assert!(r.named);
        assert_eq!(r.folder["path"], "/x");
        assert_eq!(s.list()[0].updated, 5);
    }
}

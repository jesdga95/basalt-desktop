//! Conversations kept on this computer: one JSON file per chat, listed newest first. The files keep the shape the app
//! has always written: id, title, folder, updated (ms), named, and the turns. Their pictures lie beside it (`images`).
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use basalt_common::util::{sync_dir, sync_file, write_atomic, write_once, Unwritten};

use crate::images;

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
    /// The mode the user left it in (`Mode::of`).
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub mode: Value,
    #[serde(default)]
    pub turns: Vec<Value>,
    /// Messages that no reply had taken yet when the chat was saved.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub queue: Vec<crate::queue::Waiting>,
}

#[derive(Serialize, Clone, Debug)]
pub struct Summary {
    pub id: String,
    pub title: String,
    pub folder: Value,
    pub updated: u64,
    pub named: bool,
    /// A question of the model waits in it for an answer.
    pub waiting: bool,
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
    lowercase: OnceLock<String>,
}

/// The draft of a chat that has not begun.
pub const NEW: &str = "new";
/// A draft lies beside the chat's file, under the same name: what is typed, and the attached files as a JSON list.
const TYPED: &str = "draft";
const ATTACHED: &str = "draft-files";
const PENDING: &str = "draft-pending";

#[derive(Deserialize, Serialize)]
struct Pending {
    text: String,
    files: Vec<Value>,
}

fn delete(f: &std::path::Path) -> Result<(), String> {
    match std::fs::remove_file(f) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("{}: {e}", f.display())),
        _ => Ok(()),
    }
}

pub struct ChatStore {
    draft_io: Mutex<()>,
    dir: PathBuf,
    cache: Mutex<HashMap<String, Arc<Cached>>>,
    pub stored: images::Stored,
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
pub fn title_of<'a>(turns: impl IntoIterator<Item = &'a Value>) -> String {
    let q = turns.into_iter().find(|t| t["role"] == "user").and_then(|t| t["content"].as_str()).unwrap_or("New chat");
    q.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(60).collect()
}

impl ChatStore {
    pub fn new(dir: PathBuf) -> Result<Self, String> {
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        remove_left_pictures(&dir);
        let stored = images::Stored::default();
        Ok(ChatStore { dir, draft_io: Mutex::new(()), cache: Mutex::new(HashMap::new()), stored })
    }

    /// The chat's file, which may not exist.
    pub fn path(&self, id: &str) -> Result<PathBuf, String> {
        if !valid_id(id) {
            return Err(format!("not a chat id: {id}"));
        }
        Ok(self.dir.join(format!("{id}.json")))
    }

    /// The chats on the disk; a file is parsed again only when its time changed.
    fn read(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<Cached>>> {
        let mut cache = self.cache.lock().unwrap();
        let mut seen = HashSet::new();
        for e in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Some(id) = name.strip_suffix(".json") else { continue };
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
            // Keep the last summary on an I/O failure so a failed deletion can be retried.
            let data = match std::fs::read(e.path()) {
                Ok(data) => data,
                Err(error) => {
                    eprintln!("basalt-agent: could not read {name:?}: {error}");
                    continue;
                }
            };
            let rec = match Self::decode(id, &data) {
                Ok(rec) => rec,
                Err(error) => {
                    cache.remove(&name);
                    eprintln!("basalt-agent: skipping {name:?}: {error}");
                    continue;
                }
            };
            let mut text = vec![rec.title.clone()];
            text.extend(
                rec.turns
                    .iter()
                    .filter(|t| t["role"] == "user" || t["role"] == "assistant")
                    .map(|t| t["content"].as_str().unwrap_or("").to_string()),
            );
            let waiting = crate::turns::waiting(&rec.turns, false);
            let Record { id, title, folder, updated, named, .. } = rec;
            let summary = Summary { id, title, folder, updated, named, waiting };
            cache.insert(name, Arc::new(Cached { mtime, summary, text: text.join("\n"), lowercase: OnceLock::new() }));
        }
        cache.retain(|k, _| seen.contains(k));
        cache
    }

    /// Deletion needs a complete inventory. Open sessions already supply their current folder.
    pub fn closed_folders(&self, open: &std::collections::BTreeSet<&str>) -> Result<Vec<(String, Value)>, String> {
        let failure = |e| format!("Could not list {}: {e}", self.dir.display());
        let mut folders = Vec::new();
        for entry in std::fs::read_dir(&self.dir).map_err(failure)? {
            let entry = entry.map_err(failure)?;
            let name = entry.file_name();
            let Some(id) = name.to_str().and_then(|n| n.strip_suffix(".json")) else { continue };
            if open.contains(id) {
                continue;
            }
            let chat = self.parse(id)?;
            folders.push((chat.id, chat.folder));
        }
        Ok(folders)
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
        // Hold the lock only while taking a snapshot. Fold each record on its first nonempty search.
        let mut chats: Vec<_> = self.read().values().cloned().collect();
        chats.sort_by_key(|c| std::cmp::Reverse(c.summary.updated));
        for chat in chats {
            let Cached { summary, text, lowercase, .. } = chat.as_ref();
            let low = if words.is_empty() { text } else { lowercase.get_or_init(|| text.to_lowercase()) };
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

    /// The chat with its pictures. Like `put`, called with `App::chat_io` held.
    pub fn get(&self, id: &str) -> Result<Record, String> {
        let mut rec = self.parse(id)?;
        let dir = images::dir(&self.path(id)?);
        images::restore(&dir, rec.turns.iter_mut().chain(rec.queue.iter_mut().map(|w| &mut w.turn)));
        Ok(rec)
    }

    /// The chat as its file has it.
    fn parse(&self, id: &str) -> Result<Record, String> {
        let f = self.path(id)?;
        let data = std::fs::read(&f).map_err(|e| format!("{id}: {e}"))?;
        Self::decode(id, &data).map_err(|e| format!("{}: {e}", f.display()))
    }

    fn decode(id: &str, data: &[u8]) -> Result<Record, String> {
        if !valid_id(id) {
            return Err("expected c_ followed by a lowercase UUID in the filename".into());
        }
        // A serde error can include the offending text. Keep chat contents out of the log.
        let rec: Record = serde_json::from_slice(data).map_err(|e| {
            let reason = if !e.is_data() {
                "invalid JSON"
            } else if serde_json::from_slice::<Value>(data).is_ok_and(|v| v.get("updated").is_some_and(|u| !u.is_u64()))
            {
                "updated must be an unsigned integer in milliseconds"
            } else {
                "invalid chat fields"
            };
            format!("{reason} at line {}, column {}", e.line(), e.column())
        })?;
        if rec.id != id {
            return Err("Chat id does not match the filename".into());
        }
        Ok(rec)
    }

    /// Save a chat, stamping it now with the time it answers. Its new pictures are written first, and those it no
    /// longer names are deleted last. One try: `App::save` tries again.
    pub fn put(&self, mut rec: Record) -> Result<u64, Unwritten> {
        rec.updated = std::time::SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
        let f = self.path(&rec.id)?;
        let dir = images::dir(&f);
        let turns = rec.turns.iter_mut().chain(rec.queue.iter_mut().map(|w| &mut w.turn));
        images::store(&dir, turns, &self.stored)?;
        write_once(&f, serde_json::to_string(&rec).map_err(|e| e.to_string())?.as_bytes())?;
        if dir.is_dir() {
            // what a running reply keeps beside the chat names pictures too; unread, nothing is deleted
            if let Ok(mut used) = crate::interrupted::pictures(&f) {
                rec.turns.iter_mut().for_each(|t| images::named(t, &mut used));
                rec.queue.iter_mut().for_each(|w| images::named(&mut w.turn, &mut used));
                self.stored.keep(&dir, &used);
                let sync = || sync_file(&f).and_then(|()| sync_dir(&self.dir));
                images::delete(&dir, images::unused(&dir, &used), false, sync);
            }
        }
        Ok(rec.updated)
    }

    pub fn remove(&self, id: &str) -> Result<(), String> {
        let chat = self.path(id)?;
        let _io = self.draft_io.lock().unwrap();
        for f in [&self.draft_file(id, TYPED)?, &self.draft_file(id, ATTACHED)?, &self.draft_file(id, PENDING)?] {
            delete(f)?;
        }
        // the pictures first: cut short here, the chat is still listed and can be deleted again
        let dir = images::dir(&chat);
        self.stored.forget(&dir);
        if dir.is_dir() {
            // another chat may name one of them; when that cannot be told, a later start deletes the folder
            match images::release(&dir, images::unused(&dir, &HashSet::new()), true) {
                Ok(_) => std::fs::remove_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?,
                Err(e) => eprintln!("basalt-agent: pictures are kept: {e}"),
            }
        }
        delete(&chat)?;
        crate::interrupted::remove(&chat);
        Ok(())
    }

    pub fn exists(&self, id: &str) -> bool {
        self.path(id).is_ok_and(|f| f.is_file())
    }

    fn draft_file(&self, id: &str, part: &str) -> Result<PathBuf, String> {
        if id != NEW && !valid_id(id) {
            return Err(format!("not a chat id: {id}"));
        }
        Ok(self.dir.join(format!("{id}.{part}")))
    }

    /// What is typed (`text`) and attached (`files`) in a chat and not sent; empty when there is nothing.
    pub fn draft(&self, id: &str) -> Result<Value, String> {
        let _io = self.draft_io.lock().unwrap();
        if let Some(pending) = self.pending(id)? {
            return Ok(json!(pending));
        }
        let read = |part| match std::fs::read_to_string(self.draft_file(id, part)?) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
            r => r.map_err(|e| format!("{id}: {e}")),
        };
        let files: Value = match read(ATTACHED)? {
            t if t.is_empty() => json!([]),
            t => serde_json::from_str(&t).map_err(|e| format!("{id}: {e}"))?,
        };
        Ok(json!({"text": read(TYPED)?, "files": files}))
    }

    /// Keep the text or the files of a chat's draft, each only when given: the files can take megabytes, and the text
    /// changes with every pause in the typing. Neither touches the chat itself nor its place in the list.
    pub fn keep_draft(&self, id: &str, text: Option<&str>, files: Option<&[Value]>) -> Result<(), String> {
        let _io = self.draft_io.lock().unwrap();
        let path = self.draft_file(id, PENDING)?;
        if let (Some(text), Some(files)) = (text, files) {
            // Readers use this complete pair until both individual files have been replaced.
            write_atomic(&path, &serde_json::to_vec(&json!({"text":text,"files":files})).map_err(|e| e.to_string())?)?;
            self.write_parts(id, Some(text), Some(files))?;
            return delete(&path);
        }
        if let Some(pending) = self.pending(id)? {
            self.write_parts(id, Some(&pending.text), Some(&pending.files))?;
            delete(&path)?;
        }
        self.write_parts(id, text, files)
    }

    fn pending(&self, id: &str) -> Result<Option<Pending>, String> {
        match std::fs::read(self.draft_file(id, PENDING)?) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("{id}: {e}")),
            Ok(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(|e| format!("{id}: {e}")),
        }
    }

    fn write_parts(&self, id: &str, text: Option<&str>, files: Option<&[Value]>) -> Result<(), String> {
        let keep = |part, content: Option<String>| -> Result<(), String> {
            let Some(content) = content else { return Ok(()) };
            let f = self.draft_file(id, part)?;
            if content.is_empty() {
                delete(&f)
            } else {
                write_atomic(&f, content.as_bytes())
            }
        };
        let list = files.map(|f| if f.is_empty() { String::new() } else { json!(f).to_string() });
        keep(TYPED, text.map(String::from))?;
        keep(ATTACHED, list)
    }
}

/// Delete the pictures of chats that are gone: deleted by a version that did not know of them, never saved, or deleted
/// while another chat could not be read.
fn remove_left_pictures(chats: &std::path::Path) {
    let gone = |d: &PathBuf| {
        d.file_stem().and_then(|s| s.to_str()).is_some_and(valid_id) && !d.with_extension("json").exists()
    };
    for dir in images::folders(chats).filter(gone) {
        images::delete(&dir, images::unused(&dir, &HashSet::new()), true, || sync_dir(chats));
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

    fn rec(id: &str, title: &str, q: &str) -> Record {
        Record {
            id: id.into(),
            title: title.into(),
            turns: vec![json!({"role":"user","content":q})],
            ..Record::default()
        }
    }

    #[test]
    fn a_partial_pair_recovers_before_the_next_text_edit() {
        let d = tempfile::tempdir().unwrap();
        let open = || ChatStore::new(d.path().to_path_buf()).unwrap();
        let s = open();
        let id = new_id();
        let blocked = s.draft_file(&id, ATTACHED).unwrap();
        std::fs::create_dir(&blocked).unwrap();
        let files = [json!({"name":"new"})];
        assert!(s.keep_draft(&id, Some("pair"), Some(&files)).is_err());
        let later = open();
        assert_eq!(later.draft(&id).unwrap(), json!({"text":"pair","files":files}));
        std::fs::remove_dir(blocked).unwrap();
        later.keep_draft(&id, Some("edit"), None).unwrap();
        assert_eq!(later.draft(&id).unwrap(), json!({"text":"edit","files":files}));
        assert!(!later.draft_file(&id, PENDING).unwrap().exists());
        later.remove(&id).unwrap();
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_draft_stays_with_its_chat_and_goes_with_it() {
        let d = tempfile::tempdir().unwrap();
        let open = || ChatStore::new(d.path().to_path_buf()).unwrap();
        let s = open();
        let (a, b) = (new_id(), new_id());
        s.put(rec(&a, "First", "q")).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        s.put(rec(&b, "Second", "q")).unwrap();
        let none = json!({"text": "", "files": []});
        assert_eq!(s.draft(&a).unwrap(), none);
        let long = "words and \u{1f30a} \n".repeat(200_000);
        let files = [json!({"name": "a.png", "image": "data:image/png;base64,AAAA"})];
        s.keep_draft(&a, Some(&long), Some(&files)).unwrap();
        s.keep_draft(NEW, Some("an idea"), None).unwrap();
        // the text alone changes, the files stay
        s.keep_draft(&a, Some("short"), None).unwrap();
        let later = open();
        assert_eq!(later.draft(&a).unwrap(), json!({"text": "short", "files": files}));
        assert_eq!(later.draft(NEW).unwrap()["text"], "an idea");
        // a draft is no chat, is not searched and does not move its chat up
        assert_eq!(later.list().iter().map(|c| c.title.as_str()).collect::<Vec<_>>(), ["Second", "First"]);
        assert!(later.search("idea", 30).is_empty() && later.search("short", 30).is_empty());
        // sent: nothing is left
        later.keep_draft(NEW, Some(""), Some(&[])).unwrap();
        assert_eq!(later.draft(NEW).unwrap(), none);
        later.remove(&a).unwrap();
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 1, "only the second chat's file");
        assert!(later.keep_draft("../x", Some("y"), None).is_err());
    }

    #[test]
    fn search_folds_only_on_demand_and_drops_deleted_hits() {
        let d = tempfile::tempdir().unwrap();
        let s = ChatStore::new(d.path().to_path_buf()).unwrap();
        let id = new_id();
        s.put(rec(&id, "Title", "Grüße")).unwrap();
        assert_eq!(s.search("", 30).len(), 1);
        let snapshot = s.read().values().next().unwrap().clone();
        assert!(snapshot.lowercase.get().is_none());
        assert_eq!(s.search("GRÜßE", 30).len(), 1);
        assert!(snapshot.lowercase.get().is_some());
        s.remove(&id).unwrap();
        assert!(s.search("grüße", 30).is_empty());
    }

    #[test]
    fn invalid_chat_files_do_not_hide_valid_chats_or_leave_stale_hits() {
        let d = tempfile::tempdir().unwrap();
        let s = ChatStore::new(d.path().to_path_buf()).unwrap();
        let (a, b) = (new_id(), new_id());
        s.put(rec(&a, "First", "obsolete")).unwrap();
        s.put(rec(&b, "Second", "visible")).unwrap();
        assert_eq!(s.list().len(), 2);
        let path = s.path(&a).unwrap();
        let bad = json!({"id":a,"title":"Broken","updated":"private"});
        std::fs::write(&path, bad.to_string()).unwrap();
        std::fs::File::options().write(true).open(&path).unwrap().set_modified(UNIX_EPOCH).unwrap();
        let error = s.get(&a).unwrap_err();
        assert!(error.contains("updated") && !error.contains("private"));
        assert!(s.search("obsolete", 30).is_empty());
        std::fs::write(&path, json!({"id":b,"title":"Wrong"}).to_string()).unwrap();
        assert!(s.get(&a).unwrap_err().contains("does not match"));
        std::fs::write(d.path().join("bad.json"), json!({"id":"bad","title":"Bad"}).to_string()).unwrap();
        assert_eq!(s.list().len(), 1);
        assert_eq!(s.list()[0].id, b);
        s.put(rec(&a, "Fixed", "restored")).unwrap();
        assert_eq!(s.search("restored", 30).len(), 1);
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

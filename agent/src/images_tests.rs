//! Saved chats with pictures: what is written, and what comes back after a crash, a loss, a copy or a deletion.
use std::path::{Path, PathBuf};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde_json::{json, Value};

use crate::chats::{new_id, ChatStore, Record};
use crate::images;
use crate::queue::Waiting;

/// A PNG data URL of `len` bytes that differ for every `seed`; only the text matters to the store.
fn picture(seed: u64, len: usize) -> String {
    let mut x = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    let bytes: Vec<u8> = (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x as u8
        })
        .collect();
    format!("data:image/png;base64,{}", STANDARD.encode(bytes))
}

fn viewed(id: &str, url: &str) -> Value {
    json!({"role": "tool", "tool_call_id": id, "content": "a.png, attached below", "image": url, "note": "9 x 9"})
}

fn asked(urls: &[&str]) -> Value {
    let files: Vec<Value> = urls.iter().map(|u| json!({"name": "a.png", "size": 3, "image": u})).collect();
    json!({"role": "user", "content": "look", "files": files})
}

fn record(id: &str, turns: Vec<Value>) -> Record {
    Record { id: id.into(), title: "t".into(), turns, ..Record::default() }
}

struct Chats {
    dir: tempfile::TempDir,
    store: ChatStore,
}

impl Chats {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = ChatStore::new(dir.path().into()).unwrap();
        Chats { dir, store }
    }

    fn json(&self, id: &str) -> PathBuf {
        self.store.path(id).unwrap()
    }

    fn text(&self, id: &str) -> String {
        std::fs::read_to_string(self.json(id)).unwrap()
    }

    fn pictures(&self, id: &str) -> Vec<PathBuf> {
        let dir = images::dir(&self.json(id));
        let mut files: Vec<PathBuf> =
            std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
        files.sort();
        files
    }

    /// The chat as the app has it: its turns and what waits.
    fn open(&self, id: &str) -> Value {
        let r = self.store.get(id).unwrap();
        json!([r.turns, r.queue])
    }
}

fn len(p: &Path) -> u64 {
    std::fs::metadata(p).unwrap().len()
}

#[test]
fn a_turn_reads_back_as_it_was_saved() {
    let c = Chats::new();
    let id = new_id();
    let (a, b) = (picture(1, 500), picture(2, 501).replace("image/png", "image/jpeg"));
    // types and spellings the store does not take out stay in the file as they are
    let odd = ["data:image/svg+xml;base64,PHN2Zz4=", "data:image/png;base64,AB==", "data:image/png;base64,AAA", ""];
    let mut rec = record(&id, vec![asked(&[&a, &b]), viewed("c1", &a)]);
    rec.turns.extend(odd.iter().map(|u| viewed("c2", u)));
    rec.queue = vec![Waiting::new(asked(&[&b]), "m".into(), None)];
    let before = serde_json::to_string(&json!([rec.turns, rec.queue])).unwrap();
    c.store.put(rec).unwrap();
    let saved = c.text(&id);
    assert!(!saved.contains(&a[30..]) && !saved.contains(&b[30..]), "{saved}");
    assert!(odd[..3].iter().all(|u| saved.contains(u)));
    assert_eq!(serde_json::to_string(&c.open(&id)).unwrap(), before);
    // the same picture twice is one file
    assert_eq!(c.pictures(&id).len(), 2);
    for f in c.pictures(&id) {
        let name = f.file_name().unwrap().to_str().unwrap();
        assert!(name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.'), "{name}");
        assert!(name.ends_with(".png") || name.ends_with(".jpg"));
    }
}

#[test]
fn a_long_chat_writes_each_picture_once() {
    const STEPS: u64 = 300;
    let c = Chats::new();
    let id = new_id();
    let mut turns = vec![json!({"role": "user", "content": "go"})];
    let (mut before, mut after) = (0u64, 0u64);
    let mut seen = std::collections::BTreeMap::new();
    for step in 0..STEPS {
        turns.push(json!({"role": "assistant", "content": "", "reasoning": "r".repeat(300)}));
        turns.push(if step % 10 == 0 {
            viewed("c", &picture(step, 60_000))
        } else {
            json!({"role": "tool", "tool_call_id": "c", "content": "x".repeat(600)})
        });
        let rec = record(&id, turns.clone());
        // the file held the whole of this
        before += serde_json::to_string(&rec).unwrap().len() as u64;
        c.store.put(rec).unwrap();
        after += len(&c.json(&id));
        for f in c.pictures(&id) {
            let at = std::fs::metadata(&f).unwrap().modified().unwrap();
            match seen.insert(f.clone(), at) {
                None => after += len(&f),
                Some(was) => assert_eq!(was, at, "{} was written again", f.display()),
            }
        }
    }
    assert_eq!(seen.len(), 30);
    assert_eq!(c.open(&id)[0], json!(turns));
    println!("written over {STEPS} saves: {before} bytes in one file, {after} with pictures beside it");
    assert!(after * 5 < before, "{before} {after}");
}

#[test]
fn an_older_chat_moves_when_it_is_next_saved_and_loses_nothing_when_that_fails() {
    let c = Chats::new();
    let id = new_id();
    let url = picture(1, 900);
    let old = json!({"id": id, "title": "Old", "folder": null, "turns": [asked(&[&url]), viewed("c", &url)]});
    std::fs::write(c.json(&id), old.to_string()).unwrap();
    let store = ChatStore::new(c.dir.path().into()).unwrap();
    assert_eq!(store.list().len(), 1);
    let rec = store.get(&id).unwrap();
    assert_eq!((json!(rec.turns), c.text(&id)), (old["turns"].clone(), old.to_string()), "reading changes nothing");
    // something is where the folder of the pictures belongs: the save fails and the chat is as it was
    let dir = images::dir(&c.json(&id));
    std::fs::write(&dir, "").unwrap();
    assert!(store.put(rec.clone()).is_err());
    assert_eq!(c.text(&id), old.to_string());
    std::fs::remove_file(&dir).unwrap();
    store.put(rec).unwrap();
    assert!(!c.text(&id).contains(&url));
    assert_eq!(c.open(&id)[0], old["turns"]);
}

#[test]
fn a_crash_between_the_pictures_and_the_chat_leaves_a_chat_that_opens() {
    let c = Chats::new();
    let (id, new) = (new_id(), new_id());
    let (a, b) = (picture(1, 100), picture(2, 100));
    c.store.put(record(&id, vec![viewed("c", &a)])).unwrap();
    // what a save that stopped before the chat's file leaves: a whole picture and a part of one
    let mut lost = [viewed("c", &b)];
    images::store(&images::dir(&c.json(&id)), &mut lost, &Default::default()).unwrap();
    std::fs::write(images::dir(&c.json(&id)).join(".tmpAbc"), "half").unwrap();
    assert_eq!(c.open(&id)[0], json!([viewed("c", &a)]));
    // the next save deletes both
    c.store.put(c.store.get(&id).unwrap()).unwrap();
    assert_eq!(c.pictures(&id).len(), 1);
    // and a chat that never got its file loses its folder when the app next starts
    images::store(&images::dir(&c.json(&new)), &mut [viewed("c", &b)], &Default::default()).unwrap();
    ChatStore::new(c.dir.path().into()).unwrap();
    assert!(!images::dir(&c.json(&new)).exists());
    assert_eq!(c.open(&id)[0], json!([viewed("c", &a)]));
}

#[cfg(unix)]
#[test]
fn a_chat_file_that_cannot_be_written_keeps_its_pictures() {
    use std::os::unix::fs::PermissionsExt;
    let c = Chats::new();
    let id = new_id();
    let (a, b) = (picture(1, 100), picture(2, 100));
    c.store.put(record(&id, vec![viewed("c", &a)])).unwrap();
    let mode = |m| std::fs::set_permissions(c.dir.path(), std::fs::Permissions::from_mode(m)).unwrap();
    mode(0o500);
    // the new picture goes into its folder, the chat's file cannot be replaced: nothing is deleted
    let failed = c.store.put(record(&id, vec![viewed("c", &b)]));
    mode(0o700);
    assert!(failed.is_err());
    assert_eq!(c.pictures(&id).len(), 2);
    assert_eq!(c.open(&id)[0], json!([viewed("c", &a)]));
}

#[test]
fn a_missing_or_damaged_picture_leaves_the_turn_and_says_so() {
    let c = Chats::new();
    let id = new_id();
    let url = picture(1, 100);
    c.store.put(record(&id, vec![asked(&[&url]), viewed("c", &url)])).unwrap();
    let file = c.pictures(&id).remove(0);
    let bytes = std::fs::read(&file).unwrap();
    for damage in [Some(&bytes[..50]), None] {
        match damage {
            Some(d) => std::fs::write(&file, d).unwrap(),
            None => std::fs::remove_file(&file).unwrap(),
        }
        let rec = c.store.get(&id).unwrap();
        let name = file.file_name().unwrap().to_str().unwrap();
        assert_eq!(
            (&rec.turns[1]["image_file"], &rec.turns[1]["image"], &rec.turns[1]["content"]),
            (&json!(name), &Value::Null, &json!("a.png, attached below"))
        );
        assert_eq!(rec.turns[0]["files"][0]["image_file"], name);
        assert_eq!(c.store.list().len(), 1);
        let mut turns = rec.turns.clone();
        turns.insert(1, json!({"role": "assistant", "tool_calls": [{"id": "c", "function": {}}]}));
        let agent = crate::agents::salty();
        let sent = crate::sent::messages(&turns, Some(&agent));
        assert_eq!(sent[1]["content"], "look\n\n[the image a.png is missing]");
        assert_eq!(sent[3]["content"], "a.png, attached below\n[the image is missing]");
        // saved again it still names the file, so one that comes back is found
        c.store.put(rec).unwrap();
        assert!(c.text(&id).contains(name));
    }
    std::fs::write(&file, &bytes).unwrap();
    assert_eq!(c.open(&id)[0][1]["image"], url);
    // a file that was cut or overwritten short is written again from a turn that holds the picture
    std::fs::write(&file, "x").unwrap();
    c.store.put(record(&id, vec![viewed("c", &url)])).unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), bytes);
}

#[test]
fn only_our_own_names_are_read() {
    let c = Chats::new();
    let id = new_id();
    std::fs::write(c.dir.path().join("secret.png"), "secret").unwrap();
    let turn = json!({"role": "tool", "content": "", "image_file": "../secret.png"});
    c.store.put(record(&id, vec![turn.clone()])).unwrap();
    assert_eq!(c.open(&id)[0][0], turn);
}

#[test]
fn a_picture_no_turn_names_is_deleted_and_deleting_a_chat_takes_them_all() {
    let c = Chats::new();
    let id = new_id();
    let urls: Vec<String> = (1..=3).map(|i| picture(i, 100)).collect();
    let all = vec![asked(&[&urls[0]]), viewed("a", &urls[1]), viewed("b", &urls[2])];
    c.store.put(record(&id, all.clone())).unwrap();
    assert_eq!(c.pictures(&id).len(), 3);
    // retried: the last result is gone; edited: the question's picture waits in the queue
    let mut rec = record(&id, vec![viewed("a", &urls[1])]);
    rec.queue = vec![Waiting::new(asked(&[&urls[0]]), String::new(), None)];
    // an open file, as a viewer or a scanner holds one, does not stop the save
    let held = std::fs::File::open(&c.pictures(&id)[0]).unwrap();
    c.store.put(rec).unwrap();
    drop(held);
    c.store.put(c.store.get(&id).unwrap()).unwrap();
    assert_eq!(c.pictures(&id).len(), 2);
    assert_eq!(c.open(&id)[1][0]["turn"], asked(&[&urls[0]]));
    c.store.put(record(&id, vec![json!({"role": "user", "content": "no pictures"})])).unwrap();
    assert!(!images::dir(&c.json(&id)).exists());
    c.store.put(record(&id, all)).unwrap();
    c.store.remove(&id).unwrap();
    assert_eq!(std::fs::read_dir(c.dir.path()).unwrap().count(), 0);
}

/// A chat as a version that does not read the files copies it: the same names, and no folder of its own.
fn copy_by_names(c: &Chats, of: &str) -> String {
    let id = new_id();
    std::fs::write(c.json(&id), c.text(of).replace(of, &id)).unwrap();
    id
}

#[test]
fn a_copy_of_the_app_has_its_own_pictures() {
    let c = Chats::new();
    let (id, copy) = (new_id(), new_id());
    let url = picture(1, 100);
    c.store.put(record(&id, vec![viewed("c", &url)])).unwrap();
    c.store.put(record(&copy, c.store.get(&id).unwrap().turns)).unwrap();
    assert_eq!(c.pictures(&copy).len(), 1);
    c.store.remove(&id).unwrap();
    assert_eq!(c.open(&copy)[0][0]["image"], url);
}

#[test]
fn a_chat_that_only_names_a_picture_gets_it_before_it_is_deleted() {
    let c = Chats::new();
    let url = picture(1, 100);
    let saved = |id: &str| c.store.put(record(id, vec![viewed("c", &url)])).unwrap();
    let has = |id: &str| (c.open(id)[0][0]["image"] == url, c.pictures(id).len());
    // the turn is dropped from the chat it was copied from
    let a = new_id();
    saved(&a);
    let b = copy_by_names(&c, &a);
    assert_eq!(has(&b), (true, 0), "read from the other folder");
    c.store.put(record(&a, vec![json!({"role": "user", "content": "edited"})])).unwrap();
    assert_eq!((has(&b), c.pictures(&a).len()), ((true, 1), 0));
    // that chat is deleted
    let d = copy_by_names(&c, &b);
    c.store.remove(&b).unwrap();
    assert!(!images::dir(&c.json(&b)).exists());
    assert_eq!(has(&d), (true, 1));
    // an earlier version deleted it: the next start finds the folder
    let e = copy_by_names(&c, &d);
    std::fs::remove_file(c.json(&d)).unwrap();
    ChatStore::new(c.dir.path().into()).unwrap();
    assert!(!images::dir(&c.json(&d)).exists());
    assert_eq!(has(&e), (true, 1));
}

#[test]
fn pictures_stay_while_a_chat_cannot_be_read() {
    let c = Chats::new();
    let (a, broken) = (new_id(), new_id());
    let url = picture(1, 100);
    c.store.put(record(&a, vec![viewed("c", &url)])).unwrap();
    let b = copy_by_names(&c, &a);
    std::fs::write(c.json(&broken), [0xff, 0xfe]).unwrap();
    c.store.put(record(&a, vec![json!({"role": "user", "content": "edited"})])).unwrap();
    assert_eq!(c.pictures(&a).len(), 1);
    c.store.remove(&a).unwrap();
    assert!(!c.json(&a).exists() && c.pictures(&a).len() == 1, "the chat goes, its folder stays");
    ChatStore::new(c.dir.path().into()).unwrap();
    assert_eq!(c.pictures(&a).len(), 1);
    std::fs::remove_file(c.json(&broken)).unwrap();
    ChatStore::new(c.dir.path().into()).unwrap();
    assert!(!images::dir(&c.json(&a)).exists());
    assert_eq!((c.open(&b)[0][0]["image"].clone(), c.pictures(&b).len()), (json!(url), 1));
}

#[test]
fn nothing_is_deleted_before_what_dropped_it_is_on_the_disk() {
    let c = Chats::new();
    let id = new_id();
    c.store.put(record(&id, vec![viewed("c", &picture(1, 100))])).unwrap();
    let dir = images::dir(&c.json(&id));
    let names = images::unused(&dir, &Default::default());
    let mut asked = false;
    images::delete(&dir, names.clone(), false, || {
        asked = true;
        assert_eq!(c.pictures(&id).len(), 1, "still there");
        Err("the disk said no".to_string().into())
    });
    // the failed sync kept the picture
    assert!(asked && c.pictures(&id).len() == 1);
    images::delete(&dir, Vec::new(), false, || panic!("nothing to delete, nothing to sync"));
    std::fs::remove_file(c.json(&id)).unwrap();
    // once the sync works and no file names it, it goes
    images::delete(&dir, names, false, || Ok(()));
    assert!(!dir.exists());
}

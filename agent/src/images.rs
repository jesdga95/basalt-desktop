//! The pictures of a saved chat. Each lies in its own file in `<id>.images/` beside the chat, named by the sha256 of
//! its bytes and written once. Where a turn holds `image` (a data URL), the saved files hold `image_file` (that name).
//! Reading puts the data URL back. A picture that is missing or damaged leaves `image_file` on the turn: the chat opens,
//! and the name is kept for when the file is back.
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use basalt_common::util::{sync_dir, write_synced, Unwritten};

const DATA: &str = "image";
const FILE: &str = "image_file";
const KINDS: [(&str, &str); 5] =
    [("image/png", "png"), ("image/jpeg", "jpg"), ("image/gif", "gif"), ("image/bmp", "bmp"), ("image/webp", "webp")];

/// The folder of a chat's pictures.
pub fn dir(chat: &Path) -> PathBuf {
    chat.with_extension("images")
}

fn hash(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// The type of a file we name, None for any other name.
fn mime(name: &str) -> Option<&'static str> {
    let (stem, ext) = name.split_once('.')?;
    let hex = stem.len() == 64 && stem.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    KINDS.iter().find(|k| hex && k.1 == ext).map(|k| k.0)
}

/// The file name and bytes of a data URL. None for what would not read back as the same text; that stays in the chat.
fn decode(url: &str) -> Option<(String, Vec<u8>)> {
    let (kind, data) = url.strip_prefix("data:")?.split_once(";base64,")?;
    let ext = KINDS.iter().find(|k| k.0 == kind)?.1;
    // the decoder takes only the one canonical spelling, so the bytes give back the same text
    let bytes = STANDARD.decode(data).ok()?;
    Some((format!("{}.{ext}", hash(&bytes)), bytes))
}

fn objects<E>(v: &mut Value, f: &mut impl FnMut(&mut Map<String, Value>) -> Result<(), E>) -> Result<(), E> {
    match v {
        Value::Object(o) => {
            f(o)?;
            o.values_mut().try_for_each(|v| objects(v, f))
        }
        Value::Array(a) => a.iter_mut().try_for_each(|v| objects(v, f)),
        _ => Ok(()),
    }
}

/// Put `value` under `to` in the place of `from`, so the turn keeps the order of its fields.
fn replace(o: &mut Map<String, Value>, from: &str, to: &str, value: String) {
    o.remove(to);
    let mut value = Some(Value::String(value));
    *o = std::mem::take(o)
        .into_iter()
        .map(|(k, v)| match value.take_if(|_| k == from) {
            Some(new) => (to.to_string(), new),
            None => (k, v),
        })
        .collect();
}

/// The pictures this run has put on the disk, by folder. A data URL that is here is not decoded and hashed again at every
/// save: its file only has to be there with its length. It holds a copy of each URL, so the match is the whole text.
#[derive(Default)]
pub struct Stored(Mutex<HashMap<PathBuf, Vec<Kept>>>);

struct Kept {
    url: String,
    name: String,
    len: u64,
}

impl Stored {
    /// Forget the pictures of `dir` that are not in `used`.
    pub fn keep(&self, dir: &Path, used: &HashSet<String>) {
        if let Some(known) = self.0.lock().unwrap().get_mut(dir) {
            known.retain(|k| used.contains(&k.name));
        }
    }

    pub fn forget(&self, dir: &Path) {
        self.0.lock().unwrap().remove(dir);
    }
}

/// Take the pictures out of `turns` into `dir`. They are on the disk when this returns, before the file naming them is.
pub fn store<'a>(dir: &Path, turns: impl IntoIterator<Item = &'a mut Value>, stored: &Stored) -> Result<(), Unwritten> {
    let mut stored = stored.0.lock().unwrap();
    let known = stored.entry(dir.to_path_buf()).or_default();
    let mut new: Vec<Kept> = Vec::new();
    for t in turns {
        objects(t, &mut |o| {
            let Some(url) = o.get(DATA).and_then(Value::as_str) else { return Ok(()) };
            let there = |k: &&Kept| std::fs::metadata(dir.join(&k.name)).is_ok_and(|m| m.len() == k.len);
            let name = match known.iter().chain(&new).filter(|k| k.url == url).find(there) {
                Some(k) => k.name.clone(),
                None => {
                    let Some((name, bytes)) = decode(url) else { return Ok(()) };
                    let file = dir.join(&name);
                    // a file that is there with other bytes was damaged
                    if !std::fs::read(&file).is_ok_and(|have| have == bytes) {
                        write_synced(&file, &bytes)?;
                    }
                    new.push(Kept { url: url.to_string(), name: name.clone(), len: bytes.len() as u64 });
                    name
                }
            };
            replace(o, DATA, FILE, name);
            Ok::<_, Unwritten>(())
        })?;
    }
    if !new.is_empty() {
        // the folder may be new, and a file that was there may be from a save that stopped before this
        sync_dir(dir)?;
        sync_dir(dir.parent().unwrap_or(dir))?;
        known.retain(|k| !new.iter().any(|n| n.url == k.url));
        known.append(&mut new);
    }
    Ok(())
}

/// A picture's bytes when `dir` has it whole.
fn whole(dir: &Path, name: &str) -> Option<Vec<u8>> {
    std::fs::read(dir.join(name)).ok().filter(|b| name.starts_with(&hash(b)))
}

/// A picture's bytes, from `dir` or else from another chat's folder: a version that does not read the files copies a
/// chat by their names.
fn find(dir: &Path, name: &str) -> Option<Vec<u8>> {
    whole(dir, name).or_else(|| folders(dir.parent()?).find_map(|d| whole(&d, name)))
}

/// Every pictures folder in the chats folder.
pub fn folders(chats: &Path) -> impl Iterator<Item = PathBuf> {
    let entries = std::fs::read_dir(chats).into_iter().flatten().flatten();
    entries.map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "images") && p.is_dir())
}

/// Give `turns` their pictures back from the files.
pub fn restore<'a>(dir: &Path, turns: impl IntoIterator<Item = &'a mut Value>) {
    for t in turns {
        let _ = objects(t, &mut |o| {
            let Some(name) = o.get(FILE).and_then(Value::as_str) else { return Ok(()) };
            let Some(kind) = mime(name) else { return Ok(()) };
            match find(dir, name) {
                Some(b) => {
                    let url = format!("data:{kind};base64,{}", STANDARD.encode(b));
                    replace(o, FILE, DATA, url);
                }
                None => eprintln!("basalt-agent: {} is missing or damaged", dir.join(name).display()),
            }
            Ok::<_, std::convert::Infallible>(())
        });
    }
}

/// Add the names `turns` refer to.
pub fn named(turns: &mut Value, into: &mut HashSet<String>) {
    let _ = objects(turns, &mut |o| {
        into.extend(o.get(FILE).and_then(Value::as_str).map(String::from));
        Ok::<_, std::convert::Infallible>(())
    });
}

/// The pictures in `dir` that `used` does not name, and what an interrupted write left.
pub fn unused(dir: &Path, used: &HashSet<String>) -> Vec<String> {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let names = entries.map(|e| e.file_name().to_string_lossy().into_owned());
    names.filter(|n| (mime(n).is_some() && !used.contains(n)) || n.starts_with(".tmp")).collect()
}

/// Which of `names`, about to be deleted from `dir`, may go. Another chat that names one and has no whole copy of its
/// own gets it first. `gone` when the chat of `dir` itself is going; else what its own draft names stays. An error when a
/// chat cannot be read or a copy cannot be written: then none may go.
pub fn release(dir: &Path, mut names: Vec<String>, gone: bool) -> Result<Vec<String>, String> {
    let chats = dir.parent().unwrap_or(dir);
    let failed = |e: std::io::Error| format!("{}: {e}", chats.display());
    let mut kept = HashSet::new();
    let pictures: Vec<&String> = names.iter().filter(|n| mime(n).is_some()).collect();
    if !pictures.is_empty() {
        for entry in std::fs::read_dir(chats).map_err(failed)? {
            let file = entry.map_err(failed)?.path();
            let named = ["json", "part", "draft-files", "draft-pending"];
            if !file.extension().is_some_and(|x| named.iter().any(|n| x == *n)) || file.is_dir() {
                continue;
            }
            let text = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
            let own = self::dir(&file);
            for name in pictures.iter().filter(|n| text.contains(n.as_str())) {
                if own == dir {
                    if !gone {
                        kept.insert((*name).clone());
                    }
                } else if whole(&own, name).is_none() {
                    // one that is damaged here is lost already
                    if let Some(bytes) = whole(dir, name) {
                        write_synced(&own.join(name), &bytes).map_err(|e| e.error)?;
                        sync_dir(chats).map_err(|e| e.error)?;
                    }
                }
            }
        }
    }
    names.retain(|n| !kept.contains(n));
    Ok(names)
}

/// Delete `names` from `dir`. `sync` first puts on the disk what no longer names them: a power cut must not bring back a
/// file that does and find them gone. What cannot be done safely now is left for a later save or start.
pub fn delete(dir: &Path, names: Vec<String>, gone: bool, sync: impl FnOnce() -> Result<(), Unwritten>) {
    if names.is_empty() {
        return;
    }
    match sync().map_err(|e| e.error).and_then(|()| release(dir, names, gone)) {
        Ok(names) => {
            for name in names {
                let _ = std::fs::remove_file(dir.join(name));
            }
            // only when nothing is left in it
            let _ = std::fs::remove_dir(dir);
        }
        Err(e) => eprintln!("basalt-agent: pictures are kept: {e}"),
    }
}

//! Projects: the folders the user opened, each with the chats that work in it. A chat keeps its folder by path; which
//! project it belongs to is decided here, the same way for the chat list, for opening a chat and for removing one.
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use serde_json::{json, Value};

use crate::app::{App, Sess};
use crate::chats::ChatStore;
use crate::work::{Folder, Places, Work};

fn path(folder: &Value) -> Option<&Path> {
    folder["path"].as_str().map(Path::new)
}

/// A folder as a chat keeps it and the app reads it.
fn kept(f: &Folder) -> Value {
    json!({"id": f.id, "name": f.name, "path": f.path})
}

/// Give every saved chat a project: a folder that chats work in and the list does not hold joins its end, the one
/// with the newest chat first. The folder itself may be gone from the disk.
pub fn adopt(work: &Work, chats: &ChatStore) {
    work.adopt(chats.list().iter().filter_map(|c| path(&c.folder)));
}

/// The folder a request names, opened by path: it joins the list if it was not there.
pub fn open(app: &App, folder: &Value) -> Result<Value, String> {
    if folder.is_null() {
        return Ok(Value::Null);
    }
    let f = app.work.add(folder["path"].as_str().ok_or("the folder has no path")?)?;
    app.emit(json!({"type": "folders"}));
    Ok(kept(&f))
}

/// The project a chat's saved folder belongs to, as the list has it now; the list does not change. A folder that is
/// in no project (or none at all) stays as saved.
pub fn placed(places: &mut Places, folder: Value) -> Value {
    match path(&folder).and_then(|p| places.of(p)) {
        Some(f) => kept(f),
        None => folder,
    }
}

/// The folder a reply works in. It is in the list and on the disk, or the question is refused.
pub fn work_folder(app: &App, folder: &Value) -> Result<Option<Folder>, String> {
    let Some(p) = path(folder) else { return Ok(None) };
    let f = app.work.places().of(p).cloned().ok_or_else(|| format!("{} is no longer a project", p.display()))?;
    if !f.path.is_dir() {
        return Err(format!("{} is not a folder", f.path.display()));
    }
    Ok(Some(f))
}

/// Delete one chat: its reply and its commands stop (what it held for approval is denied) and its file goes. The chat leaves memory
/// only after its file did, so one that could not be deleted still saves the end of its reply. The caller holds
/// `replies` and `chat_io`: nothing starts, reads or saves a chat meanwhile, and a reply that ends later finds the
/// chat gone and saves nothing.
fn delete(app: &Arc<App>, id: &str) -> Result<(), String> {
    if let Some(s) = app.session(id) {
        let running = s.running.lock().unwrap().clone();
        if let Some(ctx) = running {
            ctx.stop();
        }
        if !s.ephemeral {
            app.chats.remove(id)?;
        }
        app.sessions.lock().unwrap().remove(id);
        if let Some(mut idle) = s.parked.lock().unwrap().take() {
            tokio::spawn(async move { idle.shutdown().await });
        }
    } else {
        app.chats.remove(id)?;
    }
    crate::jobs::Jobs::forget(app, id);
    Ok(())
}

pub fn remove_chat(app: &Arc<App>, id: &str) -> Result<(), String> {
    let _replies = app.replies.lock().unwrap();
    let _io = app.chat_io.lock().unwrap();
    delete(app, id)
}

/// Remove a project: its chats, then its allowed commands and its place in the list. Files in the folder are not
/// touched. Answers the chats that are gone. When some chats cannot be deleted the others still are, and the project
/// stays with the ones left, so asking again finishes it.
pub fn remove(app: &Arc<App>, id: &str) -> Result<Vec<String>, String> {
    let _replies = app.replies.lock().unwrap();
    let _io = app.chat_io.lock().unwrap();
    let mut places = app.work.places();
    let mut mine = |folder: &Value| path(folder).and_then(|p| places.of(p)).is_some_and(|f| f.id == id);
    let open: Vec<Arc<Sess>> = app.sessions.lock().unwrap().values().cloned().collect();
    // an open chat is where its session says; its file may not exist yet
    let held: BTreeSet<&str> = open.iter().map(|s| s.id.as_str()).collect();
    let mut chats: Vec<String> =
        open.iter().filter(|s| mine(&s.folder.lock().unwrap())).map(|s| s.id.clone()).collect();
    chats.extend(app.chats.closed_folders(&held)?.into_iter().filter_map(|(id, folder)| mine(&folder).then_some(id)));
    let count = chats.len();
    let mut gone = Vec::with_capacity(count);
    let mut why = String::new();
    for chat in chats {
        match delete(app, &chat) {
            Ok(()) => gone.push(chat),
            Err(e) => why = e,
        }
    }
    let done = if gone.len() < count {
        Err(format!(
            "{} of {count} chats could not be deleted, so the project stays with them. Remove it again to finish. {why}",
            count - gone.len()
        ))
    } else {
        app.work.remove(id)
    };
    app.emit(json!({"type": "folders"}));
    done.map(|()| gone)
}

//! The agent workspace on this machine: folders the user opened, the tools the model calls in them, and the writes
//! and commands that wait for the user's approval before they happen.
pub mod fs;
pub mod git;
pub mod run;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::paths::Paths;
use basalt_common::util::write_atomic;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Folder {
    pub id: String,
    pub path: PathBuf,
    pub name: String,
}

/// A write or a command the model asked for, held until the user approves or denies it.
pub enum Action {
    Edit(fs::Edit),
    Run(String),
}

impl Action {
    fn describe(&self, id: &str) -> Value {
        match self {
            Action::Edit(e) => json!({"id": id, "kind": "edit", "path": e.rel, "diff": e.diff,
                                      "added": e.added, "removed": e.removed, "create": e.before.is_none()}),
            Action::Run(c) => json!({"id": id, "kind": "run", "command": c}),
        }
    }
}

pub struct Work {
    file: PathBuf,
    folders: Mutex<Vec<Folder>>,
    pending: Mutex<HashMap<String, (String, Action)>>,
}

/// What a tool call answers: its result now, or an action waiting for approval.
pub enum Answer {
    Done(Value),
    Pending(Value),
}

impl Work {
    pub fn load(paths: &Paths) -> Result<Self, String> {
        let file = paths.folders();
        let folders = match std::fs::read_to_string(&file) {
            Ok(t) => serde_json::from_str(&t).map_err(|e| format!("{}: {e}", file.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(format!("{}: {e}", file.display())),
        };
        Ok(Work { file, folders: Mutex::new(folders), pending: Mutex::new(HashMap::new()) })
    }

    fn save(&self, list: &[Folder]) -> Result<(), String> {
        write_atomic(&self.file, serde_json::to_string_pretty(list).map_err(|e| e.to_string())?.as_bytes())
    }

    pub fn folders(&self) -> Vec<Folder> {
        self.folders.lock().unwrap().clone()
    }

    /// Open an existing folder (by absolute path); opening it again answers the same entry.
    pub fn add(&self, path: &str) -> Result<Folder, String> {
        let p = Path::new(path);
        if !p.is_absolute() {
            return Err(format!("{path}: give the folder's full path"));
        }
        let real = p.canonicalize().map_err(|e| format!("{path}: {e}"))?;
        if !real.is_dir() {
            return Err(format!("{path} is not a folder"));
        }
        let mut list = self.folders.lock().unwrap();
        if let Some(f) = list.iter().find(|f| f.path == real) {
            return Ok(f.clone());
        }
        let name = real.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.to_string());
        let f = Folder { id: format!("f_{}", &basalt_common::util::random_token()[..12]), path: real, name };
        list.push(f.clone());
        self.save(&list)?;
        Ok(f)
    }

    pub fn remove(&self, id: &str) -> Result<(), String> {
        let mut list = self.folders.lock().unwrap();
        list.retain(|f| f.id != id);
        self.save(&list)?;
        self.pending.lock().unwrap().retain(|_, (folder, _)| folder != id);
        Ok(())
    }

    pub fn folder(&self, id: &str) -> Result<Folder, String> {
        self.folders.lock().unwrap().iter().find(|f| f.id == id).cloned().ok_or_else(|| format!("no folder {id}"))
    }

    /// One tool call in a folder. read, search and list answer now. edit and run wait for approval, unless `auto`
    /// (the chat's Auto mode) lets them through. A command's output goes to `out` while it runs.
    pub async fn tool(
        &self,
        folder: &str,
        name: &str,
        args: &Value,
        auto: bool,
        out: &(dyn Fn(&str) + Sync),
    ) -> Result<Answer, String> {
        let f = self.folder(folder)?;
        let s = |k: &str| args.get(k).and_then(Value::as_str);
        let n = |k: &str| args.get(k).and_then(Value::as_u64).map(|v| v as usize);
        let need = |k: &str| s(k).ok_or_else(|| format!("{name} needs \"{k}\""));
        let done = |v: Result<Value, String>| v.map(Answer::Done);
        match name {
            "read" => done(fs::read(&f.path, need("path")?, n("from").unwrap_or(1), n("limit")).map(|r| json!(r))),
            "search" => done(fs::search(&f.path, s("path").unwrap_or(""), need("query")?).map(|h| json!({"hits": h}))),
            "list" => {
                done(fs::tree(&f.path, s("path").unwrap_or(""), n("depth").unwrap_or(2)).map(|t| json!({"entries": t})))
            }
            "edit" => {
                let e = fs::plan_edit(&f.path, need("path")?, s("old").unwrap_or(""), need("new")?)?;
                if auto {
                    fs::apply_edit(&e)?;
                    return Ok(Answer::Done(edited(&e)));
                }
                Ok(Answer::Pending(self.hold(folder, Action::Edit(e))))
            }
            "run" => {
                let command = need("command")?.trim().to_string();
                if auto {
                    return Ok(Answer::Done(json!(run::run(&f.path, &command, run::TIMEOUT, out).await?)));
                }
                Ok(Answer::Pending(self.hold(folder, Action::Run(command))))
            }
            _ => Err(format!("no tool {name}: the tools are read, search, list, edit and run")),
        }
    }

    fn hold(&self, folder: &str, a: Action) -> Value {
        let id = format!("a_{}", &basalt_common::util::random_token()[..12]);
        let v = a.describe(&id);
        self.pending.lock().unwrap().insert(id, (folder.to_string(), a));
        v
    }

    /// Approve (do it and answer the result) or deny a held action. Each action is decided once. A command's output
    /// goes to `out` while it runs.
    pub async fn decide(
        &self,
        folder: &str,
        id: &str,
        approve: bool,
        out: &(dyn Fn(&str) + Sync),
    ) -> Result<Value, String> {
        let action = {
            let mut pending = self.pending.lock().unwrap();
            match pending.get(id) {
                None => return Err(format!("no waiting action {id}")),
                Some((owner, _)) if owner != folder => return Err(format!("action {id} belongs to another folder")),
                Some(_) => pending.remove(id).map(|(_, a)| a).expect("present"),
            }
        };
        if !approve {
            return Ok(json!({"denied": true}));
        }
        match action {
            Action::Edit(e) => {
                fs::apply_edit(&e)?;
                Ok(edited(&e))
            }
            Action::Run(c) => Ok(json!(run::run(&self.folder(folder)?.path, &c, run::TIMEOUT, out).await?)),
        }
    }
}

/// An applied edit as its result: the path, its counts and its diff (the chat shows it on the step).
fn edited(e: &fs::Edit) -> Value {
    json!({"path": e.rel, "added": e.added, "removed": e.removed, "diff": e.diff})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn writes_wait_for_approval_and_are_decided_once() {
        let data = tempfile::tempdir().unwrap();
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), "old\n").unwrap();
        let w = Work::load(&Paths::new(data.path().to_path_buf(), None)).unwrap();
        let f = w.add(dir.path().to_str().unwrap()).unwrap();
        assert_eq!(w.add(dir.path().to_str().unwrap()).unwrap().id, f.id);
        assert!(w.add("relative/path").is_err());

        let Answer::Pending(p) =
            w.tool(&f.id, "edit", &json!({"path": "a.txt", "old": "old", "new": "new"}), false, &|_| {}).await.unwrap()
        else {
            panic!("an edit must wait")
        };
        assert_eq!(std::fs::read_to_string(dir.path().join("a.txt")).unwrap(), "old\n");
        let id = p["id"].as_str().unwrap();
        assert!(w.decide("f_other", id, true, &|_| {}).await.is_err());
        let r = w.decide(&f.id, id, true, &|_| {}).await.unwrap();
        assert!(r["diff"].as_str().unwrap().contains("+new"));
        assert_eq!(std::fs::read_to_string(dir.path().join("a.txt")).unwrap(), "new\n");
        assert!(w.decide(&f.id, id, true, &|_| {}).await.is_err());

        let Answer::Pending(r) =
            w.tool(&f.id, "run", &json!({"command": "echo hi > ran.txt"}), false, &|_| {}).await.unwrap()
        else {
            panic!("a command must wait")
        };
        assert_eq!(w.decide(&f.id, r["id"].as_str().unwrap(), false, &|_| {}).await.unwrap()["denied"], true);
        assert!(!dir.path().join("ran.txt").exists());

        let Answer::Done(v) = w.tool(&f.id, "read", &json!({"path": "a.txt"}), false, &|_| {}).await.unwrap() else {
            panic!()
        };
        assert_eq!(v["text"], "1\tnew");
        assert!(w.tool(&f.id, "delete", &json!({}), false, &|_| {}).await.is_err());
        assert_eq!(Work::load(&Paths::new(data.path().to_path_buf(), None)).unwrap().folders(), vec![f]);
    }

    #[tokio::test]
    async fn auto_mode_applies_edits_and_runs_commands_without_asking() {
        let data = tempfile::tempdir().unwrap();
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), "old\n").unwrap();
        let w = Work::load(&Paths::new(data.path().to_path_buf(), None)).unwrap();
        let f = w.add(dir.path().to_str().unwrap()).unwrap();
        let Answer::Done(v) =
            w.tool(&f.id, "edit", &json!({"path": "a.txt", "old": "old", "new": "new"}), true, &|_| {}).await.unwrap()
        else {
            panic!("Auto applies edits without asking")
        };
        assert_eq!((v["added"].as_u64(), v["removed"].as_u64()), (Some(1), Some(1)));
        assert_eq!(std::fs::read_to_string(dir.path().join("a.txt")).unwrap(), "new\n");
        let seen = std::sync::Mutex::new(String::new());
        let Answer::Done(v) = w
            .tool(&f.id, "run", &json!({"command": "echo hi"}), true, &|p| seen.lock().unwrap().push_str(p))
            .await
            .unwrap()
        else {
            panic!("Auto runs commands without asking")
        };
        assert_eq!(v["exit"], 0);
        assert!(seen.lock().unwrap().contains("hi"));
    }
}

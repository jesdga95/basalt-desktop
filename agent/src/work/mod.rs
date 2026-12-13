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
    /// Edits apply without asking (commands still ask, unless allowed).
    #[serde(default)]
    pub auto_edit: bool,
    /// Commands that run without asking: exact command lines the user allowed.
    #[serde(default)]
    pub allow: Vec<String>,
}

/// A change to a folder's approval rules.
#[derive(Deserialize, Default)]
pub struct Rules {
    pub auto_edit: Option<bool>,
    pub allow: Option<Vec<String>>,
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
        let f = Folder {
            id: format!("f_{}", &basalt_common::util::random_token()[..12]),
            path: real,
            name,
            auto_edit: false,
            allow: Vec::new(),
        };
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

    /// Change a folder's approval rules; answers the folder.
    pub fn set_rules(&self, id: &str, r: Rules) -> Result<Folder, String> {
        let mut list = self.folders.lock().unwrap();
        let f = list.iter_mut().find(|f| f.id == id).ok_or_else(|| format!("no folder {id}"))?;
        if let Some(a) = r.auto_edit {
            f.auto_edit = a;
        }
        if let Some(allow) = r.allow {
            f.allow = allow.into_iter().map(|c| c.trim().to_string()).filter(|c| !c.is_empty()).collect();
        }
        let out = f.clone();
        self.save(&list)?;
        Ok(out)
    }

    pub fn folder(&self, id: &str) -> Result<Folder, String> {
        self.folders.lock().unwrap().iter().find(|f| f.id == id).cloned().ok_or_else(|| format!("no folder {id}"))
    }

    /// One tool call in a folder. read, search and list answer now; edit and run wait for approval, unless the
    /// folder applies edits without asking or allows that exact command.
    pub async fn tool(&self, folder: &str, name: &str, args: &Value) -> Result<Answer, String> {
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
                if f.auto_edit {
                    fs::apply_edit(&e)?;
                    return Ok(Answer::Done(
                        json!({"path": e.rel, "added": e.added, "removed": e.removed, "auto": true}),
                    ));
                }
                Ok(Answer::Pending(self.hold(folder, Action::Edit(e))))
            }
            "run" => {
                let command = need("command")?.trim().to_string();
                if f.allow.contains(&command) {
                    let mut v = json!(run::run(&f.path, &command, run::TIMEOUT).await?);
                    v["auto"] = json!(true);
                    return Ok(Answer::Done(v));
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

    /// Approve (do it and answer the result) or deny a held action. Each action is decided once. `always` on an
    /// approved command adds it to the folder's allowed commands.
    pub async fn decide(&self, folder: &str, id: &str, approve: bool, always: bool) -> Result<Value, String> {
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
                Ok(json!({"path": e.rel, "added": e.added, "removed": e.removed}))
            }
            Action::Run(c) => {
                let f = self.folder(folder)?;
                if always && !f.allow.contains(&c) {
                    let mut allow = f.allow.clone();
                    allow.push(c.clone());
                    self.set_rules(folder, Rules { allow: Some(allow), ..Rules::default() })?;
                }
                Ok(json!(run::run(&f.path, &c, run::TIMEOUT).await?))
            }
        }
    }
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
            w.tool(&f.id, "edit", &json!({"path": "a.txt", "old": "old", "new": "new"})).await.unwrap()
        else {
            panic!("an edit must wait")
        };
        assert_eq!(std::fs::read_to_string(dir.path().join("a.txt")).unwrap(), "old\n");
        let id = p["id"].as_str().unwrap();
        assert!(w.decide("f_other", id, true, false).await.is_err());
        w.decide(&f.id, id, true, false).await.unwrap();
        assert_eq!(std::fs::read_to_string(dir.path().join("a.txt")).unwrap(), "new\n");
        assert!(w.decide(&f.id, id, true, false).await.is_err());

        let Answer::Pending(r) = w.tool(&f.id, "run", &json!({"command": "echo hi > ran.txt"})).await.unwrap() else {
            panic!("a command must wait")
        };
        assert_eq!(w.decide(&f.id, r["id"].as_str().unwrap(), false, false).await.unwrap()["denied"], true);
        assert!(!dir.path().join("ran.txt").exists());

        let Answer::Done(v) = w.tool(&f.id, "read", &json!({"path": "a.txt"})).await.unwrap() else { panic!() };
        assert_eq!(v["text"], "1\tnew");
        assert!(w.tool(&f.id, "delete", &json!({})).await.is_err());
        assert_eq!(Work::load(&Paths::new(data.path().to_path_buf(), None)).unwrap().folders(), vec![f]);
    }

    #[tokio::test]
    async fn folder_rules_let_edits_and_allowed_commands_through() {
        let data = tempfile::tempdir().unwrap();
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), "old\n").unwrap();
        let w = Work::load(&Paths::new(data.path().to_path_buf(), None)).unwrap();
        let f = w.add(dir.path().to_str().unwrap()).unwrap();
        w.set_rules(&f.id, Rules { auto_edit: Some(true), ..Rules::default() }).unwrap();
        let Answer::Done(v) =
            w.tool(&f.id, "edit", &json!({"path": "a.txt", "old": "old", "new": "new"})).await.unwrap()
        else {
            panic!("the folder applies edits without asking")
        };
        assert_eq!(v["auto"], true);
        assert_eq!(std::fs::read_to_string(dir.path().join("a.txt")).unwrap(), "new\n");

        let cmd = "echo hi";
        let Answer::Pending(p) = w.tool(&f.id, "run", &json!({"command": cmd})).await.unwrap() else {
            panic!("a new command asks")
        };
        w.decide(&f.id, p["id"].as_str().unwrap(), true, true).await.unwrap();
        assert_eq!(w.folder(&f.id).unwrap().allow, vec![cmd.to_string()]);
        let Answer::Done(v) = w.tool(&f.id, "run", &json!({"command": format!(" {cmd} ")})).await.unwrap() else {
            panic!("an allowed command runs")
        };
        assert_eq!(v["exit"], 0);
        assert!(matches!(w.tool(&f.id, "run", &json!({"command": "echo other"})).await.unwrap(), Answer::Pending(_)));
        let reloaded = Work::load(&Paths::new(data.path().to_path_buf(), None)).unwrap();
        assert!(reloaded.folder(&f.id).unwrap().auto_edit);
    }
}

//! The agent workspace on this machine: folders the user opened, the tools the model calls in them, and the writes
//! and commands that wait for the user's approval before they happen.
pub mod fs;
pub mod git;
pub mod image;
pub mod run;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use crate::paths::Paths;
use basalt_common::util::write_atomic;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Folder {
    pub id: String,
    pub path: PathBuf,
    pub name: String,
    /// Command prefixes the user allowed always in this folder: a command they start runs without asking.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allow: Vec<String>,
}

/// A folder as `folders.json` holds it. The file is in the order the app shows, new folders first. A file with `used`
/// (when a chat last picked the folder) was written oldest first: it is read in the order of that time, latest first.
#[derive(Deserialize)]
struct Saved {
    #[serde(flatten)]
    folder: Folder,
    used: Option<u64>,
}

/// The list to find a saved path in. Made once for many chats: a path is looked up on the disk at most once.
pub struct Places {
    folders: Vec<Folder>,
    seen: HashMap<PathBuf, Option<usize>>,
}

impl Places {
    /// The folder a saved path belongs to: the one with that path, else the one its real path leads to now (as `add`
    /// would find it).
    pub fn of(&mut self, path: &Path) -> Option<&Folder> {
        let folders = &self.folders;
        let at = *self.seen.entry(path.to_path_buf()).or_insert_with(|| {
            let at = |p: &Path| folders.iter().position(|f| f.path == p);
            at(&basalt_common::realpath::plain(path.to_path_buf()))
                .or_else(|| at(&basalt_common::realpath::real_path(path).ok()?))
        });
        at.map(|i| &self.folders[i])
    }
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
            // a command that chains no other can be allowed always; its first two words are the prefix offered
            Action::Run(c) if !chains(c) => json!({"id": id, "kind": "run", "command": c,
                "prefix": c.split_whitespace().take(2).collect::<Vec<_>>().join(" ")}),
            Action::Run(c) => json!({"id": id, "kind": "run", "command": c}),
        }
    }
}

/// Saved folders with `\\?\` paths (kept by earlier versions) in their plain form, and folders that became the same
/// path merged into the first of them, which keeps its id and the commands allowed in either.
fn normalized(mut list: Vec<Saved>) -> Vec<Folder> {
    list.sort_by_key(|f| std::cmp::Reverse(f.used));
    let mut out: Vec<Folder> = Vec::new();
    for mut f in list.into_iter().map(|f| f.folder) {
        f.path = basalt_common::realpath::plain(f.path);
        match out.iter_mut().find(|o| o.path == f.path) {
            Some(o) => {
                for a in f.allow {
                    if !o.allow.contains(&a) {
                        o.allow.push(a);
                    }
                }
            }
            None => out.push(f),
        }
    }
    out
}

/// A new entry for the folder at `path`.
fn named(path: PathBuf) -> Folder {
    let name = path.file_name().map_or_else(|| path.to_string_lossy(), |n| n.to_string_lossy()).into_owned();
    Folder { id: format!("f_{}", &basalt_common::util::random_token()[..12]), path, name, allow: Vec::new() }
}

pub struct Work {
    file: PathBuf,
    folders: Mutex<Vec<Folder>>,
    pending: Mutex<HashMap<String, (String, Action)>>,
}

/// How a tool call may run: edits and commands without asking (Auto mode), and what a command may use.
#[derive(Clone, Copy, Debug)]
pub struct Rules {
    pub auto: bool,
    pub limits: run::Limits,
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
        Ok(Work { file, folders: Mutex::new(normalized(folders)), pending: Mutex::new(HashMap::new()) })
    }

    fn save(&self, list: &[Folder]) -> Result<(), String> {
        write_atomic(&self.file, serde_json::to_string_pretty(list).map_err(|e| e.to_string())?.as_bytes())
    }

    /// The open folders, the newest first. Working in one does not move it.
    pub fn folders(&self) -> Vec<Folder> {
        self.folders.lock().unwrap().clone()
    }

    pub fn places(&self) -> Places {
        Places { folders: self.folders(), seen: HashMap::new() }
    }

    /// Put the folders of these saved paths that are not in the list at its end, as given. They are written with the
    /// next change; until then every start finds the same ones.
    pub fn adopt<'a>(&self, paths: impl Iterator<Item = &'a Path>) {
        let mut places = self.places();
        for path in paths {
            if places.of(path).is_some() {
                continue;
            }
            let real = basalt_common::realpath::real_path(path)
                .unwrap_or_else(|_| basalt_common::realpath::plain(path.to_path_buf()));
            let f = named(real);
            self.folders.lock().unwrap().push(f.clone());
            places.folders.push(f);
            places.seen.clear();
        }
    }

    /// Open an existing folder (by absolute path): a new one goes on top; opening it again answers the same entry.
    pub fn add(&self, path: &str) -> Result<Folder, String> {
        let p = Path::new(path);
        if !p.is_absolute() {
            return Err(format!("{path}: give the folder's full path"));
        }
        let real = basalt_common::realpath::real_path(p).map_err(|e| format!("{path}: {e}"))?;
        if !real.is_dir() {
            return Err(format!("{path} is not a folder"));
        }
        let mut list = self.folders.lock().unwrap();
        if let Some(f) = list.iter().find(|f| f.path == real) {
            return Ok(f.clone());
        }
        let f = named(real);
        list.insert(0, f.clone());
        self.save(&list)?;
        Ok(f)
    }

    /// Forget a folder and the commands allowed in it. The list keeps it when it cannot be written.
    pub fn remove(&self, id: &str) -> Result<(), String> {
        let mut list = self.folders.lock().unwrap();
        let left: Vec<_> = list.iter().filter(|f| f.id != id).cloned().collect();
        self.save(&left)?;
        *list = left;
        self.pending.lock().unwrap().retain(|_, (folder, _)| folder != id);
        Ok(())
    }

    pub fn folder(&self, id: &str) -> Result<Folder, String> {
        self.folders.lock().unwrap().iter().find(|f| f.id == id).cloned().ok_or_else(|| format!("no folder {id}"))
    }

    /// One tool call in a folder. read, search and list answer now. write, edit and run wait for approval, unless `auto`
    /// (the chat's Auto mode) lets them through. A command's output goes to `out` while it runs, and `cancel` ends it; `limits`
    /// are its time and the output the result keeps.
    pub async fn tool(
        &self,
        folder: &str,
        name: &str,
        args: &Value,
        rules: &Rules,
        cancel: &CancellationToken,
        out: &(dyn Fn(&str) + Sync),
    ) -> Result<Answer, String> {
        let (auto, limits) = (rules.auto, &rules.limits);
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
            "view_image" => done(image::view(&f.path, need("path")?).map(|v| json!(v))),
            "write" | "edit" => {
                let e = if name == "write" {
                    fs::plan_edit(&f.path, need("path")?, None, need("content")?)?
                } else {
                    fs::plan_edit(&f.path, need("path")?, Some(need("old")?), need("new")?)?
                };
                if auto {
                    fs::apply_edit(&e)?;
                    return Ok(Answer::Done(edited(&e)));
                }
                Ok(Answer::Pending(self.hold(folder, Action::Edit(e))))
            }
            "run" => {
                let command = need("command")?.trim().to_string();
                if let Some(why) = run::refused(&command) {
                    return Err(why.into());
                }
                if auto || allowed(&f.allow, &command) {
                    return Ok(Answer::Done(json!(run::run(&f.path, &command, limits, cancel, out).await?)));
                }
                Ok(Answer::Pending(self.hold(folder, Action::Run(command))))
            }
            _ => Err(format!("no tool {name}: the tools are read, search, list, view_image, write, edit and run")),
        }
    }

    /// Allow always: commands starting with `prefix` run without asking in the folder from now on.
    pub fn allow(&self, folder: &str, prefix: &str) -> Result<(), String> {
        let p = words(prefix);
        let mut list = self.folders.lock().unwrap();
        let f = list.iter_mut().find(|f| f.id == folder).ok_or_else(|| format!("no folder {folder}"))?;
        if p.is_empty() || f.allow.contains(&p) {
            return Ok(());
        }
        f.allow.push(p);
        self.save(&list)
    }

    /// Take a prefix off the folder's allowed commands: they ask again.
    pub fn unallow(&self, folder: &str, prefix: &str) -> Result<(), String> {
        let mut list = self.folders.lock().unwrap();
        let f = list.iter_mut().find(|f| f.id == folder).ok_or_else(|| format!("no folder {folder}"))?;
        let before = f.allow.len();
        f.allow.retain(|p| p != prefix);
        if f.allow.len() == before {
            return Err(format!("\"{prefix}\" is not allowed in this folder"));
        }
        self.save(&list)
    }

    /// The prefix the user wants to allow always for held command `id`, checked against it: it must start the
    /// command at a word boundary, and a command that chains others is never allowed always.
    pub fn check_prefix(&self, id: &str, prefix: &str) -> Result<String, String> {
        let pending = self.pending.lock().unwrap();
        let Some((_, Action::Run(c))) = pending.get(id) else {
            return Err(format!("{id} is not a command waiting for you"));
        };
        let p = words(prefix);
        if p.is_empty() {
            return Err("Type the start of the command to allow".into());
        }
        if chains(c) || !allowed(std::slice::from_ref(&p), c) {
            return Err(format!("\"{p}\" does not start this command: edit it, or allow once"));
        }
        Ok(p)
    }

    fn hold(&self, folder: &str, a: Action) -> Value {
        let id = format!("a_{}", &basalt_common::util::random_token()[..12]);
        let v = a.describe(&id);
        self.pending.lock().unwrap().insert(id, (folder.to_string(), a));
        v
    }

    /// Approve (do it and answer the result) or deny a held action. Each action is decided once. A command's output
    /// goes to `out` while it runs, and `cancel` ends it.
    pub async fn decide(
        &self,
        folder: &str,
        id: &str,
        approve: bool,
        limits: &run::Limits,
        cancel: &CancellationToken,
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
            Action::Run(c) => Ok(json!(run::run(&self.folder(folder)?.path, &c, limits, cancel, out).await?)),
        }
    }
}

/// The command with its whitespace collapsed to single spaces.
fn words(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Shell operators that let one command start another or redirect it: such a command always asks.
fn chains(c: &str) -> bool {
    [";", "&", "|", ">", "<", "`", "$(", "\n", "\r"].iter().any(|op| c.contains(op))
}

/// Whether one of the allowed prefixes covers `command`, at a word boundary ("git status" never covers
/// "git statusx").
fn allowed(list: &[String], command: &str) -> bool {
    if chains(command) {
        return false;
    }
    let c = words(command);
    list.iter().any(|p| !p.is_empty() && (c == *p || c.strip_prefix(p.as_str()).is_some_and(|r| r.starts_with(' '))))
}

/// An applied edit as its result: the path, its counts and its diff (the chat shows it on the step).
fn edited(e: &fs::Edit) -> Value {
    json!({"path": e.rel, "added": e.added, "removed": e.removed, "diff": e.diff})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(auto: bool) -> Rules {
        Rules { auto, limits: LIM }
    }

    const LIM: run::Limits = run::Limits { timeout: Some(std::time::Duration::from_secs(600)), output_max: 16 << 10 };

    #[test]
    fn new_folders_go_on_top_and_opening_one_again_does_not_move_it() {
        let data = tempfile::tempdir().unwrap();
        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let w = Work::load(&Paths::new(data.path().to_path_buf(), None)).unwrap();
        let fa = w.add(a.path().to_str().unwrap()).unwrap();
        let fb = w.add(b.path().to_str().unwrap()).unwrap();
        assert_eq!(w.add(a.path().to_str().unwrap()).unwrap(), fa);
        assert_eq!(w.folders(), vec![fb.clone(), fa.clone()]);
        // kept across a restart
        let again = Work::load(&Paths::new(data.path().to_path_buf(), None)).unwrap();
        assert_eq!(again.folders(), vec![fb, fa]);
    }

    #[test]
    fn folders_saved_with_a_time_keep_the_order_they_were_shown_in() {
        let data = tempfile::tempdir().unwrap();
        let paths = Paths::new(data.path().to_path_buf(), None);
        let ids = |w: &Work| w.folders().into_iter().map(|f| f.id).collect::<Vec<_>>();
        std::fs::write(
            paths.folders(),
            r#"[{"id":"f_1","path":"/x/one","name":"one","used":5},
                {"id":"f_2","path":"/x/two","name":"two","allow":["make"],"used":9},
                {"id":"f_3","path":"/x/three","name":"three"},{"id":"f_4","path":"/x/four","name":"four","used":0}]"#,
        )
        .unwrap();
        let w = Work::load(&paths).unwrap();
        assert_eq!(ids(&w), ["f_2", "f_1", "f_4", "f_3"]);
        assert_eq!(w.folder("f_2").unwrap().allow, ["make"]);
        // the first change writes that order, and it holds from then on
        w.allow("f_4", "ls").unwrap();
        assert!(!std::fs::read_to_string(paths.folders()).unwrap().contains("used"));
        assert_eq!(ids(&Work::load(&paths).unwrap()), ["f_2", "f_1", "f_4", "f_3"]);
    }

    #[test]
    fn a_saved_path_finds_its_folder_as_opening_it_would() {
        let data = tempfile::tempdir().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let w = Work::load(&Paths::new(data.path().to_path_buf(), None)).unwrap();
        std::fs::create_dir(dir.path().join("a")).unwrap();
        let f = w.add(dir.path().join("a").to_str().unwrap()).unwrap();
        let of = |p: PathBuf| w.places().of(&p).map(|f| f.id.clone());
        assert_eq!(of(f.path.clone()), Some(f.id.clone()));
        assert_eq!(of(f.path.join("")), Some(f.id.clone()), "a trailing separator");
        assert_eq!(of(dir.path().join("a/../a")), Some(f.id.clone()), "a path that leads there");
        assert_eq!(of(dir.path().join("b")), None);
        assert_eq!(of(dir.path().to_path_buf()), None, "the folder above is another one");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&f.path, dir.path().join("link")).unwrap();
            assert_eq!(of(dir.path().join("link")), Some(f.id.clone()));
        }
        // the folder is gone from the disk: its own path still finds it
        std::fs::remove_dir(&f.path).unwrap();
        assert_eq!(of(f.path.clone()), Some(f.id));
    }

    #[test]
    fn a_verbatim_path_finds_the_plain_folder() {
        let data = tempfile::tempdir().unwrap();
        let paths = Paths::new(data.path().to_path_buf(), None);
        std::fs::write(paths.folders(), r#"[{"id":"f_1","path":"C:\\Users\\alex\\Docs","name":"Docs"}]"#).unwrap();
        let w = Work::load(&paths).unwrap();
        assert!(w.places().of(Path::new(r"\\?\C:\Users\alex\Docs")).is_some());
        #[cfg(windows)]
        assert!(w.places().of(Path::new(r"C:/Users/alex/Docs/")).is_some());
    }

    #[test]
    fn a_list_that_cannot_be_written_keeps_the_folder() {
        let data = tempfile::tempdir().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = data.path().join("agent");
        std::fs::create_dir(&root).unwrap();
        let w = Work::load(&Paths::new(root.clone(), None)).unwrap();
        let f = w.add(dir.path().to_str().unwrap()).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        std::fs::write(&root, "in the way").unwrap();
        assert!(w.remove(&f.id).is_err());
        assert_eq!(w.folders(), vec![f]);
    }

    #[test]
    fn saved_verbatim_folders_load_plain_and_merge() {
        let data = tempfile::tempdir().unwrap();
        let paths = Paths::new(data.path().to_path_buf(), None);
        let folder = |id: &str, path: &str, allow: &[&str], used: u64| json!({"id": id, "path": path, "name": "Documents", "allow": allow, "used": used});
        let saved = vec![
            folder("f_old", r"\\?\C:\Users\alex\Documents", &["git status"], 5),
            folder("f_new", r"C:\Users\alex\Documents", &["cargo test", "git status"], 9),
            folder("f_net", r"\\?\UNC\srv\share\x", &[], 1),
            folder("f_odd", r"\\?\C:\a\nul", &[], 2),
        ];
        std::fs::write(paths.folders(), serde_json::to_string(&saved).unwrap()).unwrap();
        let mut got = Work::load(&paths).unwrap().folders();
        got.sort_by_key(|f| f.id.clone());
        assert_eq!(got.len(), 3);
        let docs = got.iter().find(|f| f.id == "f_new").unwrap();
        assert_eq!(docs.path, PathBuf::from(r"C:\Users\alex\Documents"));
        assert_eq!(docs.allow, vec!["cargo test".to_string(), "git status".to_string()]);
        assert_eq!(got.iter().find(|f| f.id == "f_net").unwrap().path, PathBuf::from(r"\\srv\share\x"));
        assert_eq!(got.iter().find(|f| f.id == "f_odd").unwrap().path, PathBuf::from(r"\\?\C:\a\nul"));
    }

    #[test]
    fn an_allowed_command_can_be_taken_back() {
        let data = tempfile::tempdir().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let w = Work::load(&Paths::new(data.path().to_path_buf(), None)).unwrap();
        let f = w.add(dir.path().to_str().unwrap()).unwrap();
        w.allow(&f.id, "git  status").unwrap();
        w.allow(&f.id, "cargo test").unwrap();
        assert_eq!(w.folder(&f.id).unwrap().allow, ["git status", "cargo test"]);
        w.unallow(&f.id, "git status").unwrap();
        assert_eq!(w.folder(&f.id).unwrap().allow, ["cargo test"]);
        assert!(w.unallow(&f.id, "git status").is_err());
        let again = Work::load(&Paths::new(data.path().to_path_buf(), None)).unwrap();
        assert_eq!(again.folder(&f.id).unwrap().allow, ["cargo test"]);
    }

    #[tokio::test]
    async fn writes_wait_for_approval_and_are_decided_once() {
        let data = tempfile::tempdir().unwrap();
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), "old\n").unwrap();
        let w = Work::load(&Paths::new(data.path().to_path_buf(), None)).unwrap();
        let f = w.add(dir.path().to_str().unwrap()).unwrap();
        assert_eq!(w.add(dir.path().to_str().unwrap()).unwrap().id, f.id);
        assert!(w.add("relative/path").is_err());

        let Answer::Pending(p) = w
            .tool(
                &f.id,
                "edit",
                &json!({"path": "a.txt", "old": "old", "new": "new"}),
                &rules(false),
                &CancellationToken::new(),
                &|_| {},
            )
            .await
            .unwrap()
        else {
            panic!("an edit must wait")
        };
        assert_eq!(std::fs::read_to_string(dir.path().join("a.txt")).unwrap(), "old\n");
        let id = p["id"].as_str().unwrap();
        assert!(w.decide("f_other", id, true, &LIM, &CancellationToken::new(), &|_| {}).await.is_err());
        let r = w.decide(&f.id, id, true, &LIM, &CancellationToken::new(), &|_| {}).await.unwrap();
        assert!(r["diff"].as_str().unwrap().contains("+new"));
        assert_eq!(std::fs::read_to_string(dir.path().join("a.txt")).unwrap(), "new\n");
        assert!(w.decide(&f.id, id, true, &LIM, &CancellationToken::new(), &|_| {}).await.is_err());

        let Answer::Pending(r) = w
            .tool(
                &f.id,
                "run",
                &json!({"command": "echo hi > ran.txt"}),
                &rules(false),
                &CancellationToken::new(),
                &|_| {},
            )
            .await
            .unwrap()
        else {
            panic!("a command must wait")
        };
        assert_eq!(
            w.decide(&f.id, r["id"].as_str().unwrap(), false, &LIM, &CancellationToken::new(), &|_| {}).await.unwrap()
                ["denied"],
            true
        );
        assert!(!dir.path().join("ran.txt").exists());

        let Answer::Done(v) = w
            .tool(&f.id, "read", &json!({"path": "a.txt"}), &rules(false), &CancellationToken::new(), &|_| {})
            .await
            .unwrap()
        else {
            panic!()
        };
        assert_eq!(v["text"], "1\tnew");
        assert!(w.tool(&f.id, "delete", &json!({}), &rules(false), &CancellationToken::new(), &|_| {}).await.is_err());
        let kept = Work::load(&Paths::new(data.path().to_path_buf(), None)).unwrap().folders();
        assert_eq!(kept.iter().map(|k| k.id.clone()).collect::<Vec<_>>(), vec![f.id]);
    }

    #[tokio::test]
    async fn a_write_waits_like_an_edit_and_auto_applies_it() {
        let data = tempfile::tempdir().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let w = Work::load(&Paths::new(data.path().to_path_buf(), None)).unwrap();
        let f = w.add(dir.path().to_str().unwrap()).unwrap();
        let args = json!({"path": "sub/new.txt", "content": "hi\n"});
        let Answer::Pending(p) =
            w.tool(&f.id, "write", &args, &rules(false), &CancellationToken::new(), &|_| {}).await.unwrap()
        else {
            panic!("a write must wait")
        };
        assert_eq!(p["create"], true);
        assert!(!dir.path().join("sub/new.txt").exists());
        w.decide(&f.id, p["id"].as_str().unwrap(), true, &LIM, &CancellationToken::new(), &|_| {}).await.unwrap();
        assert_eq!(std::fs::read_to_string(dir.path().join("sub/new.txt")).unwrap(), "hi\n");
        let again = json!({"path": "sub/new.txt", "content": "yo\n"});
        let Answer::Done(v) =
            w.tool(&f.id, "write", &again, &rules(true), &CancellationToken::new(), &|_| {}).await.unwrap()
        else {
            panic!("Auto applies writes without asking")
        };
        assert_eq!((v["added"].as_u64(), v["removed"].as_u64()), (Some(1), Some(1)));
        assert_eq!(std::fs::read_to_string(dir.path().join("sub/new.txt")).unwrap(), "yo\n");
        // edit needs old, and never creates
        assert!(w
            .tool(
                &f.id,
                "edit",
                &json!({"path": "sub/new.txt", "new": "x"}),
                &rules(true),
                &CancellationToken::new(),
                &|_| {}
            )
            .await
            .is_err());
        let gone = json!({"path": "nope.txt", "old": "a", "new": "b"});
        assert!(w
            .tool(&f.id, "edit", &gone, &rules(true), &CancellationToken::new(), &|_| {})
            .await
            .err()
            .unwrap()
            .contains("use write"));
    }

    #[tokio::test]
    async fn an_allowed_prefix_runs_its_commands_without_asking_and_is_kept() {
        let data = tempfile::tempdir().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let w = Work::load(&Paths::new(data.path().to_path_buf(), None)).unwrap();
        let f = w.add(dir.path().to_str().unwrap()).unwrap();
        let held = |c: &'static str| {
            let w = &w;
            let id = f.id.clone();
            async move {
                matches!(
                    w.tool(&id, "run", &json!({"command": c}), &rules(false), &CancellationToken::new(), &|_| {})
                        .await
                        .unwrap(),
                    Answer::Pending(_)
                )
            }
        };
        let Answer::Pending(p) = w
            .tool(
                &f.id,
                "run",
                &json!({"command": "echo  hi there"}),
                &rules(false),
                &CancellationToken::new(),
                &|_| {},
            )
            .await
            .unwrap()
        else {
            panic!("a command must wait")
        };
        assert_eq!(p["prefix"], "echo hi");
        let id = p["id"].as_str().unwrap();
        assert!(w.check_prefix(id, "ls").is_err());
        assert!(w.check_prefix(id, "ech").is_err());
        assert_eq!(w.check_prefix(id, " echo   hi ").unwrap(), "echo hi");
        w.allow(&f.id, "echo hi").unwrap();
        assert!(!held("echo hi again").await);
        assert!(!held("echo hi").await);
        assert!(held("echo hiya").await);
        assert!(held("echo hi; rm x").await);
        assert!(held("echo hi > out.txt").await);
        let again = Work::load(&Paths::new(data.path().to_path_buf(), None)).unwrap();
        assert_eq!(again.folders()[0].allow, vec!["echo hi".to_string()]);
        let Answer::Pending(p) = w
            .tool(&f.id, "run", &json!({"command": "echo a | cat"}), &rules(false), &CancellationToken::new(), &|_| {})
            .await
            .unwrap()
        else {
            panic!("a chained command must wait")
        };
        assert!(p.get("prefix").is_none());
        assert!(w.check_prefix(p["id"].as_str().unwrap(), "echo a").is_err());
    }

    #[tokio::test]
    async fn auto_mode_applies_edits_and_runs_commands_without_asking() {
        let data = tempfile::tempdir().unwrap();
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), "old\n").unwrap();
        let w = Work::load(&Paths::new(data.path().to_path_buf(), None)).unwrap();
        let f = w.add(dir.path().to_str().unwrap()).unwrap();
        let Answer::Done(v) = w
            .tool(
                &f.id,
                "edit",
                &json!({"path": "a.txt", "old": "old", "new": "new"}),
                &rules(true),
                &CancellationToken::new(),
                &|_| {},
            )
            .await
            .unwrap()
        else {
            panic!("Auto applies edits without asking")
        };
        assert_eq!((v["added"].as_u64(), v["removed"].as_u64()), (Some(1), Some(1)));
        assert_eq!(std::fs::read_to_string(dir.path().join("a.txt")).unwrap(), "new\n");
        let seen = std::sync::Mutex::new(String::new());
        let Answer::Done(v) = w
            .tool(&f.id, "run", &json!({"command": "echo hi"}), &rules(true), &CancellationToken::new(), &|p| {
                seen.lock().unwrap().push_str(p)
            })
            .await
            .unwrap()
        else {
            panic!("Auto runs commands without asking")
        };
        assert_eq!(v["exit"], 0);
        assert!(seen.lock().unwrap().contains("hi"));
    }
}

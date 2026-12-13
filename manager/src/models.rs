//! Model packs: the `.basalt` files in the model folders, the engine's model catalog, pack files on Hugging Face with
//! their sizes and hashes, and resumable downloads into the writable folder.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde::Serialize;
use serde_json::{json, Value};

use crate::events::Hub;
use crate::settings::ModelDir;
use basalt_common::fetch;

#[derive(Debug, Serialize, Clone)]
pub struct LocalPack {
    pub file: String,
    pub path: PathBuf,
    pub dir: PathBuf,
    pub size: u64,
    pub writable: bool,
    /// The catalog id this pack belongs to, when its name says so.
    pub model: Option<String>,
}

/// Catalog id for a pack file name: the longest id the file name starts with.
pub fn match_model(file: &str, catalog: &Value) -> Option<String> {
    catalog["models"]
        .as_array()?
        .iter()
        .filter_map(|m| m["id"].as_str())
        .filter(|id| file.to_ascii_lowercase().starts_with(&id.to_ascii_lowercase()))
        .max_by_key(|id| id.len())
        .map(str::to_string)
}

pub fn local(dirs: &[ModelDir], catalog: &Value) -> Vec<LocalPack> {
    let mut out = Vec::new();
    for d in dirs {
        for e in std::fs::read_dir(&d.path).into_iter().flatten().filter_map(|e| e.ok()) {
            let file = e.file_name().to_string_lossy().into_owned();
            if !file.ends_with(".basalt") {
                continue;
            }
            let size = e.metadata().map(|m| m.len()).unwrap_or(0);
            out.push(LocalPack {
                model: match_model(&file, catalog),
                path: e.path(),
                dir: d.path.clone(),
                size,
                writable: d.writable,
                file,
            });
        }
    }
    out.sort_by(|a, b| a.file.cmp(&b.file));
    out
}

/// The places a pack usually ends up when a person downloaded it by hand: Downloads, a `models` folder in the home
/// folder, and a `models` folder at the top of each mounted drive on Linux.
pub fn usual_dirs() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from) {
        for d in ["Downloads", "models", "Models", "Documents/models", "Desktop"] {
            v.push(home.join(d));
        }
    }
    for root in ["/mnt", "/media"] {
        for e in std::fs::read_dir(root).into_iter().flatten().filter_map(|e| e.ok()) {
            v.push(e.path().join("models"));
        }
    }
    v
}

/// The model folders an existing Basalt install already uses: the folder of each `model` in a `basalt_config.json`, read
/// only and never written. A relative `model` resolves against the config's own folder, as the engine does. The configs
/// looked at are the Manager's own and the ones a hand-made install keeps in the home folder.
pub fn config_dirs(configs: &[PathBuf]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for cfg in configs {
        let Ok(text) = std::fs::read_to_string(cfg) else { continue };
        let Ok(v) = serde_json::from_str::<Value>(&crate::config::strip_comments(&text)) else { continue };
        let base = cfg.parent().unwrap_or(Path::new("."));
        for m in v["models"].as_array().into_iter().flatten() {
            let Some(file) = m["model"].as_str() else { continue };
            if let Some(dir) = base.join(file).parent().map(Path::to_path_buf) {
                if dir.is_dir() && !out.contains(&dir) {
                    out.push(dir);
                }
            }
        }
    }
    out
}

/// Everywhere a pack may already be: the usual places and the folders an existing config names.
pub fn known_dirs(paths: &crate::settings::Paths) -> Vec<PathBuf> {
    let mut configs = vec![paths.config()];
    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from) {
        for d in ["basalt", "Basalt", ".basalt", ".config/basalt"] {
            configs.push(home.join(d).join("basalt_config.json"));
        }
    }
    let mut out = config_dirs(&configs);
    for u in usual_dirs() {
        if !out.contains(&u) {
            out.push(u);
        }
    }
    out
}

/// The folder that already holds part of `file`, so a download picks up where it stopped instead of starting again
/// somewhere else.
pub fn resume_dir(known: &[PathBuf], file: &str) -> Option<PathBuf> {
    known
        .iter()
        .find(|d| {
            partials(d).iter().any(|(f, have)| f == file && *have > 0) && !is_readonly(&d.join(format!("{file}.part")))
        })
        .cloned()
}

fn is_readonly(p: &Path) -> bool {
    std::fs::metadata(p).map(|m| m.permissions().readonly()).unwrap_or(false)
}

/// The packs in the Manager's folders, and the packs a person already put in the usual places. A pack found only in a
/// usual place counts when its size is near what the model's pack should be, so a half-copied file does not.
pub fn local_found(dirs: &[ModelDir], catalog: &Value, usual: &[PathBuf]) -> Vec<LocalPack> {
    let mut out = local(dirs, catalog);
    let extra: Vec<ModelDir> = usual
        .iter()
        .filter(|u| !dirs.iter().any(|d| &d.path == *u))
        .map(|u| ModelDir { path: u.clone(), writable: false })
        .collect();
    for p in local(&extra, catalog) {
        let whole = p
            .model
            .as_deref()
            .and_then(crate::recommend::pack_gib)
            .is_some_and(|gib| p.size as f64 >= gib * 1073741824.0 * 0.9);
        if whole {
            out.push(p);
        }
    }
    out.sort_by(|a, b| a.file.cmp(&b.file));
    out
}

pub fn writable_dir(dirs: &[ModelDir]) -> Option<&ModelDir> {
    dirs.iter().find(|d| d.writable)
}

/// `https://huggingface.co/jesdga/Qwen4-35B-A3B-Basalt` as `jesdga/Qwen4-35B-A3B-Basalt`.
pub fn repo_of(pack_url: &str) -> Option<String> {
    let rest = pack_url.strip_prefix("https://huggingface.co/")?;
    let mut parts = rest.split('/');
    let (owner, name) = (parts.next()?, parts.next()?);
    (!owner.is_empty() && !name.is_empty()).then(|| format!("{owner}/{name}"))
}

#[derive(Debug, Serialize, Clone, PartialEq)]
pub struct RemoteFile {
    pub file: String,
    pub size: u64,
    pub sha256: String,
    /// The commit the size and hash come from; the file is downloaded at that same commit.
    pub revision: String,
}

/// The `.basalt` files of a Hugging Face tree listing, with their LFS sha256.
pub fn parse_tree(tree: &Value, revision: &str) -> Vec<RemoteFile> {
    tree.as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let path = e["path"].as_str()?;
            if !path.ends_with(".basalt") {
                return None;
            }
            let lfs = &e["lfs"];
            Some(RemoteFile {
                file: path.to_string(),
                size: lfs["size"].as_u64().or_else(|| e["size"].as_u64())?,
                sha256: lfs["oid"].as_str()?.to_string(),
                revision: revision.to_string(),
            })
        })
        .collect()
}

/// The pack of `model` among a repo's files: the file names that start with the model's id, the NVFP4 one first. A repo
/// that holds one model's packs only (no name starts with the id) falls back to its NVFP4 file, then its first.
pub fn pick_file(files: &[RemoteFile], model: &str) -> Option<RemoteFile> {
    let id = model.to_ascii_lowercase();
    let mine: Vec<&RemoteFile> = files.iter().filter(|f| f.file.to_ascii_lowercase().starts_with(&id)).collect();
    let pool: Vec<&RemoteFile> = if mine.is_empty() { files.iter().collect() } else { mine };
    pool.iter().find(|f| f.file.to_ascii_lowercase().contains("nvfp4")).or(pool.first()).map(|f| (*f).clone())
}

pub async fn remote_files(http: &reqwest::Client, repo: &str) -> Result<Vec<RemoteFile>, String> {
    // Resolve main to its commit once: the hashes of the listing and the bytes of the download must be of the same
    // commit, even if the repo is pushed to while the file comes in.
    let url = format!("https://huggingface.co/api/models/{repo}/revision/main");
    let resp = http.get(&url).send().await.map_err(|e| format!("{url}: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("{url}: HTTP {}", resp.status()));
    }
    let info: Value = resp.json().await.map_err(|e| format!("{url}: {e}"))?;
    let revision = info["sha"]
        .as_str()
        .filter(|s| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or(format!("{url}: no commit"))?
        .to_string();
    let url = format!("https://huggingface.co/api/models/{repo}/tree/{revision}?recursive=true");
    let resp = http.get(&url).send().await.map_err(|e| format!("{url}: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("{url}: HTTP {}", resp.status()));
    }
    Ok(parse_tree(&resp.json().await.map_err(|e| format!("{url}: {e}"))?, &revision))
}

struct Download {
    stop: Arc<AtomicBool>,
}

#[derive(Default)]
pub struct Downloads {
    running: Mutex<HashMap<String, Download>>,
}

/// A safe file name inside a repo: no parent folders or absolute paths.
fn safe_name(file: &str) -> Option<&str> {
    let name = Path::new(file).file_name()?.to_str()?;
    (name.ends_with(".basalt") && !name.starts_with('.')).then_some(name)
}

impl Downloads {
    /// Start (or resume) a download; its progress goes to the hub as `download` events.
    pub fn start(
        self: &Arc<Self>,
        http: reqwest::Client,
        hub: Arc<Hub>,
        repo: String,
        remote: RemoteFile,
        into: PathBuf,
        free_mib: Option<u64>,
    ) -> Result<String, String> {
        let name = safe_name(&remote.file).ok_or(format!("{} is not a .basalt file name", remote.file))?.to_string();
        let dest = into.join(&name);
        if dest.exists() {
            return Err(format!("{} is already downloaded", dest.display()));
        }
        let have = fetch::have(&dest);
        let need_mib = remote.size.saturating_sub(have) >> 20;
        if let Some(free) = free_mib {
            if need_mib + 1024 > free {
                return Err(format!("{name} needs {need_mib} MiB and {} has {free} MiB free", into.display()));
            }
        }
        let id = name.clone();
        let stop = Arc::new(AtomicBool::new(false));
        {
            let mut running = self.running.lock().unwrap();
            if running.contains_key(&id) {
                return Err(format!("{name} is already downloading"));
            }
            running.insert(id.clone(), Download { stop: stop.clone() });
        }
        let me = self.clone();
        let url = format!("https://huggingface.co/{repo}/resolve/{}/{}", remote.revision, remote.file);
        let id2 = id.clone();
        tokio::spawn(async move {
            let ev = |done: u64, rate: f64, state: &str, error: Option<String>| {
                json!({"type": "download", "id": id2, "file": name, "repo": repo, "done": done, "total": remote.size,
                       "rate": rate, "state": state, "error": error})
            };
            let (mut last, mut last_done) = (std::time::Instant::now(), 0u64);
            let started = std::time::Instant::now();
            let result = fetch::download(&http, &url, &dest, &remote.sha256, &stop, |d, _| {
                if last.elapsed().as_millis() >= 500 {
                    let rate = (d - last_done.min(d)) as f64 / last.elapsed().as_secs_f64();
                    last = std::time::Instant::now();
                    last_done = d;
                    hub.send(ev(d, rate, if d >= remote.size { "verifying" } else { "running" }, None));
                }
            })
            .await;
            me.running.lock().unwrap().remove(&id2);
            let _ = started;
            match result {
                Ok(fetch::Outcome::Done) => hub.send(ev(remote.size, 0.0, "done", None)),
                Ok(fetch::Outcome::Paused) => hub.send(ev(last_done, 0.0, "paused", None)),
                Err(e) if e == fetch::DAMAGED => {
                    let what = name.trim_end_matches(".basalt");
                    let mut event = ev(
                        last_done,
                        0.0,
                        "failed",
                        Some(format!("The download of {what} was damaged, so I removed it. Try again.")),
                    );
                    event["damaged"] = json!(true);
                    hub.send(event);
                }
                Err(e) => hub.send(ev(last_done, 0.0, "failed", Some(e))),
            }
        });
        Ok(id)
    }

    pub fn pause(&self, id: &str) -> bool {
        match self.running.lock().unwrap().get(id) {
            Some(d) => {
                d.stop.store(true, Ordering::Relaxed);
                true
            }
            None => false,
        }
    }

    pub fn running(&self) -> Vec<String> {
        self.running.lock().unwrap().keys().cloned().collect()
    }
}

/// Paused downloads: `.part` files in the writable folder.
pub fn partials(dir: &Path) -> Vec<(String, u64)> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            let file = n.strip_suffix(".part")?.to_string();
            file.ends_with(".basalt").then(|| (file.clone(), fetch::have(&dir.join(&file))))
        })
        .collect()
}

/// Delete a pack, only inside the writable folder.
pub fn delete(dirs: &[ModelDir], file: &str) -> Result<(), String> {
    let dir = writable_dir(dirs).ok_or("no writable models folder")?;
    let name = safe_name(file).ok_or(format!("{file} is not a .basalt file name"))?;
    let path = dir.path.join(name);
    if !path.exists() {
        return Err(format!("{name} is not in the writable models folder {}", dir.path.display()));
    }
    std::fs::remove_file(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    fetch::discard(&path);
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_pack_of_a_model_is_picked_by_its_id() {
        let f = |n: &str| RemoteFile { file: n.into(), size: 1, sha256: String::new(), revision: String::new() };
        let gemma = [
            f("Gemma-4-12B-it-F8.basalt"),
            f("Gemma-4-26B-A4B-it-NVFP4-F8.basalt"),
            f("Gemma-4-31B-it-NVFP4-F8.basalt"),
        ];
        assert_eq!(pick_file(&gemma, "Gemma-4-12B").unwrap().file, "Gemma-4-12B-it-F8.basalt");
        assert_eq!(pick_file(&gemma, "Gemma-4-26B-A4B").unwrap().file, "Gemma-4-26B-A4B-it-NVFP4-F8.basalt");
        let qwen = [f("Qwen4-35B-A3B-MXFP8.basalt"), f("Qwen4-35B-A3B-NVFP4.basalt")];
        assert_eq!(pick_file(&qwen, "Qwen4-35B-A3B").unwrap().file, "Qwen4-35B-A3B-NVFP4.basalt");
        assert_eq!(pick_file(&[f("odd.basalt")], "Qwen4-35B-A3B").unwrap().file, "odd.basalt");
        assert!(pick_file(&[], "x").is_none());
    }

    use super::*;

    fn catalog() -> Value {
        json!({"models": [{"id": "Qwen4-35B-A3B"}, {"id": "Qwen3.6-35B-A3B"}, {"id": "Gemma-4-31B"}]})
    }

    #[test]
    fn an_existing_config_names_the_folder_that_already_has_the_model() {
        let home = tempfile::tempdir().unwrap();
        let models = home.path().join("my-models");
        std::fs::create_dir_all(&models).unwrap();
        let id = crate::recommend::model_ids()[0];
        let gib = crate::recommend::pack_gib(id).unwrap();
        let pack = models.join(format!("{id}-NVFP4.basalt"));
        std::fs::File::create(&pack).unwrap().set_len((gib * 1073741824.0) as u64).unwrap();
        // a fake existing config, with a comment as the engine allows, one absolute and one relative model
        let cfg = home.path().join("basalt_config.json");
        let text = format!(
            "{{\n // my models\n \"models\": [{{\"alias\": \"a\", \"model\": {:?}}}, {{\"alias\": \"b\", \"model\": \"my-models/other.basalt\"}}]}}\n",
            pack.display().to_string()
        );
        std::fs::write(&cfg, &text).unwrap();
        let dirs = config_dirs(&[home.path().join("missing.json"), cfg.clone()]);
        assert_eq!(dirs, vec![models.clone()]);
        // the config is only read
        assert_eq!(std::fs::read_to_string(&cfg).unwrap(), text);
        // the pack in that folder is the model, so nothing is downloaded for it
        let found = local_found(&[], &json!({"models": [{"id": id}]}), &dirs);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].model.as_deref(), Some(id));
        assert!(found[0].path.starts_with(&models));
    }

    #[test]
    fn finds_a_pack_in_a_usual_place_by_name_and_size() {
        let dir = std::env::temp_dir().join(format!("basalt-usual-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let id = crate::recommend::model_ids()[0];
        let gib = crate::recommend::pack_gib(id).unwrap();
        let f = std::fs::File::create(dir.join(format!("{id}-NVFP4.basalt"))).unwrap();
        f.set_len((gib * 1073741824.0) as u64).unwrap();
        let short = std::fs::File::create(dir.join(format!("{id}-short.basalt"))).unwrap();
        short.set_len(1000).unwrap();
        let found = local_found(&[], &json!({"models": [{"id": id}]}), std::slice::from_ref(&dir));
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(found.len(), 1);
        assert!(found[0].file.ends_with("NVFP4.basalt") && !found[0].writable);
    }

    #[test]
    fn lists_packs_and_matches_the_catalog() {
        let ro = tempfile::tempdir().unwrap();
        let rw = tempfile::tempdir().unwrap();
        std::fs::write(ro.path().join("Qwen4-35B-A3B-NVFP4.basalt"), b"x").unwrap();
        std::fs::write(ro.path().join("notes.txt"), b"x").unwrap();
        std::fs::write(rw.path().join("Gemma-4-31B-it-NVFP4-F8.basalt"), b"xy").unwrap();
        let dirs = vec![
            ModelDir { path: ro.path().into(), writable: false },
            ModelDir { path: rw.path().into(), writable: true },
        ];
        let packs = local(&dirs, &catalog());
        assert_eq!(packs.len(), 2);
        assert_eq!(packs[0].model.as_deref(), Some("Gemma-4-31B"));
        assert_eq!(packs[1].model.as_deref(), Some("Qwen4-35B-A3B"));
        assert!(!packs[1].writable);
    }

    #[test]
    fn deletes_only_in_the_writable_folder() {
        let ro = tempfile::tempdir().unwrap();
        let rw = tempfile::tempdir().unwrap();
        std::fs::write(ro.path().join("A.basalt"), b"x").unwrap();
        std::fs::write(rw.path().join("B.basalt"), b"x").unwrap();
        let dirs = vec![
            ModelDir { path: ro.path().into(), writable: false },
            ModelDir { path: rw.path().into(), writable: true },
        ];
        assert!(delete(&dirs, "A.basalt").is_err());
        assert!(ro.path().join("A.basalt").exists());
        assert!(delete(&dirs, "../B.basalt").is_ok(), "only the file name counts");
        assert!(!rw.path().join("B.basalt").exists());
        assert!(delete(&dirs, "x.txt").is_err());
    }

    #[test]
    fn parses_hugging_face_trees() {
        let tree = json!([
            {"type": "file", "path": "README.md", "size": 10},
            {"type": "file", "path": "Qwen4-35B-A3B-NVFP4.basalt", "size": 1, "lfs": {"oid": "abc", "size": 22000000000u64}}
        ]);
        assert_eq!(
            parse_tree(&tree, &"c".repeat(40)),
            vec![RemoteFile {
                file: "Qwen4-35B-A3B-NVFP4.basalt".into(),
                size: 22000000000,
                sha256: "abc".into(),
                revision: "c".repeat(40)
            }]
        );
        assert_eq!(
            repo_of("https://huggingface.co/jesdga/Qwen4-35B-A3B-Basalt").as_deref(),
            Some("jesdga/Qwen4-35B-A3B-Basalt")
        );
        assert_eq!(repo_of("https://example.com/x"), None);
    }
}

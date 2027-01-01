//! Model packs: the `.basalt` files in the model folders, the engine's model catalog, pack files on Hugging Face with
//! their sizes and hashes, and resumable downloads into the writable folder.
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde::Serialize;
use serde_json::{json, Value};

use crate::events::Hub;
use crate::settings::ModelDir;
use basalt_common::{fetch, packs};

#[derive(Debug, Serialize, Clone)]
pub struct LocalPack {
    pub file: String,
    pub path: PathBuf,
    pub dir: PathBuf,
    pub size: u64,
    pub writable: bool,
    /// The catalog id this pack belongs to, when its name says so.
    pub model: Option<String>,
    /// The model name from the pack's header, read for the packs the config names from elsewhere.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// Catalog id for a pack file name: the model whose `packs` lists it (`packs::model_of`).
pub fn match_model(file: &str, catalog: &Value) -> Option<String> {
    packs::model_of(file, catalog).and_then(|m| m["id"].as_str()).map(str::to_string)
}

/// Clients compare paths as strings. Use the server's separators even when the client is remote.
pub(crate) fn inventory_path(path: PathBuf) -> PathBuf {
    path.components().collect()
}

/// How many folders of a models folder are read at most, so picking a whole disk does not hold up the list.
const FOLDERS: usize = 500;

/// The folder and the ones below it, nearest first, without hidden ones and without following links to folders.
fn folders(root: &Path) -> Vec<PathBuf> {
    let mut all = vec![root.to_path_buf()];
    let mut next = 0;
    while next < all.len() {
        let mut below: Vec<PathBuf> = std::fs::read_dir(&all[next])
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()) && !e.file_name().to_string_lossy().starts_with('.'))
            .map(|e| e.path())
            .collect();
        below.sort();
        all.extend(below.into_iter().take(FOLDERS - all.len()));
        if all.len() == FOLDERS {
            break;
        }
        next += 1;
    }
    all
}

/// The packs in the models folders and in the folders below them. Downloads go to the models folder itself and only
/// its own packs can be deleted, so one from a folder below is not writable. The same file reached by two names (links to
/// one download) is listed once.
pub fn local(dirs: &[ModelDir], catalog: &Value) -> Vec<LocalPack> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for d in dirs {
        for folder in folders(&d.path) {
            for e in std::fs::read_dir(&folder).into_iter().flatten().filter_map(|e| e.ok()) {
                let file = e.file_name().to_string_lossy().into_owned();
                if !file.ends_with(".basalt") {
                    continue;
                }
                let Ok(meta) = e.path().metadata() else { continue };
                if !meta.is_file() || meta.len() == 0 {
                    continue;
                }
                let new = seen.insert(e.path().canonicalize().unwrap_or(e.path()));
                if folder != d.path && !new {
                    continue;
                }
                out.push(LocalPack {
                    model: match_model(&file, catalog),
                    name: None,
                    path: inventory_path(e.path()),
                    dir: folder.clone(),
                    size: meta.len(),
                    writable: d.writable && folder == d.path,
                    file,
                });
            }
        }
    }
    out.sort_by(|a, b| a.file.cmp(&b.file));
    out
}

/// A pack that holds every section its header lists: the end of the last one is within the file.
fn complete(path: &Path, size: u64) -> bool {
    use std::io::Read;
    let Ok(file) = std::fs::File::open(path) else { return false };
    let mut head = Vec::new();
    if file.take(crate::fit::HEADER).read_to_end(&mut head).is_err() {
        return false;
    }
    crate::fit::sections(&head).is_ok_and(|s| s.iter().all(|x| x.offset.saturating_add(x.bytes) <= size))
}

/// The packs in the Manager's folders: its own models folder, or the folder the person picked, with the folders below. A
/// pack Basalt cannot write to counts when it holds every section its header lists, so a half-copied file does not.
/// Nothing outside these folders is looked at.
pub fn local_found(dirs: &[ModelDir], catalog: &Value) -> Vec<LocalPack> {
    let mut out: Vec<LocalPack> =
        local(dirs, catalog).into_iter().filter(|p| p.writable || complete(&p.path, p.size)).collect();
    out.sort_by(|a, b| a.file.cmp(&b.file));
    out
}

/// Adds the packs the config names to `local`: one outside the models folders (added from the file picker) joins
/// the list, and each gets the model name from its header (or its file name when the header has none). Only the
/// files the config names are looked at.
pub fn add_configured(
    config: &str,
    config_dir: &Path,
    catalog: &Value,
    local: &mut Vec<LocalPack>,
) -> HashMap<String, PathBuf> {
    let mut paths = HashMap::new();
    let v: Value = serde_json::from_str(&crate::config::strip_comments(config)).unwrap_or(Value::Null);
    for m in v["models"].as_array().into_iter().flatten() {
        let Some(raw) = m["model"].as_str().filter(|p| p.ends_with(".basalt")) else { continue };
        let path = inventory_path(config_dir.join(raw));
        let Ok(meta) = std::fs::metadata(&path) else { continue };
        if !meta.is_file() || meta.len() == 0 {
            continue;
        }
        let file = path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
        let name =
            || basalt_common::browse::pack_name(&path).unwrap_or_else(|| file.trim_end_matches(".basalt").to_string());
        // Use the inventory spelling, including the server's path separators.
        let existing = local.iter_mut().find(|p| p.path == path);
        paths.insert(raw.to_string(), existing.as_ref().map_or(&path, |p| &p.path).clone());
        match existing {
            Some(p) if p.name.is_none() => p.name = Some(name()),
            Some(_) => {}
            None => local.push(LocalPack {
                model: match_model(&file, catalog),
                name: Some(name()),
                dir: path.parent().map(Path::to_path_buf).unwrap_or_default(),
                size: meta.len(),
                writable: false,
                file: file.clone(),
                path: path.clone(),
            }),
        }
    }
    paths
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

/// The `.basalt` files of a Hugging Face repository's revision (`?blobs=true`), with their LFS sha256.
pub fn parse_revision(info: &Value, revision: &str) -> Vec<RemoteFile> {
    info["siblings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let path = e["rfilename"].as_str()?;
            if !path.ends_with(".basalt") {
                return None;
            }
            let lfs = &e["lfs"];
            Some(RemoteFile {
                file: path.to_string(),
                size: lfs["size"].as_u64().or_else(|| e["size"].as_u64())?,
                sha256: lfs["sha256"].as_str()?.to_string(),
                revision: revision.to_string(),
            })
        })
        .collect()
}

/// A catalog model's versions among a repository's files (`packs::versions`).
pub fn versions(model: &Value, files: &[RemoteFile]) -> Vec<RemoteFile> {
    packs::versions(model, files, |f| &f.file).into_iter().cloned().collect()
}

/// A download is keyed by its local file name, so two matching remote paths would be ambiguous.
pub fn unique_versions(model: &Value, files: &[RemoteFile]) -> Result<Vec<RemoteFile>, String> {
    let versions = versions(model, files);
    for version in &versions {
        let Some(name) = packs::local_name(&version.file) else { continue };
        if files.iter().filter(|f| packs::local_name(&f.file) == Some(name)).nth(1).is_some() {
            return Err(format!("Cannot download {name}. Its repository lists multiple packs with that name."));
        }
    }
    Ok(versions)
}

pub async fn remote_files(http: &reqwest::Client, repo: &str) -> Result<Vec<RemoteFile>, String> {
    // One answer names main's commit and that commit's files: the hashes of the listing and the bytes of the download
    // must be of the same commit, even if the repo is pushed to while the file comes in.
    let url = format!("https://huggingface.co/api/models/{repo}/revision/main?blobs=true");
    let resp = fetch::get(http, &url, None).await?;
    if !resp.status().is_success() {
        return Err(format!("{url}: HTTP {}", resp.status()));
    }
    let info: Value = resp.json().await.map_err(|e| format!("{url}: {e}"))?;
    let revision = info["sha"]
        .as_str()
        .filter(|s| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or(format!("{url}: no commit"))?;
    Ok(parse_revision(&info, revision))
}

struct Download {
    stop: Arc<AtomicBool>,
}

#[derive(Default)]
pub struct Downloads {
    running: Mutex<HashMap<String, Download>>,
    /// `downloads.json`: the packs downloaded to the end, so removing Basalt deletes only those from a picked folder.
    ledger: PathBuf,
}

impl Downloads {
    pub fn new(ledger: PathBuf) -> Self {
        Downloads { ledger, ..Default::default() }
    }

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
        let name =
            packs::local_name(&remote.file).ok_or(format!("{} is not a .basalt file name", remote.file))?.to_string();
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
                Ok(fetch::Outcome::Done) => {
                    if let Err(e) = record(&me.ledger, &dest) {
                        hub.log("manager", &format!("could not note the download of {}: {e}", dest.display()));
                    }
                    hub.send(ev(remote.size, 0.0, "done", None))
                }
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

/// The packs the ledger says the Manager downloaded.
pub fn recorded(ledger: &Path) -> Vec<PathBuf> {
    std::fs::read(ledger).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// Note a finished download in the ledger.
pub fn record(ledger: &Path, pack: &Path) -> Result<(), String> {
    let mut list = recorded(ledger);
    if !list.iter().any(|p| p == pack) {
        list.push(pack.to_path_buf());
    }
    basalt_common::util::write_atomic(ledger, serde_json::to_string_pretty(&list).unwrap_or_default().as_bytes())
}

/// Drop a deleted pack from the ledger.
pub fn forget(ledger: &Path, pack: &Path) -> Result<(), String> {
    let mut list = recorded(ledger);
    let before = list.len();
    list.retain(|p| p != pack);
    if list.len() == before {
        return Ok(());
    }
    basalt_common::util::write_atomic(ledger, serde_json::to_string_pretty(&list).unwrap_or_default().as_bytes())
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

/// Throw away a paused download of `file` (its partial files), only inside the writable folder.
pub fn discard_partial(dirs: &[ModelDir], file: &str) -> Result<(), String> {
    let dir = writable_dir(dirs).ok_or("no writable models folder")?;
    let name = packs::local_name(file).ok_or(format!("{file} is not a .basalt file name"))?;
    basalt_common::fetch::discard(&dir.path.join(name));
    Ok(())
}

/// Delete a pack, only inside the writable folder.
pub fn delete(dirs: &[ModelDir], file: &str, ledger: &Path) -> Result<(), String> {
    let dir = writable_dir(dirs).ok_or("no writable models folder")?;
    let name = packs::local_name(file).ok_or(format!("{file} is not a .basalt file name"))?;
    let path = dir.path.join(name);
    if !path.exists() {
        return Err(format!("{name} is not in the writable models folder {}", dir.path.display()));
    }
    std::fs::remove_file(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    fetch::discard(&path);
    forget(ledger, &path)
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_older_catalog_gives_a_model_the_pack_picked_by_its_id() {
        let f = |n: &str| RemoteFile { file: n.into(), size: 1, sha256: String::new(), revision: String::new() };
        let one = |id: &str, files: &[RemoteFile]| -> Vec<String> {
            versions(&json!({"id": id}), files).into_iter().map(|f| f.file).collect()
        };
        let gemma = [
            f("Gemma-4-12B-it-F8.basalt"),
            f("Gemma-4-26B-A4B-it-NVFP4-F8.basalt"),
            f("Gemma-4-31B-it-NVFP4-F8.basalt"),
        ];
        assert_eq!(one("Gemma-4-12B", &gemma), ["Gemma-4-12B-it-F8.basalt"]);
        assert_eq!(one("Gemma-4-26B-A4B", &gemma), ["Gemma-4-26B-A4B-it-NVFP4-F8.basalt"]);
        let qwen = [f("Qwen4-35B-A3B-MXFP8.basalt"), f("Qwen4-35B-A3B-NVFP4.basalt")];
        assert_eq!(one("Qwen4-35B-A3B", &qwen), ["Qwen4-35B-A3B-NVFP4.basalt"]);
        assert_eq!(one("Qwen4-35B-A3B", &[f("odd.basalt")]), ["odd.basalt"]);
        assert!(one("x", &[]).is_empty());
        // with `packs`, every listed file is a version, in the catalog's order
        let listed =
            json!({"id": "Qwen4-35B-A3B", "packs": ["Qwen4-35B-A3B-NVFP4.basalt", "Qwen4-35B-A3B-MXFP8.basalt"]});
        let all: Vec<String> = versions(&listed, &qwen).into_iter().map(|f| f.file).collect();
        assert_eq!(all, ["Qwen4-35B-A3B-NVFP4.basalt", "Qwen4-35B-A3B-MXFP8.basalt"]);
    }

    #[test]
    fn flash_next_packs_attach_to_their_model() {
        // `Qwen3.8-FN-*` never starts with the id `Qwen3.8-Flash-Next`: the catalog's list matches it
        let t = tempfile::tempdir().unwrap();
        for f in ["Qwen3.8-FN-UD-IQ2_XS.basalt", "Qwen3.8-FN-NVFP4-DQ6_K.basalt", "Qwen3.8-27B-QUASAR-NVFP4.basalt"] {
            std::fs::write(t.path().join(f), b"x").unwrap();
        }
        let dirs = [ModelDir { path: t.path().to_path_buf(), writable: true }];
        let cat = json!({"models": [
            {"id": "Qwen3.8-Flash-Next", "packs": ["Qwen3.8-FN-UD-IQ2_XS.basalt", "Qwen3.8-FN-NVFP4-DQ6_K.basalt"]},
            {"id": "Qwen3.8-27B", "packs": ["Qwen3.8-27B-QUASAR-NVFP4.basalt"]}
        ]});
        let found: Vec<(String, Option<String>)> = local(&dirs, &cat).into_iter().map(|p| (p.file, p.model)).collect();
        assert_eq!(
            found,
            [
                ("Qwen3.8-27B-QUASAR-NVFP4.basalt".into(), Some("Qwen3.8-27B".into())),
                ("Qwen3.8-FN-NVFP4-DQ6_K.basalt".into(), Some("Qwen3.8-Flash-Next".into())),
                ("Qwen3.8-FN-UD-IQ2_XS.basalt".into(), Some("Qwen3.8-Flash-Next".into())),
            ]
        );
    }

    use super::*;

    fn catalog() -> Value {
        json!({"models": [{"id": "Qwen4-35B-A3B"}, {"id": "Qwen3.6-35B-A3B"}, {"id": "Gemma-4-31B"}]})
    }

    fn pack(dir: &Path, id: &str, bytes: u64) {
        // The fixture only tests logical size. Do not allocate dozens of GiB on Windows.
        crate::fit::write_sparse(&dir.join(format!("{id}-NVFP4.basalt")), bytes, &[]).unwrap();
    }

    fn whole_pack(dir: &Path, id: &str) {
        let whole = crate::fit::tests::pack(&[("dense", 70000, 5000)], 80000);
        std::fs::write(dir.join(format!("{id}-NVFP4.basalt")), whole).unwrap();
    }

    #[test]
    fn with_no_folder_picked_nothing_outside_the_models_folder_is_looked_at() {
        let id = "Qwen4-35B-A3B";
        let elsewhere = tempfile::tempdir().unwrap();
        whole_pack(elsewhere.path(), id);
        let own = tempfile::tempdir().unwrap();
        let dirs = vec![ModelDir { path: own.path().to_path_buf(), writable: true }];
        // a whole pack sits in another folder, but the Manager only knows its own
        assert!(local_found(&dirs, &json!({"models": [{"id": id}]})).is_empty());
    }

    #[test]
    fn a_picked_folder_that_holds_the_whole_model_is_used_in_place_and_a_short_one_is_not() {
        let id = "Qwen4-35B-A3B";
        let own = tempfile::tempdir().unwrap();
        let picked = tempfile::tempdir().unwrap();
        let dirs = vec![
            ModelDir { path: own.path().to_path_buf(), writable: true },
            ModelDir { path: picked.path().to_path_buf(), writable: false },
        ];
        let cat = json!({"models": [{"id": id}]});
        let file = picked.path().join(format!("{id}-NVFP4.basalt"));
        let whole = crate::fit::tests::pack(&[("dense", 70000, 5000)], 80000);
        std::fs::write(&file, &whole[..74000]).unwrap();
        assert!(local_found(&dirs, &cat).is_empty(), "a half-copied pack is not the model");
        std::fs::write(&file, &whole).unwrap();
        let found = local_found(&dirs, &cat);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].model.as_deref(), Some(id));
        assert!(found[0].path.starts_with(picked.path()) && !found[0].writable);
    }

    #[test]
    fn packs_in_folders_below_the_models_folder_are_found_once_and_are_never_deleted() {
        let id = "Qwen4-35B-A3B";
        let cat = catalog();
        let t = tempfile::tempdir().unwrap();
        let root = t.path();
        let dirs = vec![ModelDir { path: root.to_path_buf(), writable: true }];
        whole_pack(root, "Gemma-4-31B");
        // A folder per model, community packs at different depths and a hidden folder.
        for (folder, name) in [("Qwen", id), ("mine/packs", "Other-7B"), ("a/b/c/d", "Deep-7B"), (".trash", "Gone-7B")]
        {
            std::fs::create_dir_all(root.join(folder)).unwrap();
            whole_pack(&root.join(folder), name);
        }
        // half copied
        std::fs::create_dir(root.join("new")).unwrap();
        pack(&root.join("new"), "Qwen3.6-35B-A3B", 10);
        let found = local_found(&dirs, &cat);
        let names: Vec<_> = found.iter().map(|p| (p.file.as_str(), p.writable)).collect();
        assert_eq!(
            names,
            [
                ("Deep-7B-NVFP4.basalt", false),
                ("Gemma-4-31B-NVFP4.basalt", true),
                ("Other-7B-NVFP4.basalt", false),
                ("Qwen4-35B-A3B-NVFP4.basalt", false)
            ]
        );
        assert_eq!(found[0].dir, root.join("a/b/c/d"));
        assert_eq!(found[3].model.as_deref(), Some(id));
        assert_eq!(found[3].dir, root.join("Qwen"));
        let below = root.join("Qwen/Qwen4-35B-A3B-NVFP4.basalt");
        assert!(delete(&dirs, "Qwen4-35B-A3B-NVFP4.basalt", &root.join("downloads.json")).is_err());
        assert!(below.exists());
    }

    /// Hugging Face's cache: each revision's folder links to one blob.
    #[cfg(unix)]
    #[test]
    fn a_hugging_face_cache_lists_a_pack_once_and_links_to_folders_are_not_followed() {
        use std::os::unix::fs::symlink;
        let t = tempfile::tempdir().unwrap();
        let repo = t.path().join("models--jesdga--Qwen4-35B-A3B-Basalt");
        std::fs::create_dir_all(repo.join("blobs")).unwrap();
        whole_pack(&repo.join("blobs"), "x");
        std::fs::rename(repo.join("blobs/x-NVFP4.basalt"), repo.join("blobs/abc")).unwrap();
        for rev in ["r1", "r2"] {
            std::fs::create_dir_all(repo.join("snapshots").join(rev)).unwrap();
            symlink(repo.join("blobs/abc"), repo.join("snapshots").join(rev).join("Qwen4-35B-A3B-NVFP4.basalt"))
                .unwrap();
        }
        symlink(t.path(), t.path().join("again")).unwrap();
        let dirs = vec![ModelDir { path: t.path().to_path_buf(), writable: true }];
        let found = local_found(&dirs, &catalog());
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].model.as_deref(), Some("Qwen4-35B-A3B"));
        assert!(found[0].path.ends_with("snapshots/r1/Qwen4-35B-A3B-NVFP4.basalt"));
    }

    #[test]
    fn a_pack_added_from_elsewhere_counts_once_the_config_names_it() {
        let own = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        pack(own.path(), "Qwen4-35B-A3B", 10);
        pack(elsewhere.path(), "Gemma-4-31B", 20);
        let dirs = vec![ModelDir { path: own.path().to_path_buf(), writable: true }];
        let mut have = local(&dirs, &catalog());
        let added = elsewhere.path().join("Gemma-4-31B-NVFP4.basalt");
        let inside = own.path().join("Qwen4-35B-A3B-NVFP4.basalt");
        let cfg = format!(
            "{{\"models\": [{{\"alias\": \"q\", \"model\": {inside:?}}}, // ours\n {{\"alias\": \"g\", \"model\": {added:?}}}, {{\"alias\": \"x\", \"model\": \"/gone.basalt\"}}]}}"
        );
        add_configured(&cfg, Path::new("/"), &catalog(), &mut have);
        let relative = r#"{"models":[{"alias":"q","model":"Qwen4-35B-A3B-NVFP4.basalt"}]}"#;
        let paths = add_configured(relative, own.path(), &catalog(), &mut have);
        assert_eq!(paths["Qwen4-35B-A3B-NVFP4.basalt"], inside);
        assert_eq!(have.len(), 2, "the pack in the models folder is not listed twice, a missing one not at all");
        assert_eq!(have[0].name.as_deref(), Some("Qwen4-35B-A3B-NVFP4"), "a configured pack gets its name");
        let extra = &have[1..];
        assert_eq!((extra[0].path.as_path(), extra[0].model.as_deref()), (added.as_path(), Some("Gemma-4-31B")));
        assert_eq!(extra[0].size, 20);
        assert_eq!(extra[0].name.as_deref(), Some("Gemma-4-31B-NVFP4"), "an empty pack has no header name");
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
        let ledger = rw.path().join("downloads.json");
        record(&ledger, &rw.path().join("B.basalt")).unwrap();
        assert!(delete(&dirs, "A.basalt", &ledger).is_err());
        assert!(ro.path().join("A.basalt").exists());
        assert!(delete(&dirs, "../B.basalt", &ledger).is_ok(), "only the file name counts");
        assert!(!rw.path().join("B.basalt").exists());
        assert!(recorded(&ledger).is_empty(), "a deleted pack leaves the ledger");
        assert!(delete(&dirs, "x.txt", &ledger).is_err());
    }

    #[test]
    fn the_ledger_notes_each_download_once() {
        let t = tempfile::tempdir().unwrap();
        let ledger = t.path().join("downloads.json");
        assert!(recorded(&ledger).is_empty());
        let a = t.path().join("a.basalt");
        record(&ledger, &a).unwrap();
        record(&ledger, &a).unwrap();
        record(&ledger, &t.path().join("b.basalt")).unwrap();
        assert_eq!(recorded(&ledger), vec![a.clone(), t.path().join("b.basalt")]);
        forget(&ledger, &a).unwrap();
        assert_eq!(recorded(&ledger), vec![t.path().join("b.basalt")]);
    }

    #[test]
    fn parses_hugging_face_listings() {
        let info = json!({"siblings": [
            {"rfilename": "README.md", "size": 10},
            {"rfilename": "Qwen4-35B-A3B-NVFP4.basalt", "size": 1, "lfs": {"sha256": "abc", "size": 22000000000u64}}
        ]});
        assert_eq!(
            parse_revision(&info, &"c".repeat(40)),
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

#[test]
fn rejects_incomplete_user_pack() {
    let t = tempfile::tempdir().unwrap();
    std::fs::write(t.path().join("Qwen4-35B-A3B-NVFP4.basalt"), b"").unwrap();
    let dirs = [crate::settings::ModelDir { path: t.path().to_path_buf(), writable: true }];
    let cat = serde_json::json!({"models":[{"id":"Qwen4-35B-A3B"}]});
    let items = local_found(&dirs, &cat);
    assert!(!items.iter().any(|i| i.model.is_some() && i.size == 0), "empty model counted as installed");
}
#[test]
fn matching_nested_model_wins_over_unrelated_pack() {
    let info = serde_json::json!({"siblings": [
        {"rfilename":"v/a-other-NVFP4.basalt","lfs":{"size":7,"sha256":"aaa"}},
        {"rfilename":"v/Qwen4-35B-A3B-NVFP4.basalt","lfs":{"size":8,"sha256":"bbb"}}
    ]});
    let files = parse_revision(&info, "v1");
    let chosen = versions(&serde_json::json!({"id": "Qwen4-35B-A3B"}), &files);
    assert_eq!(chosen[0].file, "v/Qwen4-35B-A3B-NVFP4.basalt");
}

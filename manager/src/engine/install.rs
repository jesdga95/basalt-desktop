//! Engine builds side by side under `engines/<tag>/`, the active one named in `engines/active`. An install fetches the
//! release archive (hash-checked), unpacks it, and makes the server's Python environment with `uv sync`, as Basalt's
//! own install steps say.
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use serde::Serialize;
use serde_json::json;
use tokio::io::{AsyncBufReadExt, BufReader};

use super::source::{self, Asset};
use crate::events::Hub;
use crate::settings::Paths;
use basalt_common::fetch;
use basalt_common::util::write_atomic;

#[derive(Debug, Serialize)]
pub struct Installed {
    pub tag: String,
    pub path: PathBuf,
    pub python: bool,
    pub verified: bool,
}

pub(super) fn valid_tag(tag: &str) -> bool {
    !tag.is_empty() && tag.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

pub fn installed(paths: &Paths) -> Vec<Installed> {
    let mut out: Vec<Installed> = std::fs::read_dir(paths.engines())
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .filter_map(|e| {
            let tag = e.file_name().to_string_lossy().into_owned();
            let path = e.path();
            (valid_tag(&tag) && !tag.ends_with(".unpack") && source::engine_binary(&path).exists()).then(|| Installed {
                python: source::python(&path).exists(),
                verified: !super::manifest::legacy(&tag) && path.join(".manifest-verified").is_file(),
                tag,
                path,
            })
        })
        .collect();
    out.sort_by(|a, b| b.tag.cmp(&a.tag));
    out
}

pub fn active(paths: &Paths) -> Option<(String, PathBuf)> {
    let tag = std::fs::read_to_string(paths.active_engine()).ok()?.trim().to_string();
    let dir = paths.engines().join(&tag);
    (valid_tag(&tag) && source::engine_binary(&dir).exists()).then_some((tag, dir))
}

pub fn activate(paths: &Paths, tag: &str) -> Result<(), String> {
    let dir = paths.engines().join(tag);
    if !valid_tag(tag) || !source::engine_binary(&dir).exists() {
        return Err(format!("engine {tag} is not installed"));
    }
    write_atomic(&paths.active_engine(), tag.as_bytes())
}

fn unpack(archive: &Path, into: &Path) -> Result<(), String> {
    std::fs::create_dir_all(into).map_err(|e| format!("{}: {e}", into.display()))?;
    let f = std::fs::File::open(archive).map_err(|e| format!("{}: {e}", archive.display()))?;
    if archive.extension().map(|e| e == "zip").unwrap_or(false) {
        let mut z = zip::ZipArchive::new(f).map_err(|e| e.to_string())?;
        for i in 0..z.len() {
            let mut entry = z.by_index(i).map_err(|e| e.to_string())?;
            let Some(rel) = entry.enclosed_name() else { return Err(format!("unsafe path in {}", archive.display())) };
            let out = into.join(rel);
            if entry.is_dir() {
                std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            } else {
                if let Some(p) = out.parent() {
                    std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
                }
                let mut w = std::fs::File::create(&out).map_err(|e| e.to_string())?;
                std::io::copy(&mut entry, &mut w).map_err(|e| e.to_string())?;
            }
        }
    } else {
        let mut t = tar::Archive::new(flate2::read::GzDecoder::new(f));
        t.set_preserve_permissions(true);
        for entry in t.entries().map_err(|e| e.to_string())? {
            let mut entry = entry.map_err(|e| e.to_string())?;
            if !entry.unpack_in(into).map_err(|e| e.to_string())? {
                return Err(format!("unsafe path in {}", archive.display()));
            }
        }
    }
    Ok(())
}

/// The folder that holds `bin/`: the unpack folder itself, or its single top-level folder.
fn engine_root(unpacked: &Path) -> PathBuf {
    let entries: Vec<PathBuf> =
        std::fs::read_dir(unpacked).into_iter().flatten().filter_map(|e| e.ok()).map(|e| e.path()).collect();
    match entries.as_slice() {
        [one] if one.is_dir() && !source::engine_binary(unpacked).exists() => one.clone(),
        _ => unpacked.to_path_buf(),
    }
}

/// uv from PATH, the usual user folders, or the Manager's tools folder (where `fetch_uv` puts it).
pub fn find_uv(paths: &Paths) -> Option<PathBuf> {
    let exe = if cfg!(windows) { "uv.exe" } else { "uv" };
    let mut dirs: Vec<PathBuf> =
        std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        dirs.push(PathBuf::from(&home).join(".local").join("bin"));
        dirs.push(PathBuf::from(&home).join(".cargo").join("bin"));
    }
    dirs.push(paths.tools());
    dirs.into_iter().map(|d| d.join(exe)).find(|p| p.is_file())
}

/// Fetch uv's own release archive for this platform (sha256 from GitHub) into the tools folder.
async fn fetch_uv(paths: &Paths, http: &reqwest::Client, hub: &Hub) -> Result<PathBuf, String> {
    let name = match (crate::hw::os(), crate::hw::arch()) {
        ("windows", "x64") => "uv-x86_64-pc-windows-msvc.zip",
        ("windows", _) => "uv-aarch64-pc-windows-msvc.zip",
        (_, "arm64") => "uv-aarch64-unknown-linux-gnu.tar.gz",
        _ => "uv-x86_64-unknown-linux-gnu.tar.gz",
    };
    hub.log("manager", &format!("uv not found: fetching {name}"));
    let api: serde_json::Value = http
        .get("https://api.github.com/repos/astral-sh/uv/releases/latest")
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    let asset = api["assets"]
        .as_array()
        .and_then(|a| a.iter().find(|x| x["name"] == name))
        .ok_or(format!("uv's latest release has no {name}"))?;
    let sha =
        asset["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).ok_or("uv asset has no sha256 digest")?;
    let url = asset["browser_download_url"].as_str().ok_or("uv asset has no URL")?;
    let archive = paths.tools().join(name);
    fetch::download(http, url, &archive, sha, &AtomicBool::new(false), |_, _| {}).await?;
    let unpack_dir = paths.tools().join("uv.unpack");
    let _ = std::fs::remove_dir_all(&unpack_dir);
    let (a, u) = (archive.clone(), unpack_dir.clone());
    tokio::task::spawn_blocking(move || unpack(&a, &u)).await.map_err(|e| e.to_string())??;
    let exe = if cfg!(windows) { "uv.exe" } else { "uv" };
    let found = walk_find(&unpack_dir, exe).ok_or("uv archive has no uv binary")?;
    let dest = paths.tools().join(exe);
    std::fs::rename(&found, &dest).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_dir_all(&unpack_dir);
    let _ = std::fs::remove_file(&archive);
    Ok(dest)
}

fn walk_find(dir: &Path, name: &str) -> Option<PathBuf> {
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let p = e.path();
        if p.is_dir() {
            if let Some(f) = walk_find(&p, name) {
                return Some(f);
            }
        } else if p.file_name().map(|n| n == name).unwrap_or(false) {
            return Some(p);
        }
    }
    None
}

/// The commands that make the server's Python environment, from the files the archive ships: `uv sync` against
/// `pyproject.toml` and `uv.lock`, or a `.venv` from `requirements.txt` for archives that ship only that.
pub fn python_steps(dir: &Path) -> Result<Vec<Vec<&'static str>>, String> {
    if dir.join("pyproject.toml").exists() {
        Ok(vec![vec!["sync", "--no-progress"]])
    } else if dir.join("requirements.txt").exists() {
        Ok(vec![
            vec!["venv", "--no-progress", "--python", ">=3.12", ".venv"],
            vec!["pip", "install", "--no-progress", "--python", ".venv", "-r", "requirements.txt"],
        ])
    } else {
        Err(format!("{} has neither pyproject.toml nor requirements.txt", dir.display()))
    }
}

/// Make the engine's Python environment with uv, its output in the log.
pub async fn uv_sync(paths: &Paths, http: &reqwest::Client, hub: &Hub, dir: &Path) -> Result<(), String> {
    let uv = match find_uv(paths) {
        Some(p) => p,
        None => fetch_uv(paths, http, hub).await?,
    };
    for args in python_steps(dir)? {
        hub.log("manager", &format!("{} {} in {}", uv.display(), args.join(" "), dir.display()));
        let mut child = crate::engine::command(&uv)
            .args(&args)
            .current_dir(dir)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|e| format!("{}: {e}", uv.display()))?;
        let mut lines = BufReader::new(child.stderr.take().expect("piped")).lines();
        while let Ok(Some(l)) = lines.next_line().await {
            hub.log("manager", &l);
        }
        let status = child.wait().await.map_err(|e| e.to_string())?;
        if !status.success() {
            return Err(format!("uv {} failed in {} ({status}): see the log", args[0], dir.display()));
        }
    }
    Ok(())
}

/// Download, verify, unpack and set up one engine release. Progress goes to the hub as `job` events.
pub async fn install(
    paths: Paths,
    http: reqwest::Client,
    hub: Arc<Hub>,
    tag: String,
    asset: Asset,
    repo: &str,
) -> Result<PathBuf, String> {
    if !valid_tag(&tag) {
        return Err(format!("invalid tag {tag}"));
    }
    let job = |step: &str, done: u64, total: u64, state: &str, error: Option<&str>| {
        json!({"type": "job", "id": format!("engine-{tag}"), "kind": "engine", "tag": tag, "step": step,
               "done": done, "total": total, "state": state, "error": error})
    };
    let dest = paths.engines().join(&tag);
    // Check the signature, release identity and minimum driver before starting
    // either the engine archive or the concurrent CUDA installation.
    let archive = if source::engine_binary(&dest).exists() {
        None
    } else {
        hub.send(job("check", 0, 0, "running", None));
        let file = super::manifest::prepare(&http, &tag, &asset, &paths.engines(), repo).await?;
        if !file.verified {
            hub.log("manager", &format!("Engine {tag} is unverified. It predates signed releases."));
        }
        Some(file)
    };
    let engine = async {
        if let Some(file) = archive {
            let mut last = std::time::Instant::now();
            let path = paths.engines().join(&asset.name);
            file.download(&http, &asset.url, &path, |done, total| {
                if last.elapsed().as_millis() > 250 {
                    last = std::time::Instant::now();
                    hub.send(job("download", done, total, "running", None));
                }
            })
            .await?;
            hub.send(job("unpack", 0, 0, "running", None));
            unpack_engine(&paths, &tag, &asset, &dest, file.verified).await?;
        }
        hub.send(job("python", 0, 0, "running", None));
        uv_sync(&paths, &http, &hub, &dest).await
    };
    let (engine, libs) = tokio::join!(engine, super::cuda::ensure_job(&http, &paths, &hub));
    engine?;
    libs?;
    super::versions::touch(&paths, &tag)?;
    if active(&paths).is_none() {
        activate(&paths, &tag)?;
    }
    hub.send(job("done", 1, 1, "done", None));
    Ok(dest)
}

pub(super) async fn unpack_engine(
    paths: &Paths,
    tag: &str,
    asset: &Asset,
    dest: &Path,
    verified: bool,
) -> Result<(), String> {
    let archive = paths.engines().join(&asset.name);
    let unpack_dir = paths.engines().join(format!("{tag}.unpack"));
    let _ = std::fs::remove_dir_all(&unpack_dir);
    let (a, u) = (archive.clone(), unpack_dir.clone());
    tokio::task::spawn_blocking(move || unpack(&a, &u)).await.map_err(|e| e.to_string())??;
    let root = engine_root(&unpack_dir);
    if !source::engine_binary(&root).is_file() {
        return Err(format!("{} has no {}", asset.name, source::engine_binary(Path::new("")).display()));
    }
    if verified {
        write_atomic(&root.join(".manifest-verified"), tag.as_bytes())?;
    }
    let _ = std::fs::remove_dir_all(dest);
    std::fs::rename(root, dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    let _ = std::fs::remove_dir_all(&unpack_dir);
    let _ = std::fs::remove_file(&archive);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zip_with(path: &Path, entries: &[(&str, Option<&str>)]) {
        use std::io::Write;
        let mut z = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        for (name, link) in entries {
            let opts = zip::write::SimpleFileOptions::default();
            match link {
                Some(target) => z.add_symlink(*name, *target, opts).unwrap(),
                None => {
                    z.start_file(*name, opts).unwrap();
                    z.write_all(b"pwned").unwrap();
                }
            }
        }
        z.finish().unwrap();
    }

    #[test]
    fn zip_with_a_parent_path_is_refused_and_writes_nothing_outside() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("evil.zip");
        zip_with(&archive, &[("../escaped.txt", None)]);
        let into = dir.path().join("out");
        assert!(unpack(&archive, &into).is_err());
        assert!(!dir.path().join("escaped.txt").exists());
    }

    #[test]
    fn zip_with_an_absolute_path_stays_inside_the_target() {
        let dir = tempfile::tempdir().unwrap();
        let outside = dir.path().join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        let abs = outside.join("abs.txt");
        let archive = dir.path().join("evil.zip");
        zip_with(&archive, &[(abs.to_str().unwrap(), None)]);
        let _ = unpack(&archive, &dir.path().join("out"));
        assert!(!abs.exists());
    }

    #[cfg(unix)]
    #[test]
    fn zip_symlink_entries_never_become_links_that_a_later_entry_writes_through() {
        let dir = tempfile::tempdir().unwrap();
        let outside = dir.path().join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        let archive = dir.path().join("evil.zip");
        zip_with(&archive, &[("link", Some(outside.to_str().unwrap())), ("link/pwned.txt", None)]);
        let into = dir.path().join("out");
        let _ = unpack(&archive, &into);
        assert!(!outside.join("pwned.txt").exists());
        assert!(!std::fs::symlink_metadata(into.join("link")).map(|m| m.file_type().is_symlink()).unwrap_or(false));
    }

    #[cfg(unix)]
    #[test]
    fn tar_symlink_entry_cannot_redirect_a_later_entry_outside() {
        let dir = tempfile::tempdir().unwrap();
        let outside = dir.path().join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        let archive = dir.path().join("evil.tar.gz");
        {
            let f = std::fs::File::create(&archive).unwrap();
            let mut b = tar::Builder::new(flate2::write::GzEncoder::new(f, flate2::Compression::fast()));
            let mut h = tar::Header::new_gnu();
            h.set_entry_type(tar::EntryType::Symlink);
            h.set_size(0);
            h.set_cksum();
            b.append_link(&mut h, "link", &outside).unwrap();
            let mut h = tar::Header::new_gnu();
            h.set_size(5);
            h.set_mode(0o644);
            h.set_cksum();
            b.append_data(&mut h, "link/pwned.txt", &b"pwned"[..]).unwrap();
            b.into_inner().unwrap().finish().unwrap();
        }
        let _ = unpack(&archive, &dir.path().join("out"));
        assert!(!outside.join("pwned.txt").exists());
    }

    #[test]
    fn unpacks_a_release_shaped_archive_and_finds_its_root() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("basalt-v9.9.9-linux-x64.tar.gz");
        {
            let f = std::fs::File::create(&archive).unwrap();
            let mut b = tar::Builder::new(flate2::write::GzEncoder::new(f, flate2::Compression::fast()));
            let mut h = tar::Header::new_gnu();
            let data = b"#!/bin/sh\n";
            h.set_size(data.len() as u64);
            h.set_mode(0o755);
            h.set_cksum();
            let exe = if cfg!(windows) { "basalt.exe" } else { "basalt" };
            b.append_data(&mut h, format!("basalt-v9.9.9-linux-x64/bin/{exe}"), &data[..]).unwrap();
            b.into_inner().unwrap().finish().unwrap();
        }
        let into = dir.path().join("out");
        unpack(&archive, &into).unwrap();
        let root = engine_root(&into);
        assert!(root.ends_with("basalt-v9.9.9-linux-x64"));
        let paths = Paths::new(dir.path().to_path_buf());
        std::fs::create_dir_all(paths.engines()).unwrap();
        std::fs::rename(&root, paths.engines().join("v9.9.9")).unwrap();
        assert_eq!(installed(&paths).len(), 1);
        assert!(active(&paths).is_none());
        activate(&paths, "v9.9.9").unwrap();
        assert_eq!(active(&paths).unwrap().0, "v9.9.9");
        assert!(activate(&paths, "../etc").is_err());
        let engine = paths.engines().join("v9.9.9");
        assert!(python_steps(&engine).is_err());
        std::fs::write(engine.join("requirements.txt"), "numpy\n").unwrap();
        assert_eq!(python_steps(&engine).unwrap().len(), 2);
        std::fs::write(engine.join("pyproject.toml"), "").unwrap();
        assert_eq!(python_steps(&engine).unwrap(), vec![vec!["sync", "--no-progress"]]);
    }
}

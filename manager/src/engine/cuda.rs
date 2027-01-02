//! cuBLAS for the engine, from NVIDIA's CUDA redistributables: one pinned version per platform, checked against the
//! SHA-256 NVIDIA publishes for it, unpacked to `cuda/<version>/` in the data folder and put first on the engine's
//! library path. Every engine start uses this copy, so a cuBLAS of another version elsewhere on the machine (a
//! toolkit, or DLLs copied by hand) never gets loaded instead.
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use crate::settings::Paths;
use basalt_common::fetch;

/// The libcublas of the CUDA this machine's engine is built with: 13.1.0.3 ships with 13.0.2, except for Windows on
/// Arm, whose engine is built with 13.5.0 (NVIDIA's `redistrib_<release>.json` lists both).
pub const VERSION: &str = if cfg!(all(windows, target_arch = "aarch64")) { WINDOWS_ARM64_VERSION } else { "13.1.0.3" };
const WINDOWS_ARM64_VERSION: &str = "13.10.0.20";
pub const BASE: &str = "https://developer.download.nvidia.com/compute/cuda/redist/";

pub struct Archive {
    pub path: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

const LINUX_X64: Archive = Archive {
    path: "libcublas/linux-x86_64/libcublas-linux-x86_64-13.1.0.3-archive.tar.xz",
    size: 838_952_932,
    sha256: "88bc951efd906032a371153ca61975e0d9c4761e4012169169a6b3a47931606e",
};
const LINUX_ARM64: Archive = Archive {
    path: "libcublas/linux-sbsa/libcublas-linux-sbsa-13.1.0.3-archive.tar.xz",
    size: 1_084_803_912,
    sha256: "18832d4798b0a4fc75fa90d58c1780203713ca2e35751a2492262e58f2620c50",
};
const WINDOWS_X64: Archive = Archive {
    path: "libcublas/windows-x86_64/libcublas-windows-x86_64-13.1.0.3-archive.zip",
    size: 403_672_823,
    sha256: "4ac4847bbe4f7709b244956fcfc32197a2954ee70b155cb67eebd9ee26f7e339",
};
const WINDOWS_ARM64: Archive = Archive {
    path: "libcublas/windows-arm64/libcublas-windows-arm64-13.10.0.20-archive.zip",
    size: 279_913_616,
    sha256: "346c7a5a18b2b1955b48d8a9daf7b7090eba3175e3b721538b2b41ac61954685",
};

/// The archive for this machine, or None where NVIDIA ships no cuBLAS 13 the engine can load.
pub fn archive() -> Option<&'static Archive> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Some(&LINUX_X64),
        ("linux", "aarch64") => Some(&LINUX_ARM64),
        ("windows", "x86_64") => Some(&WINDOWS_X64),
        ("windows", "aarch64") => Some(&WINDOWS_ARM64),
        _ => None,
    }
}

pub fn dir(paths: &Paths) -> PathBuf {
    paths.cuda().join(VERSION)
}

/// The library folder, once fetched and unpacked.
pub fn ready(paths: &Paths) -> Option<PathBuf> {
    let d = dir(paths);
    d.join(".complete").exists().then_some(d)
}

/// The environment variable the loader searches and its value with `libs` first.
pub fn env(libs: &Path) -> (&'static str, std::ffi::OsString) {
    let var = if cfg!(windows) { "PATH" } else { "LD_LIBRARY_PATH" };
    let mut all = vec![libs.to_path_buf()];
    if let Some(v) = std::env::var_os(var) {
        all.extend(std::env::split_paths(&v));
    }
    (var, std::env::join_paths(all).unwrap_or_default())
}

/// Fetch and unpack cuBLAS unless it is there. `progress` gets (bytes done, total) while it downloads.
pub async fn ensure(
    http: &reqwest::Client,
    paths: &Paths,
    progress: impl FnMut(u64, Option<u64>),
) -> Result<PathBuf, String> {
    let a = archive()
        .ok_or_else(|| format!("NVIDIA ships no cuBLAS 13 for {}-{}", std::env::consts::OS, std::env::consts::ARCH))?;
    fetch_from(http, &format!("{BASE}{}", a.path), a, paths, progress).await
}

/// `ensure`, reporting to the hub as the `cuda` job.
pub async fn ensure_job(http: &reqwest::Client, paths: &Paths, hub: &crate::events::Hub) -> Result<PathBuf, String> {
    if let Some(d) = ready(paths) {
        return Ok(d);
    }
    let job = |step: &str, done: u64, total: u64, state: &str, error: Option<&str>| {
        serde_json::json!({"type": "job", "id": "cuda", "kind": "cuda", "tag": VERSION, "step": step,
                           "done": done, "total": total, "state": state, "error": error})
    };
    let total = archive().map(|a| a.size).unwrap_or(0);
    let mut last = std::time::Instant::now();
    let r = ensure(http, paths, |d, _| {
        if last.elapsed().as_millis() > 250 {
            last = std::time::Instant::now();
            hub.send(job(if d >= total { "unpack" } else { "download" }, d, total, "running", None));
        }
    })
    .await;
    match &r {
        Ok(_) => hub.send(job("done", total, total, "done", None)),
        Err(e) => hub.send(job("failed", 0, total, "failed", Some(e))),
    }
    r
}

async fn fetch_from(
    http: &reqwest::Client,
    url: &str,
    a: &Archive,
    paths: &Paths,
    progress: impl FnMut(u64, Option<u64>),
) -> Result<PathBuf, String> {
    if let Some(d) = ready(paths) {
        return Ok(d);
    }
    let name = a.path.rsplit('/').next().unwrap_or(a.path);
    let file = paths.cuda().join(name);
    fetch::download(http, url, &file, a.sha256, &AtomicBool::new(false), progress).await?;
    let dest = dir(paths);
    let tmp = paths.cuda().join(format!("{VERSION}.unpack"));
    let _ = std::fs::remove_dir_all(&tmp);
    let (f, t) = (file.clone(), tmp.clone());
    tokio::task::spawn_blocking(move || unpack(&f, &t)).await.map_err(|e| e.to_string())??;
    std::fs::write(tmp.join(".complete"), VERSION).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_dir_all(&dest);
    std::fs::rename(&tmp, &dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    let _ = std::fs::remove_file(&file);
    Ok(dest)
}

/// Where a Windows archive keeps its DLLs, beside plain `bin/`.
const DLLS: &str = if cfg!(target_arch = "aarch64") { "bin/arm64" } else { "bin/x64" };

/// Whether an archive entry is a library the engine loads: the shared objects under `lib/` on Linux (the static
/// libraries and headers stay out), the DLLs under `bin/` or the processor's folder in it on Windows.
fn wanted(rel: &Path) -> Option<String> {
    let name = rel.file_name()?.to_str()?;
    let folder = rel.parent()?;
    let keep = (folder.ends_with("lib") && name.contains(".so"))
        || ((folder.ends_with("bin") || folder.ends_with(DLLS)) && name.ends_with(".dll"));
    keep.then(|| name.to_string())
}

/// Unpack the libraries flat into `into`, keeping symlinks between them.
fn unpack(archive: &Path, into: &Path) -> Result<(), String> {
    std::fs::create_dir_all(into).map_err(|e| format!("{}: {e}", into.display()))?;
    let f = std::fs::File::open(archive).map_err(|e| format!("{}: {e}", archive.display()))?;
    let mut found = 0;
    if archive.extension().is_some_and(|e| e == "zip") {
        let mut z = zip::ZipArchive::new(f).map_err(|e| e.to_string())?;
        for i in 0..z.len() {
            let mut entry = z.by_index(i).map_err(|e| e.to_string())?;
            let Some(name) = entry.enclosed_name().as_deref().and_then(wanted) else { continue };
            let mut w = std::fs::File::create(into.join(&name)).map_err(|e| e.to_string())?;
            std::io::copy(&mut entry, &mut w).map_err(|e| e.to_string())?;
            found += 1;
        }
    } else {
        let mut t = tar::Archive::new(liblzma::read::XzDecoder::new(std::io::BufReader::new(f)));
        t.set_preserve_permissions(true);
        for entry in t.entries().map_err(|e| e.to_string())? {
            let mut entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path().map_err(|e| e.to_string())?.into_owned();
            let Some(name) = wanted(&path) else { continue };
            if let Some(target) = entry.link_name().map_err(|e| e.to_string())? {
                let target = target.file_name().ok_or("a link with no target")?.to_owned();
                link(&target, &into.join(&name))?;
            } else {
                entry.unpack(into.join(&name)).map_err(|e| e.to_string())?;
            }
            found += 1;
        }
    }
    if found == 0 {
        return Err(format!("{} holds no cuBLAS libraries", archive.display()));
    }
    Ok(())
}

#[cfg(unix)]
fn link(target: &std::ffi::OsStr, at: &Path) -> Result<(), String> {
    std::os::unix::fs::symlink(target, at).map_err(|e| format!("{}: {e}", at.display()))
}

#[cfg(not(unix))]
fn link(_: &std::ffi::OsStr, at: &Path) -> Result<(), String> {
    Err(format!("{}: a symlink in a Windows archive", at.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unpacks_windows_cublas_from_bin_arch() {
        use std::io::Write;
        let root = tempfile::tempdir().unwrap();
        let archive = root.path().join("cublas.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&archive).unwrap());
        let other = if DLLS == "bin/x64" { "bin/arm64" } else { "bin/x64" };
        for path in [
            format!("archive/{DLLS}/cublas64_13.dll"),
            format!("archive/{DLLS}/cublasLt64_13.dll"),
            format!("archive/{DLLS}/skip.lib"),
            format!("archive/{other}/skip.dll"),
            "archive/other/x64/skip.dll".into(),
        ] {
            zip.start_file(path, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(b"library").unwrap();
        }
        zip.finish().unwrap();
        let into = root.path().join("cuda");
        unpack(&archive, &into).unwrap();
        assert_eq!(std::fs::read(into.join("cublas64_13.dll")).unwrap(), b"library");
        assert_eq!(std::fs::read(into.join("cublasLt64_13.dll")).unwrap(), b"library");
        assert_eq!(std::fs::read_dir(&into).unwrap().count(), 2);
        assert_eq!(wanted(Path::new("archive/bin/cublas.dll")).as_deref(), Some("cublas.dll"));
    }

    fn tar_xz() -> Vec<u8> {
        let mut b = tar::Builder::new(liblzma::write::XzEncoder::new(Vec::new(), 1));
        let mut add = |path: &str, data: &[u8]| {
            let mut h = tar::Header::new_gnu();
            h.set_size(data.len() as u64);
            h.set_mode(0o644);
            h.set_cksum();
            b.append_data(&mut h, path, data).unwrap();
        };
        add("libcublas-linux-x86_64-13.1.0.3-archive/lib/libcublas.so.13.1.0.3", b"real cublas");
        add("libcublas-linux-x86_64-13.1.0.3-archive/lib/libcublas_static.a", b"static, left out");
        add("libcublas-linux-x86_64-13.1.0.3-archive/include/cublas.h", b"header, left out");
        let mut h = tar::Header::new_gnu();
        h.set_entry_type(tar::EntryType::Symlink);
        h.set_size(0);
        h.set_cksum();
        b.append_link(&mut h, "libcublas-linux-x86_64-13.1.0.3-archive/lib/libcublas.so.13", "libcublas.so.13.1.0.3")
            .unwrap();
        b.into_inner().unwrap().finish().unwrap()
    }

    async fn serve(body: Vec<u8>) -> String {
        let app = axum::Router::new().route("/a.tar.xz", axum::routing::get(move || async move { body.clone() }));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        format!("http://{addr}/a.tar.xz")
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn fetches_checks_and_keeps_only_the_shared_libraries() {
        let body = tar_xz();
        let sha: &'static str = Box::leak(hex::encode(<sha2::Sha256 as sha2::Digest>::digest(&body)).into_boxed_str());
        let url = serve(body).await;
        let root = tempfile::tempdir().unwrap();
        let paths = Paths::new(root.path().to_path_buf());
        let a = Archive { path: "x/a.tar.xz", size: 0, sha256: sha };
        let d = fetch_from(&fetch::client(), &url, &a, &paths, |_, _| {}).await.unwrap();
        assert_eq!(ready(&paths), Some(d.clone()));
        assert_eq!(std::fs::read(d.join("libcublas.so.13")).unwrap(), b"real cublas");
        assert!(!d.join("libcublas_static.a").exists() && !d.join("cublas.h").exists());
        assert!(!paths.cuda().join("a.tar.xz").exists());
        let (var, value) = env(&d);
        assert_eq!(var, "LD_LIBRARY_PATH");
        assert_eq!(std::env::split_paths(&value).next(), Some(d));
    }

    #[tokio::test]
    async fn a_wrong_hash_leaves_no_libraries() {
        let url = serve(tar_xz()).await;
        let root = tempfile::tempdir().unwrap();
        let paths = Paths::new(root.path().to_path_buf());
        let a = Archive { path: "x/a.tar.xz", size: 0, sha256: "00" };
        assert_eq!(fetch_from(&fetch::client(), &url, &a, &paths, |_, _| {}).await.unwrap_err(), fetch::DAMAGED);
        assert!(ready(&paths).is_none());
    }

    #[test]
    fn every_platform_the_engine_ships_for_has_an_archive() {
        let older = [&LINUX_X64, &LINUX_ARM64, &WINDOWS_X64].map(|a| (a, "13.1.0.3"));
        for (a, version) in older.into_iter().chain([(&WINDOWS_ARM64, WINDOWS_ARM64_VERSION)]) {
            assert!(a.path.contains(version) && a.sha256.len() == 64 && a.size > 100 << 20);
        }
        assert!(archive().is_none_or(|a| a.path.contains(VERSION)));
    }
}

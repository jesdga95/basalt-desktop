//! Resumable, hash-checked downloads. A partial file sits beside the target as `.part` and resumes with a Range
//! request; the target appears only once its SHA-256 matches.
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use futures_util::StreamExt;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// rustls with ring: it builds everywhere without extra toolchains (aws-lc needs CMake and NASM on Windows).
pub fn install_tls_provider() {
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
}

pub fn client() -> reqwest::Client {
    install_tls_provider();
    reqwest::Client::builder()
        .user_agent(concat!("basalt-manager/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(std::time::Duration::from_secs(20))
        .build()
        .expect("TLS client")
}

pub fn part_path(dest: &Path) -> PathBuf {
    let mut s = dest.as_os_str().to_owned();
    s.push(".part");
    PathBuf::from(s)
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    Done,
    Paused,
}

/// Download `url` to `dest`, resuming a `.part` file, and check it against `sha256` (lowercase hex). `progress` gets
/// (bytes done, total if known). Setting `stop` pauses: the partial file stays for the next call.
pub async fn download(
    http: &reqwest::Client,
    url: &str,
    dest: &Path,
    sha256: &str,
    stop: &AtomicBool,
    mut progress: impl FnMut(u64, Option<u64>),
) -> Result<Outcome, String> {
    let part = part_path(dest);
    if let Some(dir) = dest.parent() {
        tokio::fs::create_dir_all(dir).await.map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let mut hasher = Sha256::new();
    let mut have = 0u64;
    if let Ok(mut f) = tokio::fs::File::open(&part).await {
        let mut buf = vec![0u8; 1 << 20];
        loop {
            let n = f.read(&mut buf).await.map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            have += n as u64;
        }
    }
    let mut req = http.get(url);
    if have > 0 {
        req = req.header(reqwest::header::RANGE, format!("bytes={have}-"));
    }
    let resp = req.send().await.map_err(|e| format!("{url}: {e}"))?;
    let status = resp.status();
    if status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE && have > 0 {
        return finish(&part, dest, hasher, sha256).await.map(|_| Outcome::Done);
    }
    if !status.is_success() {
        return Err(format!("{url}: HTTP {status}"));
    }
    let resumed = have > 0 && status == reqwest::StatusCode::PARTIAL_CONTENT;
    if !resumed {
        hasher = Sha256::new();
        have = 0;
    }
    let total = resp.content_length().map(|n| n + have);
    let mut file = tokio::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(resumed)
        .truncate(!resumed)
        .open(&part)
        .await
        .map_err(|e| format!("{}: {e}", part.display()))?;
    progress(have, total);
    let mut body = resp.bytes_stream();
    while let Some(chunk) = body.next().await {
        let chunk = chunk.map_err(|e| format!("{url}: {e}"))?;
        file.write_all(&chunk).await.map_err(|e| format!("{}: {e}", part.display()))?;
        hasher.update(&chunk);
        have += chunk.len() as u64;
        progress(have, total);
        if stop.load(Ordering::Relaxed) {
            file.flush().await.map_err(|e| e.to_string())?;
            return Ok(Outcome::Paused);
        }
    }
    file.flush().await.map_err(|e| e.to_string())?;
    drop(file);
    finish(&part, dest, hasher, sha256).await.map(|_| Outcome::Done)
}

async fn finish(part: &Path, dest: &Path, hasher: Sha256, sha256: &str) -> Result<(), String> {
    let got = hex::encode(hasher.finalize());
    if !got.eq_ignore_ascii_case(sha256) {
        let _ = tokio::fs::remove_file(part).await;
        return Err(format!("{}: sha256 {got} does not match {sha256}; the partial file was removed", dest.display()));
    }
    tokio::fs::rename(part, dest).await.map_err(|e| format!("{}: {e}", dest.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::IntoResponse;
    use std::sync::Arc;

    fn data() -> Vec<u8> {
        (0..300_000u32).map(|i| (i * 7 % 251) as u8).collect()
    }

    async fn serve(range_ok: bool) -> String {
        let body = Arc::new(data());
        let app = axum::Router::new().route(
            "/f",
            axum::routing::get(move |h: HeaderMap| {
                let body = body.clone();
                async move {
                    let start = h
                        .get("range")
                        .and_then(|v| v.to_str().ok())
                        .and_then(|v| v.strip_prefix("bytes="))
                        .and_then(|v| v.trim_end_matches('-').parse::<usize>().ok());
                    match start {
                        Some(s) if range_ok && s >= body.len() => StatusCode::RANGE_NOT_SATISFIABLE.into_response(),
                        Some(s) if range_ok => (StatusCode::PARTIAL_CONTENT, body[s..].to_vec()).into_response(),
                        _ => (StatusCode::OK, body.to_vec()).into_response(),
                    }
                }
            }),
        );
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        format!("http://{addr}/f")
    }

    fn sha() -> String {
        hex::encode(Sha256::digest(data()))
    }

    #[tokio::test]
    async fn resumes_a_partial_file() {
        let url = serve(true).await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("pack.basalt");
        std::fs::write(part_path(&dest), &data()[..123_456]).unwrap();
        let mut first = None;
        let out = download(&client(), &url, &dest, &sha(), &AtomicBool::new(false), |d, _| {
            first.get_or_insert(d);
        })
        .await
        .unwrap();
        assert_eq!(out, Outcome::Done);
        assert_eq!(first, Some(123_456));
        assert_eq!(std::fs::read(&dest).unwrap(), data());
        assert!(!part_path(&dest).exists());
    }

    #[tokio::test]
    async fn restarts_when_the_server_ignores_range() {
        let url = serve(false).await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("pack.basalt");
        std::fs::write(part_path(&dest), b"garbage that is not the file").unwrap();
        download(&client(), &url, &dest, &sha(), &AtomicBool::new(false), |_, _| {}).await.unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), data());
    }

    #[tokio::test]
    async fn a_wrong_hash_leaves_nothing() {
        let url = serve(true).await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("pack.basalt");
        let err =
            download(&client(), &url, &dest, &"0".repeat(64), &AtomicBool::new(false), |_, _| {}).await.unwrap_err();
        assert!(err.contains("does not match"));
        assert!(!dest.exists() && !part_path(&dest).exists());
    }

    #[tokio::test]
    async fn pausing_keeps_the_partial_file() {
        let url = serve(true).await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("pack.basalt");
        let stop = AtomicBool::new(true);
        let out = download(&client(), &url, &dest, &sha(), &stop, |_, _| {}).await.unwrap();
        assert_eq!(out, Outcome::Paused);
        assert!(part_path(&dest).exists() && !dest.exists());
        let out = download(&client(), &url, &dest, &sha(), &AtomicBool::new(false), |_, _| {}).await.unwrap();
        assert_eq!(out, Outcome::Done);
        assert_eq!(std::fs::read(&dest).unwrap(), data());
    }
}

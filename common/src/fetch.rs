//! Resumable, hash-checked downloads. Large files come in over several ranged connections at once, into one `.part`
//! file beside the target; `.part.ranges` records how far each range got, so a pause or a crash resumes where it
//! stopped. The SHA-256 runs over the contiguous start of the file as it fills, and the target appears only once it
//! matches. A server that ignores Range sends the whole file on one connection.
//!
//! What keeps a bad byte out: a range's position counts a byte only after the write that holds it has finished, so
//! the hash never reads ahead of the disk. A reply is used only if it is a 206 that starts at the byte asked for. The
//! position saved for resuming is the last one synced to disk, and a resume starts the hash again from byte 0 over
//! everything kept, so the final SHA-256 covers every byte; a mismatch removes all of it.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

/// Connections per large file; files below `SPLIT_MIN` take one.
const CONNECTIONS: u64 = 8;
const SPLIT_MIN: u64 = 64 << 20;
/// A connection that sends nothing for this long is dropped and its range retried.
const STALL: Duration = Duration::from_secs(60);
const RETRIES: u32 = 4;
/// The resume position moves up after this many bytes are synced to disk.
const SYNC_EVERY: u64 = 32 << 20;

/// rustls with ring: it builds everywhere without extra toolchains (aws-lc needs CMake and NASM on Windows).
pub fn install_tls_provider() {
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
}

/// HTTP/1.1 only, so the ranges of one download open separate connections (HTTP/2 would carry them all on one).
pub fn client() -> reqwest::Client {
    install_tls_provider();
    reqwest::Client::builder()
        .http1_only()
        .user_agent(concat!("basalt-manager/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(20))
        .build()
        .expect("TLS client")
}

fn with_suffix(dest: &Path, suffix: &str) -> PathBuf {
    let mut s = dest.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

pub fn part_path(dest: &Path) -> PathBuf {
    with_suffix(dest, ".part")
}

fn ranges_path(dest: &Path) -> PathBuf {
    with_suffix(dest, ".part.ranges")
}

/// One slice of the file: bytes `start..end`, of which `start..at` are on disk.
struct Range {
    start: u64,
    end: u64,
    /// Bytes `start..at` are written (flushed to the file).
    at: AtomicU64,
    /// Bytes `start..safe` are also synced to disk; this is what the ranges file records for a resume.
    safe: AtomicU64,
}

fn read_ranges(dest: &Path, total: u64, sha256: &str) -> Option<Vec<Range>> {
    let text = std::fs::read_to_string(ranges_path(dest)).ok()?;
    let mut lines = text.lines();
    // Older downloads recorded just the length. Keep their progress and still verify the final digest.
    let mut header = lines.next()?.split_whitespace();
    if header.next()?.parse::<u64>().ok()? != total
        || header.next().is_some_and(|old| !old.eq_ignore_ascii_case(sha256))
    {
        return None;
    }
    let ranges: Vec<Range> = lines
        .map(|l| {
            let v: Vec<u64> = l.split_whitespace().filter_map(|x| x.parse().ok()).collect();
            (v.len() == 3 && v[0] <= v[1] && v[1] <= v[2]).then(|| Range {
                start: v[0],
                at: AtomicU64::new(v[1]),
                safe: AtomicU64::new(v[1]),
                end: v[2],
            })
        })
        .collect::<Option<_>>()?;
    let joined =
        ranges.first()?.start == 0 && ranges.last()?.end == total && ranges.windows(2).all(|w| w[0].end == w[1].start);
    joined.then_some(ranges)
}

fn write_ranges(dest: &Path, total: u64, sha256: &str, ranges: &[Range]) -> Result<(), String> {
    let mut text = format!("{total} {sha256}\n");
    for r in ranges {
        text.push_str(&format!("{} {} {}\n", r.start, r.safe.load(Ordering::Relaxed), r.end));
    }
    let path = ranges_path(dest);
    std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))
}

/// Bytes already on disk for a paused download of `dest`.
pub fn have(dest: &Path) -> u64 {
    let Ok(text) = std::fs::read_to_string(ranges_path(dest)) else { return 0 };
    text.lines()
        .skip(1)
        .filter_map(|l| {
            let v: Vec<u64> = l.split_whitespace().filter_map(|x| x.parse().ok()).collect();
            (v.len() == 3).then(|| v[1].saturating_sub(v[0]))
        })
        .sum()
}

/// Remove a download's partial files.
pub fn discard(dest: &Path) {
    let _ = std::fs::remove_file(part_path(dest));
    let _ = std::fs::remove_file(ranges_path(dest));
}

/// What a failed hash check says to the user. The hashes go to the log only.
pub const DAMAGED: &str = "The download was damaged, so I removed it. Try again.";

fn damaged(dest: &Path, got: &str, want: &str) -> String {
    eprintln!("basalt-manager: {}: sha256 {got} does not match {want}; the partial file was removed", dest.display());
    DAMAGED.to_string()
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    Done,
    Paused,
}

/// Download `url` to `dest`, resuming a partial download, and check it against `sha256` (lowercase hex). `progress`
/// gets (bytes done, total). Setting `stop` pauses: the partial file stays for the next call.
pub async fn download(
    http: &reqwest::Client,
    url: &str,
    dest: &Path,
    sha256: &str,
    stop: &AtomicBool,
    progress: impl FnMut(u64, Option<u64>),
) -> Result<Outcome, String> {
    download_split(http, url, dest, sha256, stop, progress, SPLIT_MIN, Duration::from_millis(250)).await
}

#[allow(clippy::too_many_arguments)]
async fn download_split(
    http: &reqwest::Client,
    url: &str,
    dest: &Path,
    sha256: &str,
    stop: &AtomicBool,
    mut progress: impl FnMut(u64, Option<u64>),
    split_min: u64,
    tick: Duration,
) -> Result<Outcome, String> {
    if let Some(dir) = dest.parent() {
        tokio::fs::create_dir_all(dir).await.map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let first =
        http.get(url).header(reqwest::header::RANGE, "bytes=0-").send().await.map_err(|e| format!("{url}: {e}"))?;
    let status = first.status();
    if !status.is_success() {
        return Err(format!("{url}: HTTP {status}"));
    }
    let total = first
        .headers()
        .get(reqwest::header::CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.rsplit('/').next())
        .and_then(|v| v.parse::<u64>().ok());
    let Some(total) = total.filter(|_| status == reqwest::StatusCode::PARTIAL_CONTENT) else {
        discard(dest);
        return whole(first, url, dest, sha256, stop, &mut progress).await;
    };
    drop(first);
    let part = part_path(dest);
    let ranges = match read_ranges(dest, total, sha256) {
        Some(r) if part.metadata().is_ok_and(|m| m.len() == total) => r,
        _ => {
            let n = if total >= split_min { CONNECTIONS } else { 1 };
            let step = total.div_ceil(n).max(1);
            let ranges: Vec<Range> = (0..n)
                .map(|i| (i * step, ((i + 1) * step).min(total)))
                .filter(|(a, b)| a < b || total == 0)
                .map(|(start, end)| Range { start, end, at: AtomicU64::new(start), safe: AtomicU64::new(start) })
                .collect();
            let f = std::fs::File::create(&part).map_err(|e| format!("{}: {e}", part.display()))?;
            f.set_len(total).map_err(|e| format!("{}: {e}", part.display()))?;
            write_ranges(dest, total, sha256, &ranges)?;
            ranges
        }
    };
    progress(ranges.iter().map(|r| r.at.load(Ordering::Relaxed) - r.start).sum(), Some(total));
    let ranges = Arc::new(ranges);
    let halt = Arc::new(AtomicBool::new(stop.load(Ordering::Relaxed)));
    let mut workers = tokio::task::JoinSet::new();
    for i in 0..ranges.len() {
        let (http, url, part, ranges, halt) =
            (http.clone(), url.to_string(), part.clone(), ranges.clone(), halt.clone());
        workers.spawn(async move { fill(&http, &url, &part, &ranges[i], &halt).await });
    }
    let mut hasher = Sha256::new();
    let mut hashed = 0u64;
    let mut reader = tokio::fs::File::open(&part).await.map_err(|e| format!("{}: {e}", part.display()))?;
    let mut buf = vec![0u8; 4 << 20];
    let mut failure: Option<String> = None;
    let mut tick = tokio::time::interval(tick);
    loop {
        tick.tick().await;
        if stop.load(Ordering::Relaxed) {
            halt.store(true, Ordering::Relaxed);
        }
        while let Some(done) = workers.try_join_next() {
            if let Err(e) = done.map_err(|e| e.to_string()).and_then(|r| r) {
                failure.get_or_insert(e);
                halt.store(true, Ordering::Relaxed);
            }
        }
        let done: u64 = ranges.iter().map(|r| r.at.load(Ordering::Relaxed) - r.start).sum();
        progress(done, Some(total));
        let contiguous = contiguous(&ranges);
        while hashed < contiguous {
            let n = ((contiguous - hashed) as usize).min(buf.len());
            reader.read_exact(&mut buf[..n]).await.map_err(|e| format!("{}: {e}", part.display()))?;
            hasher.update(&buf[..n]);
            hashed += n as u64;
        }
        if workers.is_empty() {
            break;
        }
        write_ranges(dest, total, sha256, &ranges)?;
    }
    write_ranges(dest, total, sha256, &ranges)?;
    if let Some(e) = failure {
        return Err(e);
    }
    if hashed < total {
        return Ok(Outcome::Paused);
    }
    drop(reader);
    let got = hex::encode(hasher.finalize());
    if !got.eq_ignore_ascii_case(sha256) {
        discard(dest);
        return Err(damaged(dest, &got, sha256));
    }
    let _ = std::fs::remove_file(ranges_path(dest));
    tokio::fs::rename(&part, dest).await.map_err(|e| format!("{}: {e}", dest.display()))?;
    Ok(Outcome::Done)
}

/// How far the file is on disk without a gap from its first byte.
fn contiguous(ranges: &[Range]) -> u64 {
    let mut upto = 0;
    for r in ranges {
        let at = r.at.load(Ordering::Relaxed);
        upto = at;
        if at < r.end {
            break;
        }
    }
    upto
}

/// Fetch the rest of one range into its place in `part`, retrying a dropped or stalled connection.
async fn fill(http: &reqwest::Client, url: &str, part: &Path, r: &Range, halt: &AtomicBool) -> Result<(), String> {
    let mut tries = 0;
    loop {
        let at = r.at.load(Ordering::Relaxed);
        if at >= r.end || halt.load(Ordering::Relaxed) {
            return Ok(());
        }
        match fill_once(http, url, part, r, at, halt).await {
            Ok(()) => tries = 0,
            // A connection that brought data before it dropped starts the count again.
            Err(_) if r.at.load(Ordering::Relaxed) > at => tries = 0,
            Err(e) if tries + 1 >= RETRIES => return Err(e),
            Err(_) => {
                tries += 1;
                tokio::time::sleep(Duration::from_secs(1 << tries)).await;
            }
        }
    }
}

async fn fill_once(
    http: &reqwest::Client,
    url: &str,
    part: &Path,
    r: &Range,
    at: u64,
    halt: &AtomicBool,
) -> Result<(), String> {
    let resp = http
        .get(url)
        .header(reqwest::header::RANGE, format!("bytes={at}-{}", r.end - 1))
        .send()
        .await
        .map_err(|e| format!("{url}: {e}"))?;
    if resp.status() != reqwest::StatusCode::PARTIAL_CONTENT {
        return Err(format!("{url}: HTTP {} for a range", resp.status()));
    }
    // A 206 for some other bytes would land at the wrong place.
    let starts = resp
        .headers()
        .get(reqwest::header::CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("bytes "))
        .and_then(|v| v.split(['-', '/']).next())
        .and_then(|v| v.parse::<u64>().ok());
    if starts != Some(at) {
        return Err(format!("{url}: the reply starts at {starts:?}, not {at}"));
    }
    let mut file =
        tokio::fs::OpenOptions::new().write(true).open(part).await.map_err(|e| format!("{}: {e}", part.display()))?;
    file.seek(std::io::SeekFrom::Start(at)).await.map_err(|e| e.to_string())?;
    let mut body = resp.bytes_stream();
    let mut pos = at;
    let mut synced = at;
    while pos < r.end && !halt.load(Ordering::Relaxed) {
        let chunk = match tokio::time::timeout(STALL, body.next()).await {
            Err(_) => return Err(format!("{url}: no data for {} s", STALL.as_secs())),
            Ok(None) => break,
            Ok(Some(c)) => c.map_err(|e| format!("{url}: {e}"))?,
        };
        let take = chunk.len().min((r.end - pos) as usize);
        file.write_all(&chunk[..take]).await.map_err(|e| format!("{}: {e}", part.display()))?;
        // tokio buffers writes: `write_all` returning does not mean the bytes are in the file. The hash reads the
        // file by `at`, so a byte is counted only once the write has finished.
        file.flush().await.map_err(|e| e.to_string())?;
        pos += take as u64;
        r.at.store(pos, Ordering::Relaxed);
        if pos - synced >= SYNC_EVERY {
            file.sync_data().await.map_err(|e| e.to_string())?;
            r.safe.store(pos, Ordering::Relaxed);
            synced = pos;
        }
    }
    file.sync_data().await.map_err(|e| e.to_string())?;
    r.safe.store(pos, Ordering::Relaxed);
    if pos < r.end && !halt.load(Ordering::Relaxed) {
        return Err(format!("{url}: the connection closed early"));
    }
    Ok(())
}

/// The most one `range` call reads: a pack's header, metadata and small sections, never a weight section.
pub const RANGE_MAX: u64 = 64 << 20;

/// The longest a request waits here for a server that answered 429; a longer pause is an error that says how long.
const PATIENCE: Duration = Duration::from_secs(60);

/// How long a 429 asks to wait: `Retry-After` in seconds, else the reset (`t=`) of Hugging Face's `RateLimit`, else five
/// seconds.
fn retry_after(h: &reqwest::header::HeaderMap) -> Duration {
    let text = |name: &str| h.get(name).and_then(|v| v.to_str().ok());
    let reset = || text("ratelimit")?.split(';').find_map(|p| p.trim().strip_prefix("t="))?.parse().ok();
    let seconds = text("retry-after").and_then(|v| v.trim().parse().ok()).or_else(reset);
    Duration::from_secs(seconds.unwrap_or(5).max(1))
}

/// GET `url`, or its bytes `span` (the first and the last). After a 429 no request made here goes to that host until the
/// pause it asked for is over.
pub async fn get(http: &reqwest::Client, url: &str, span: Option<(u64, u64)>) -> Result<reqwest::Response, String> {
    static PAUSED: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    let paused = PAUSED.get_or_init(Default::default);
    let asked = reqwest::Url::parse(url).map_err(|e| format!("{url}: {e}"))?;
    for _ in 0..=RETRIES {
        let until = paused.lock().unwrap().get(asked.authority()).copied();
        if let Some(wait) = until.and_then(|t| t.checked_duration_since(Instant::now())) {
            if wait > PATIENCE {
                return Err(format!("{} takes no more requests for {} s", asked.authority(), wait.as_secs()));
            }
            tokio::time::sleep(wait).await;
        }
        let mut request = http.get(asked.clone());
        if let Some((first, last)) = span {
            request = request.header(reqwest::header::RANGE, format!("bytes={first}-{last}"));
        }
        let reply = request.send().await.map_err(|e| format!("{url}: {e}"))?;
        if reply.status() != reqwest::StatusCode::TOO_MANY_REQUESTS {
            return Ok(reply);
        }
        let until = Instant::now() + retry_after(reply.headers());
        let mut paused = paused.lock().unwrap();
        // the host asked, and the one it redirected to
        for host in [asked.authority(), reply.url().authority()] {
            paused.insert(host.to_string(), until);
        }
    }
    Err(format!("{url}: HTTP 429 Too Many Requests"))
}

/// `len` bytes of `url` from `start`, from a 206 reply that starts at the byte asked for, and the address that served
/// them: past the redirects of `url`, the next range of the same file can be asked of it directly.
pub async fn range(http: &reqwest::Client, url: &str, start: u64, len: u64) -> Result<(Vec<u8>, String), String> {
    if len == 0 || len > RANGE_MAX {
        return Err(format!("{url}: a range of {len} bytes"));
    }
    let resp = get(http, url, Some((start, start + len - 1))).await?;
    if resp.status() != reqwest::StatusCode::PARTIAL_CONTENT {
        return Err(format!("{url}: HTTP {} for a range", resp.status()));
    }
    let starts = resp
        .headers()
        .get(reqwest::header::CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("bytes "))
        .and_then(|v| v.split(['-', '/']).next())
        .and_then(|v| v.parse::<u64>().ok());
    if starts != Some(start) {
        return Err(format!("{url}: the reply starts at {starts:?}, not {start}"));
    }
    let served = resp.url().to_string();
    let body = resp.bytes().await.map_err(|e| format!("{url}: {e}"))?;
    if body.len() as u64 != len {
        return Err(format!("{url}: {} bytes for a range of {len}", body.len()));
    }
    Ok((body.to_vec(), served))
}

/// The whole file on one connection, for a server that ignores Range.
async fn whole(
    resp: reqwest::Response,
    url: &str,
    dest: &Path,
    sha256: &str,
    stop: &AtomicBool,
    progress: &mut impl FnMut(u64, Option<u64>),
) -> Result<Outcome, String> {
    let part = part_path(dest);
    let total = resp.content_length();
    let mut file = tokio::fs::File::create(&part).await.map_err(|e| format!("{}: {e}", part.display()))?;
    let mut hasher = Sha256::new();
    let mut have = 0u64;
    let mut body = resp.bytes_stream();
    loop {
        let chunk = match tokio::time::timeout(STALL, body.next()).await {
            Err(_) => return Err(format!("{url}: no data for {} s", STALL.as_secs())),
            Ok(None) => break,
            Ok(Some(c)) => c.map_err(|e| format!("{url}: {e}"))?,
        };
        file.write_all(&chunk).await.map_err(|e| format!("{}: {e}", part.display()))?;
        hasher.update(&chunk);
        have += chunk.len() as u64;
        progress(have, total);
        if stop.load(Ordering::Relaxed) {
            drop(file);
            discard(dest);
            return Ok(Outcome::Paused);
        }
    }
    file.flush().await.map_err(|e| e.to_string())?;
    drop(file);
    let got = hex::encode(hasher.finalize());
    if !got.eq_ignore_ascii_case(sha256) {
        discard(dest);
        return Err(damaged(dest, &got, sha256));
    }
    tokio::fs::rename(&part, dest).await.map_err(|e| format!("{}: {e}", dest.display()))?;
    Ok(Outcome::Done)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::IntoResponse;
    use std::sync::atomic::AtomicUsize;

    fn data() -> Vec<u8> {
        (0..300_000u32).map(|i| (i * 7 % 251) as u8).collect()
    }

    /// A file server; `range_ok` false ignores Range, and `drop_after` cuts each ranged reply after that many bytes.
    async fn serve(range_ok: bool, drop_after: Option<usize>, ranged: Arc<AtomicUsize>) -> String {
        let body = Arc::new(data());
        let app = axum::Router::new().route(
            "/f",
            axum::routing::get(move |h: HeaderMap| {
                let (body, ranged) = (body.clone(), ranged.clone());
                async move {
                    let spec = h.get("range").and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("bytes="));
                    let Some((a, b)) = spec.and_then(|v| v.split_once('-')).filter(|_| range_ok) else {
                        return (StatusCode::OK, body.to_vec()).into_response();
                    };
                    let a: usize = a.parse().unwrap();
                    let b: usize = if b.is_empty() { body.len() - 1 } else { b.parse().unwrap() };
                    ranged.fetch_add(1, Ordering::Relaxed);
                    let mut slice = body[a..=b].to_vec();
                    if let Some(n) = drop_after {
                        slice.truncate(n);
                    }
                    let cr = format!("bytes {a}-{b}/{}", body.len());
                    (StatusCode::PARTIAL_CONTENT, [("content-range", cr)], slice).into_response()
                }
            }),
        );
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        format!("http://{addr}/f")
    }

    /// A big file (pseudo-random, so a zero-filled or misplaced block shows) on a server with a tunable fault.
    #[derive(Clone, Copy)]
    enum Fault {
        None,
        /// Every Nth ranged reply is cut short, half way, and the connection closes.
        Short(usize),
        /// Every Nth ranged reply answers 200 with the whole file.
        Whole(usize),
        /// Every Nth ranged reply answers 206 for the wrong offset.
        WrongStart(usize),
        /// Every Nth ranged reply is slowed down by 30 ms per 64 KiB.
        Slow(usize),
    }

    fn big(n: usize) -> Arc<Vec<u8>> {
        let mut x = 0x9E3779B97F4A7C15u64;
        Arc::new(
            (0..n)
                .map(|_| {
                    x ^= x << 13;
                    x ^= x >> 7;
                    x ^= x << 17;
                    (x >> 24) as u8
                })
                .collect(),
        )
    }

    async fn serve_big(body: Arc<Vec<u8>>, fault: Fault) -> String {
        let count = Arc::new(AtomicUsize::new(0));
        let app = axum::Router::new().route(
            "/f",
            axum::routing::get(move |h: HeaderMap| {
                let (body, count) = (body.clone(), count.clone());
                async move {
                    let spec = h.get("range").and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("bytes="));
                    let (a, b) = spec.and_then(|v| v.split_once('-')).unwrap();
                    let a: usize = a.parse().unwrap();
                    let b: usize = if b.is_empty() { body.len() - 1 } else { b.parse().unwrap() };
                    let n = count.fetch_add(1, Ordering::Relaxed);
                    let hit = |every: usize| n > 0 && n % every == 0;
                    let cr = |a: usize| format!("bytes {a}-{b}/{}", body.len());
                    match fault {
                        Fault::Whole(e) if hit(e) => (StatusCode::OK, body.to_vec()).into_response(),
                        Fault::WrongStart(e) if hit(e) && a > 0 => {
                            let a2 = a - 1;
                            (StatusCode::PARTIAL_CONTENT, [("content-range", cr(a2))], body[a2..=b].to_vec())
                                .into_response()
                        }
                        Fault::Short(e) if hit(e) => {
                            let len = b - a + 1;
                            let part = body[a..a + len / 2].to_vec();
                            let s = futures_util::stream::iter(vec![
                                Ok::<_, std::io::Error>(axum::body::Bytes::from(part)),
                                Err(std::io::Error::other("reset")),
                            ]);
                            (StatusCode::PARTIAL_CONTENT, [("content-range", cr(a))], axum::body::Body::from_stream(s))
                                .into_response()
                        }
                        Fault::Slow(e) if hit(e) => {
                            let chunks: Vec<_> = body[a..=b].chunks(65536).map(|c| c.to_vec()).collect();
                            let s = futures_util::stream::iter(chunks).then(|c| async move {
                                tokio::time::sleep(Duration::from_millis(30)).await;
                                Ok::<_, std::io::Error>(axum::body::Bytes::from(c))
                            });
                            (StatusCode::PARTIAL_CONTENT, [("content-range", cr(a))], axum::body::Body::from_stream(s))
                                .into_response()
                        }
                        _ => (StatusCode::PARTIAL_CONTENT, [("content-range", cr(a))], body[a..=b].to_vec())
                            .into_response(),
                    }
                }
            }),
        );
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        format!("http://{addr}/f")
    }

    /// A 429 is waited out for as long as it asks, by every request to that host, and a pause too long to sit through is
    /// an error that sends nothing more.
    #[tokio::test]
    async fn a_429_pauses_every_request_to_the_host() {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let log = asked.clone();
        let app = axum::Router::new()
            .route(
                "/busy",
                axum::routing::get(move || {
                    let mut l = log.lock().unwrap();
                    l.push(Instant::now());
                    let first = l.len() == 1;
                    async move {
                        if first {
                            (StatusCode::TOO_MANY_REQUESTS, [("retry-after", "1")], "").into_response()
                        } else {
                            "ok".into_response()
                        }
                    }
                }),
            )
            .route("/other", axum::routing::get(|| async { "ok" }))
            .route(
                "/closed",
                axum::routing::get(|| async {
                    (StatusCode::TOO_MANY_REQUESTS, [("ratelimit", "\"api\";r=0;t=300")], "").into_response()
                }),
            );
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        let (http, at) = (client(), |p: &str| format!("http://{addr}/{p}"));
        let busy = tokio::spawn({
            let (http, url) = (http.clone(), at("busy"));
            async move { get(&http, &url, None).await.unwrap().status() }
        });
        while asked.lock().unwrap().is_empty() {
            tokio::task::yield_now().await;
        }
        assert_eq!(busy.await.unwrap(), StatusCode::OK);
        {
            let asked = asked.lock().unwrap();
            assert_eq!(asked.len(), 2);
            assert!(asked[1] - asked[0] >= Duration::from_millis(950), "asked again only after the pause");
        }
        let e = get(&http, &at("closed"), None).await.unwrap_err();
        assert!(e.contains("takes no more requests for"), "{e}");
        let e = get(&http, &at("other"), None).await.unwrap_err();
        assert!(e.contains("takes no more requests for"), "the whole host waits: {e}");
    }

    async fn big_download(fault: Fault, size: usize) {
        let body = big(size);
        let want = hex::encode(Sha256::digest(&body[..]));
        let url = serve_big(body.clone(), fault).await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("pack.basalt");
        let out = download_split(
            &client(),
            &url,
            &dest,
            &want,
            &AtomicBool::new(false),
            |_, _| {},
            1000,
            Duration::from_millis(250),
        )
        .await;
        assert_eq!(out, Ok(Outcome::Done));
        assert!(std::fs::read(&dest).unwrap() == *body, "the file differs from the source");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_fast_big_download_hashes_right() {
        big_download(Fault::None, 256 << 20).await;
    }

    /// The hash must never read ahead of the disk: checking every millisecond used to catch bytes that were counted
    /// but still in tokio's write buffer, and the SHA-256 of the zeros came out wrong.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn the_hash_never_reads_ahead_of_the_disk() {
        let body = big(1 << 30);
        let want = hex::encode(Sha256::digest(&body[..]));
        let url = serve_big(body, Fault::None).await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("pack.basalt");
        let out = download_split(
            &client(),
            &url,
            &dest,
            &want,
            &AtomicBool::new(false),
            |_, _| {},
            1000,
            Duration::from_millis(1),
        )
        .await;
        assert_eq!(out, Ok(Outcome::Done));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn cut_short_replies_are_resumed_in_place() {
        big_download(Fault::Short(3), 64 << 20).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_200_for_a_range_is_never_written_at_an_offset() {
        big_download(Fault::Whole(3), 32 << 20).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_reply_for_the_wrong_offset_is_refused() {
        big_download(Fault::WrongStart(3), 32 << 20).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn slow_ranges_still_hash_right() {
        big_download(Fault::Slow(2), 16 << 20).await;
    }

    fn sha() -> String {
        hex::encode(Sha256::digest(data()))
    }

    #[tokio::test]
    async fn splits_a_large_file_over_several_connections() {
        let ranged = Arc::new(AtomicUsize::new(0));
        let url = serve(true, None, ranged.clone()).await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("pack.basalt");
        let out = download_split(
            &client(),
            &url,
            &dest,
            &sha(),
            &AtomicBool::new(false),
            |_, _| {},
            1000,
            Duration::from_millis(250),
        )
        .await
        .unwrap();
        assert_eq!(out, Outcome::Done);
        assert_eq!(std::fs::read(&dest).unwrap(), data());
        assert_eq!(ranged.load(Ordering::Relaxed), 1 + CONNECTIONS as usize);
        assert!(!part_path(&dest).exists() && !ranges_path(&dest).exists());
    }

    #[test]
    fn same_length_different_digest_starts_new_ranges() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("pack");
        let ranges = [Range { start: 0, at: 4.into(), safe: 4.into(), end: 8 }];
        write_ranges(&dest, 8, "aaa", &ranges).unwrap();
        assert_eq!(have(&dest), 4);
        assert!(read_ranges(&dest, 8, "aaa").is_some());
        assert!(read_ranges(&dest, 8, "bbb").is_none());
    }

    #[tokio::test]
    async fn resumes_each_range_where_it_stopped() {
        let url = serve(true, None, Arc::new(AtomicUsize::new(0))).await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("pack.basalt");
        // A window closed mid-download: half of each range on disk, the rest zero.
        let total = data().len() as u64;
        let step = total / 2;
        let mut part = data();
        part[100_000..150_000].fill(0);
        part[250_000..].fill(0);
        std::fs::write(part_path(&dest), &part).unwrap();
        std::fs::write(ranges_path(&dest), format!("{total}\n0 100000 {step}\n{step} 250000 {total}\n")).unwrap();
        assert_eq!(have(&dest), 200_000);
        let mut first = None;
        download_split(
            &client(),
            &url,
            &dest,
            &sha(),
            &AtomicBool::new(false),
            |d, _| {
                first.get_or_insert(d);
            },
            1000,
            Duration::from_millis(250),
        )
        .await
        .unwrap();
        assert_eq!(first, Some(200_000));
        assert_eq!(std::fs::read(&dest).unwrap(), data());
    }

    #[tokio::test]
    async fn a_dropped_connection_is_retried_from_where_it_got_to() {
        let ranged = Arc::new(AtomicUsize::new(0));
        let url = serve(true, Some(70_000), ranged.clone()).await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("pack.basalt");
        download(&client(), &url, &dest, &sha(), &AtomicBool::new(false), |_, _| {}).await.unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), data());
        assert!(ranged.load(Ordering::Relaxed) >= 5);
    }

    #[tokio::test]
    async fn takes_the_whole_file_when_the_server_ignores_range() {
        let url = serve(false, None, Arc::new(AtomicUsize::new(0))).await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("pack.basalt");
        std::fs::write(part_path(&dest), b"garbage that is not the file").unwrap();
        download(&client(), &url, &dest, &sha(), &AtomicBool::new(false), |_, _| {}).await.unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), data());
    }

    #[tokio::test]
    async fn a_kept_chunk_that_is_wrong_is_caught_and_all_of_it_removed() {
        let url = serve(true, None, Arc::new(AtomicUsize::new(0))).await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("pack.basalt");
        // The ranges file says 200000 bytes are good, but byte 50000 of them is not what the server has.
        let total = data().len() as u64;
        let step = total / 2;
        let mut part = data();
        part[50_000] ^= 1;
        part[250_000..].fill(0);
        std::fs::write(part_path(&dest), &part).unwrap();
        std::fs::write(ranges_path(&dest), format!("{total}\n0 100000 {step}\n{step} 250000 {total}\n")).unwrap();
        let err = download_split(
            &client(),
            &url,
            &dest,
            &sha(),
            &AtomicBool::new(false),
            |_, _| {},
            1000,
            Duration::from_millis(250),
        )
        .await
        .unwrap_err();
        assert_eq!(err, DAMAGED);
        assert!(!dest.exists() && !part_path(&dest).exists() && !ranges_path(&dest).exists());
    }

    #[tokio::test]
    async fn a_wrong_hash_leaves_nothing() {
        let url = serve(true, None, Arc::new(AtomicUsize::new(0))).await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("pack.basalt");
        let err = download_split(
            &client(),
            &url,
            &dest,
            &"0".repeat(64),
            &AtomicBool::new(false),
            |_, _| {},
            1000,
            Duration::from_millis(250),
        )
        .await
        .unwrap_err();
        assert_eq!(err, DAMAGED);
        assert!(!dest.exists() && !part_path(&dest).exists() && !ranges_path(&dest).exists());
    }

    #[tokio::test]
    async fn pausing_keeps_the_partial_file() {
        let url = serve(true, None, Arc::new(AtomicUsize::new(0))).await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("pack.basalt");
        let out = download_split(
            &client(),
            &url,
            &dest,
            &sha(),
            &AtomicBool::new(true),
            |_, _| {},
            1000,
            Duration::from_millis(250),
        )
        .await
        .unwrap();
        assert_eq!(out, Outcome::Paused);
        assert!(part_path(&dest).exists() && ranges_path(&dest).exists() && !dest.exists());
        let out = download_split(
            &client(),
            &url,
            &dest,
            &sha(),
            &AtomicBool::new(false),
            |_, _| {},
            1000,
            Duration::from_millis(250),
        )
        .await
        .unwrap();
        assert_eq!(out, Outcome::Done);
        assert_eq!(std::fs::read(&dest).unwrap(), data());
    }
}

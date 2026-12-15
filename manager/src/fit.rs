//! What fits: the engine's own plan of a start (`basalt --gpu-plan`, its `memory` section) for a pack and a model entry.
//! A pack that is not here is planned from a stub: its header, metadata and small sections fetched by HTTP Range into a
//! sparse file of the pack's size in the Manager's cache folder, one per pack hash, each section checked against the
//! hash the header gives it, and the head of each GGUF section the plan reads (its tensor list). A stub never lives in a models folder, so it is never taken for a model.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use std::sync::Arc;

use crate::api::{ApiError, App};
use crate::engine::install;
use crate::models::{self, RemoteFile};
use basalt_common::fetch;

/// A `.basalt` pack's header: the magic, the section count at byte 12, then a 128-byte entry per section.
const HEADER: u64 = 65536;
const MAGIC: &[u8] = b"BASALTMF";
const ENTRY: usize = 128;
/// The entry keys that change a plan, as the engine's flags.
const FLAGS: &[&str] = &[
    "gpu",
    "gpu-mode",
    "gpu-share",
    "kv",
    "kv-pool",
    "max-context",
    "max-running",
    "ple-io",
    "vram-reserve-mib",
    "expert-cache",
];
/// What the app says when the installed engine has no memory section in its plan.
pub const UPDATE: &str = "Update the engine to see the fit";

#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    pub name: String,
    pub offset: u64,
    pub bytes: u64,
    pub sha256: String,
}

/// The sections of a pack header; an error for anything that is not one.
pub fn sections(head: &[u8]) -> Result<Vec<Section>, String> {
    if head.len() < 16 || &head[..8] != MAGIC {
        return Err("not a .basalt pack".into());
    }
    let n = u32::from_le_bytes(head[12..16].try_into().unwrap()) as usize;
    if 64 + n * ENTRY > head.len() {
        return Err(format!("the header lists {n} sections, more than it holds"));
    }
    (0..n)
        .map(|i| {
            let e = &head[64 + i * ENTRY..64 + (i + 1) * ENTRY];
            let name = String::from_utf8(e[..64].iter().take_while(|&&b| b != 0).copied().collect())
                .map_err(|_| format!("section {i} has no name"))?;
            Ok(Section {
                name,
                offset: u64::from_le_bytes(e[64..72].try_into().unwrap()),
                bytes: u64::from_le_bytes(e[72..80].try_into().unwrap()),
                sha256: hex::encode(&e[80..112]),
            })
        })
        .collect()
}

/// The sections the engine's plan reads: the metadata, the dense index, the experts layout and the tokenizer.
pub fn planned(s: &Section) -> bool {
    matches!(s.name.as_str(), "meta" | "dense.index" | "experts.layout") || s.name.starts_with("tokenizer/")
}

/// The GGUF files a pack carries (`<part>/gguf`, a drafter's weights) whose tensor list the plan reads: only their head is
/// fetched, which their hash, of the whole section, cannot check.
pub fn gguf_head(s: &Section) -> bool {
    s.name.ends_with("/gguf")
}

/// The length of a GGUF file's head (the header, its key-values and its tensor list) in `b`; None while `b` holds less.
pub fn gguf_head_len(b: &[u8]) -> Option<usize> {
    struct R<'a>(&'a [u8], usize);
    impl R<'_> {
        fn take(&mut self, n: usize) -> Option<&[u8]> {
            let s = self.0.get(self.1..self.1.checked_add(n)?)?;
            self.1 += n;
            Some(s)
        }
        fn u32(&mut self) -> Option<u32> {
            self.take(4).map(|s| u32::from_le_bytes(s.try_into().unwrap()))
        }
        fn u64(&mut self) -> Option<u64> {
            self.take(8).map(|s| u64::from_le_bytes(s.try_into().unwrap()))
        }
        fn string(&mut self) -> Option<()> {
            let n = usize::try_from(self.u64()?).ok()?;
            self.take(n).map(|_| ())
        }
        fn value(&mut self, t: u32) -> Option<()> {
            match t {
                0 | 1 | 7 => self.take(1).map(|_| ()),
                2 | 3 => self.take(2).map(|_| ()),
                4..=6 => self.take(4).map(|_| ()),
                10..=12 => self.take(8).map(|_| ()),
                8 => self.string(),
                9 => {
                    let (et, n) = (self.u32()?, self.u64()?);
                    (0..n).try_for_each(|_| self.value(et))
                }
                _ => None,
            }
        }
    }
    let mut r = R(b, 0);
    if r.take(4)? != b"GGUF" {
        return None;
    }
    r.u32()?;
    let (tensors, kvs) = (r.u64()?, r.u64()?);
    for _ in 0..kvs {
        r.string()?;
        let t = r.u32()?;
        r.value(t)?;
    }
    for _ in 0..tensors {
        r.string()?;
        let dims = usize::try_from(r.u32()?).ok()?;
        r.take(dims.checked_mul(8)?.checked_add(12)?)?;
    }
    Some(r.1)
}

/// The head of a GGUF section, fetched in growing ranges until its tensor list ends.
async fn fetch_gguf_head(http: &reqwest::Client, url: &str, s: &Section) -> Result<Vec<u8>, String> {
    let mut n = (1u64 << 20).min(s.bytes);
    loop {
        let b = fetch::range(http, url, s.offset, n).await?;
        if let Some(len) = gguf_head_len(&b) {
            return Ok(b[..len].to_vec());
        }
        if n == s.bytes || n >= fetch::RANGE_MAX {
            return Err(format!("section {}: no GGUF tensor list in its first {n} bytes", s.name));
        }
        n = (n * 4).min(s.bytes).min(fetch::RANGE_MAX);
    }
}

/// The stub of `remote` in `cache`: made once per pack hash, each section's bytes checked before they are kept.
pub async fn stub(http: &reqwest::Client, url: &str, remote: &RemoteFile, cache: &Path) -> Result<PathBuf, String> {
    let hash = remote.sha256.to_ascii_lowercase();
    if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("{}: no sha256 to name its stub by", remote.file));
    }
    let path = cache.join(format!("{hash}.basalt"));
    let done = cache.join(format!("{hash}.ready2")); // 2: the stubs that hold the GGUF sections' heads
    if done.exists() && std::fs::metadata(&path).is_ok_and(|m| m.len() == remote.size) {
        return Ok(path);
    }
    std::fs::create_dir_all(cache).map_err(|e| format!("{}: {e}", cache.display()))?;
    let head = fetch::range(http, url, 0, HEADER.min(remote.size)).await?;
    let mut parts = vec![(0u64, head.clone())];
    for s in sections(&head)?.into_iter().filter(planned) {
        if s.offset.checked_add(s.bytes).is_none_or(|end| end > remote.size) {
            return Err(format!("{}: section {} lies past the end of the pack", remote.file, s.name));
        }
        let bytes = if s.bytes == 0 { Vec::new() } else { fetch::range(http, url, s.offset, s.bytes).await? };
        if hex::encode(Sha256::digest(&bytes)) != s.sha256 {
            return Err(format!("{}: section {} does not match its hash", remote.file, s.name));
        }
        parts.push((s.offset, bytes));
    }
    for s in sections(&head)?.into_iter().filter(gguf_head) {
        if s.offset.checked_add(s.bytes).is_none_or(|end| end > remote.size) {
            return Err(format!("{}: section {} lies past the end of the pack", remote.file, s.name));
        }
        if s.bytes > 0 {
            let bytes = fetch_gguf_head(http, url, &s).await.map_err(|e| format!("{}: {e}", remote.file))?;
            parts.push((s.offset, bytes));
        }
    }
    let tmp = cache.join(format!("{hash}.basalt.tmp"));
    write_sparse(&tmp, remote.size, &parts)?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("{}: {e}", path.display()))?;
    std::fs::write(&done, b"").map_err(|e| format!("{}: {e}", done.display()))?;
    Ok(path)
}

/// A file of `size` bytes that holds `parts` at their offsets and holes everywhere else.
fn write_sparse(path: &Path, size: u64, parts: &[(u64, Vec<u8>)]) -> Result<(), String> {
    use std::io::{Seek, SeekFrom, Write};
    let err = |e: std::io::Error| format!("{}: {e}", path.display());
    let mut f = std::fs::File::create(path).map_err(err)?;
    f.set_len(size).map_err(err)?;
    for (at, bytes) in parts {
        f.seek(SeekFrom::Start(*at)).map_err(err)?;
        f.write_all(bytes).map_err(err)?;
    }
    f.sync_all().map_err(err)
}

/// The engine's flags for an entry's keys that change the plan.
pub fn flags(entry: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for k in FLAGS {
        let v = match &entry[*k] {
            Value::String(s) if !s.is_empty() => s.clone(),
            Value::Number(n) => n.to_string(),
            _ => continue,
        };
        out.push(format!("--{k}"));
        out.push(v);
    }
    out
}

/// The answer the app reads from the engine's plan: the memory section and the cards it names, the engine's error for
/// the cards asked, or `update` when this engine's plan has no memory section. A refusal of the cards (an error) comes
/// with no memory section and is the error.
pub fn answer(plan: &Value) -> Value {
    if plan.get("memory").is_none() && plan["error"].as_str().unwrap_or("").is_empty() {
        return json!({"update": UPDATE});
    }
    json!({
        "memory": plan["memory"],
        "reason": plan["memory_reason"],
        "cards": plan["cards"],
        "error": plan["error"],
        "kv": plan["kv"],
        "max_context": plan["max_context"],
    })
}

/// An entry that names no context (a model with no recommended setup) is planned at the longest context that keeps the
/// model on the cards with its KV format, or when none does at the longest that starts: the context its row then shows,
/// not the engine's short default. The entry with that context, or None when it names one or nothing starts.
pub fn at_longest(entry: &Value, answer: &Value) -> Option<Value> {
    if !entry["max-context"].is_null() {
        return None;
    }
    let m = &answer["memory"];
    let kv = m["kv"].as_str()?;
    let longest = &m["largest_context"][kv];
    let ctx = [&longest["fits"], &longest["starts"]].into_iter().find_map(|n| n.as_u64().filter(|&n| n > 0))?;
    if m["context"].as_u64() == Some(ctx) {
        return None;
    }
    let mut e = if entry.is_object() { entry.clone() } else { json!({}) };
    e["max-context"] = json!(ctx);
    Some(e)
}

/// Answers by key, each with when it came.
type Kept<T> = Mutex<HashMap<String, (Instant, T)>>;

/// Who waits for a plan: a person, with a dialog open on it, or the Models list planning its rows in the background.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Urgency {
    Now,
    Background,
}

/// The cards, one plan at a time: each plan opens a context on every card it plans. A plan someone waits for takes the
/// next turn, ahead of the list's.
#[derive(Default)]
pub struct Gate {
    state: Mutex<Waiting>,
}

#[derive(Default)]
struct Waiting {
    busy: bool,
    now: std::collections::VecDeque<tokio::sync::oneshot::Sender<Turn>>,
    later: std::collections::VecDeque<tokio::sync::oneshot::Sender<Turn>>,
}

/// The cards are this plan's until it is dropped; the next waiter, the urgent first, gets them then.
pub struct Turn(&'static Gate);

impl Gate {
    pub async fn turn(&'static self, u: Urgency) -> Turn {
        let rx = {
            let mut w = self.state.lock().unwrap();
            if !w.busy {
                w.busy = true;
                return Turn(self);
            }
            let (tx, rx) = tokio::sync::oneshot::channel();
            if u == Urgency::Now {
                w.now.push_back(tx)
            } else {
                w.later.push_back(tx)
            }
            rx
        };
        // a waiter's sender is only dropped once its turn is sent
        rx.await.expect("the gate sends each waiter its turn")
    }

    fn pass(&'static self) {
        loop {
            let tx = {
                let mut w = self.state.lock().unwrap();
                match w.now.pop_front().or_else(|| w.later.pop_front()) {
                    Some(tx) => tx,
                    None => {
                        w.busy = false;
                        return;
                    }
                }
            };
            // a waiter that gave up (its request ended) is skipped
            match tx.send(Turn(self)) {
                Ok(()) => return,
                Err(t) => std::mem::forget(t),
            }
        }
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        self.0.pass()
    }
}

fn gate() -> &'static Gate {
    static G: OnceLock<Gate> = OnceLock::new();
    G.get_or_init(Gate::default)
}

/// How far a card's free memory may move before a kept plan of it is made again.
pub const BUCKET_MIB: u64 = 1024;
/// Plans kept at most; the oldest goes first.
const KEEP: usize = 512;

/// The cards as a plan sees them: each card's (nvidia-smi number, MiB) free, the running engine's memory counted free,
/// and that memory, which the plan is told to count (`--plan-reclaim-mib`): a start replaces the running engine.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cards {
    pub free: Vec<(u32, u64)>,
    pub reclaim: Vec<(u32, u64)>,
    /// The engine runs: a plan then names the memory it counts free.
    pub engine: bool,
}

impl Cards {
    /// From a hardware sample; the engine's memory only while it runs.
    pub fn of(hw: Option<&crate::sample::Hardware>, engine_runs: bool) -> Cards {
        let gpus = hw.map(|h| h.gpus.as_slice()).unwrap_or_default();
        let held = |g: &crate::sample::GpuNow| if engine_runs { g.engine_mib.unwrap_or(0) } else { 0 };
        Cards {
            free: gpus
                .iter()
                .map(|g| (g.index, (g.vram_mib.saturating_sub(g.used_mib) + held(g)).min(g.vram_mib)))
                .collect(),
            reclaim: gpus.iter().filter(|g| held(g) > 0).map(|g| (g.index, held(g))).collect(),
            engine: engine_runs,
        }
    }

    /// `--plan-reclaim-mib`'s value; None when the engine holds nothing.
    pub fn reclaim_flag(&self) -> Option<String> {
        (!self.reclaim.is_empty())
            .then(|| self.reclaim.iter().map(|(i, m)| format!("{i}:{m}")).collect::<Vec<_>>().join(","))
    }

    /// The same cards, none of them more than a bucket freer or fuller.
    pub fn close_to(&self, other: &Cards) -> bool {
        self.free.len() == other.free.len()
            && self.free.iter().zip(&other.free).all(|(a, b)| a.0 == b.0 && a.1.abs_diff(b.1) < BUCKET_MIB)
    }
}

/// A file as the cache tells its versions apart: its path, size and modification time.
fn stamp(p: &Path) -> String {
    let m = std::fs::metadata(p).ok();
    let t = m.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
    format!("{}:{}:{}", p.display(), m.map_or(0, |m| m.len()), t.map_or(0, |t| t.as_nanos()))
}

/// The key of a plan: the engine build, the pack and the flags. A switched engine, a pack downloaded (the stub gives
/// way to it) or deleted, or other flags make another key.
pub fn key(bin: &Path, pack: &Path, args: &[String]) -> String {
    format!("{}\u{0}{}\u{0}{}", stamp(bin), stamp(pack), args.join(" "))
}

/// Plans by key, each with the cards it was made on, kept for the Manager's life.
#[derive(Default)]
pub struct Plans(Mutex<HashMap<String, (Instant, Cards, Value)>>);

impl Plans {
    /// The plan kept for `key`, while the cards are close to the ones it was made on.
    pub fn get(&self, key: &str, cards: &Cards) -> Option<Value> {
        self.0.lock().unwrap().get(key).filter(|(_, c, _)| c.close_to(cards)).map(|(_, _, v)| v.clone())
    }

    pub fn put(&self, key: String, cards: Cards, v: Value) {
        let mut m = self.0.lock().unwrap();
        if m.len() >= KEEP && !m.contains_key(&key) {
            if let Some(old) = m.iter().min_by_key(|(_, (t, _, _))| *t).map(|(k, _)| k.clone()) {
                m.remove(&old);
            }
        }
        m.insert(key, (Instant::now(), cards, v));
    }
}

fn plans() -> &'static Plans {
    static P: OnceLock<Plans> = OnceLock::new();
    P.get_or_init(Plans::default)
}

/// The plan of `pack` with `entry`'s flags by the engine at `bin` on `cards`, kept while those stay as they are. One
/// plan runs at a time (`gate`), the one someone waits for first; the running engine's memory counts as free.
/// `fresh` reads the cards again once the turn comes: the engine's memory then, with no other plan running.
pub async fn plan<F, Fut>(
    bin: &Path,
    libs: Option<&Path>,
    pack: &Path,
    entry: &Value,
    cards: &Cards,
    urgency: Urgency,
    fresh: F,
) -> Result<Value, String>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Cards>,
{
    let args = flags(entry);
    // the same cards with the engine running or not: the plan's figures are the same, and it names what it counts
    let key = |c: &Cards| format!("{}\u{0}{}", key(bin, pack, &args), if c.engine { "engine" } else { "" });
    if let Some(v) = plans().get(&key(cards), cards) {
        return Ok(v);
    }
    let _turn = gate().turn(urgency).await;
    let cards = fresh().await;
    let key = key(&cards);
    if let Some(v) = plans().get(&key, &cards) {
        return Ok(v);
    }
    let reclaim = cards.reclaim_flag();
    let mut cmd = tokio::process::Command::new(bin);
    cmd.arg("--model").arg(pack).arg("--serve").args(&args);
    if let Some(r) = &reclaim {
        cmd.arg("--plan-reclaim-mib").arg(r);
    }
    cmd.arg("--gpu-plan").kill_on_drop(true);
    if let Some(dir) = bin.parent().and_then(Path::parent) {
        cmd.current_dir(dir);
    }
    if let Some(l) = libs {
        let (var, value) = crate::engine::cuda::env(l);
        cmd.env(var, value);
    }
    let out = tokio::time::timeout(Duration::from_secs(120), cmd.output())
        .await
        .map_err(|_| "the engine's plan took longer than two minutes".to_string())?
        .map_err(|e| format!("{}: {e}", bin.display()))?;
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().rev().find(|l| l.trim_start().starts_with('{')).unwrap_or("");
    let v = match serde_json::from_str::<Value>(line) {
        Ok(plan) => answer(&plan),
        Err(_) => {
            let err = String::from_utf8_lossy(&out.stderr);
            // an engine from before --plan-reclaim-mib plans nothing while the engine runs
            if err.contains("unknown argument: --plan-reclaim-mib") {
                json!({"update": UPDATE})
            } else {
                let said = err.lines().rev().find(|l| l.contains("error")).unwrap_or("no plan").trim().to_string();
                return Err(format!("the engine gave no plan: {said}"));
            }
        }
    };
    plans().put(key, cards, v.clone());
    Ok(v)
}

/// Whether the engine is up: while it starts, its memory counts as taken.
fn engine_runs(app: &App) -> bool {
    app.sup.status().state == crate::server::State::Running
}

/// The cards now, from the last hardware sample.
fn cards_now(app: &App) -> Cards {
    Cards::of(app.hardware.last().as_ref(), engine_runs(app))
}

/// The cards read again: a new sample while the engine runs (its memory as it is now), else the last one.
async fn cards_fresh(app: Arc<App>) -> Cards {
    if !engine_runs(&app) {
        return cards_now(&app);
    }
    let a = app.clone();
    let hw = tokio::task::spawn_blocking(move || {
        let models = models::writable_dir(&a.settings.read().unwrap().model_dirs).map(|d| d.path.clone());
        a.hardware.sample(&a.paths.engines(), a.sup.status().pid, models.as_deref())
    })
    .await;
    match hw {
        Ok(hw) => Cards::of(Some(&hw), engine_runs(&app)),
        Err(_) => cards_now(&app),
    }
}

/// What a catalog model's pack is planned from: the pack on this server when it is here, else its stub.
async fn pack_of(app: &App, id: &str) -> Result<(PathBuf, &'static str), String> {
    let cat = crate::api::catalog(app).await;
    let dirs = app.settings.read().unwrap().model_dirs.clone();
    let mut local = models::local_found(&dirs, &cat);
    let config = app.paths.config();
    let text = std::fs::read_to_string(&config).unwrap_or_default();
    models::add_configured(&text, config.parent().unwrap_or(&app.paths.root), &cat, &mut local);
    if let Some(l) = local.into_iter().find(|l| l.model.as_deref() == Some(id)) {
        return Ok((l.path, "here"));
    }
    let m = cat["models"].as_array().into_iter().flatten().find(|m| m["id"] == id).ok_or(format!("no model {id}"))?;
    let repo = m["pack"].as_str().and_then(models::repo_of).ok_or(format!("{id} has no published pack"))?;
    let remote = remote_file(&app.http, &repo, id).await?;
    let url = format!("https://huggingface.co/{repo}/resolve/{}/{}", remote.revision, remote.file);
    Ok((stub(&app.http, &url, &remote, &app.paths.fit_cache()).await?, "stub"))
}

/// The file Get downloads for `id`, its listing kept for ten minutes.
async fn remote_file(http: &reqwest::Client, repo: &str, id: &str) -> Result<RemoteFile, String> {
    static LIST: OnceLock<Kept<Vec<RemoteFile>>> = OnceLock::new();
    let list = LIST.get_or_init(Default::default);
    let kept =
        list.lock().unwrap().get(repo).filter(|(t, _)| t.elapsed() < Duration::from_secs(600)).map(|(_, f)| f.clone());
    let files = match kept {
        Some(f) => f,
        None => {
            let f = models::remote_files(http, repo).await?;
            list.lock().unwrap().insert(repo.to_string(), (Instant::now(), f.clone()));
            f
        }
    };
    models::pick_file(&files, id).ok_or(format!("{repo} has no pack"))
}

#[derive(serde::Deserialize)]
pub struct Ask {
    /// The catalog id.
    model: String,
    /// The model entry to plan; the recommended setup's when absent.
    entry: Option<Value>,
    /// The Models list's plan of a row: it waits behind the plans someone has a dialog open on.
    #[serde(default)]
    background: bool,
}

/// `POST /m/v1/models/fit`: the engine's plan of the model with the entry, on this server's cards.
pub async fn route(State(app): State<Arc<App>>, Json(b): Json<Ask>) -> Result<Json<Value>, ApiError> {
    let fail = |e: String| ApiError(StatusCode::BAD_GATEWAY, e);
    let (_, dir) =
        install::active(&app.paths).ok_or(ApiError(StatusCode::BAD_REQUEST, "no engine installed yet".into()))?;
    // the entry asked, else the recommended setup's, else none: planned at the longest context that starts
    let (entry, setup) = match b.entry {
        Some(e) => (e, false),
        None => {
            let setups = crate::api::recommend_for(&app, &crate::api::probe().await).await;
            match setups.into_iter().find(|s| s.model == b.model) {
                Some(s) => (s.entry, true),
                None => (json!({}), false),
            }
        }
    };
    let (pack, from) = pack_of(&app, &b.model).await.map_err(fail)?;
    let libs = crate::engine::cuda::ready(&app.paths);
    let bin = crate::engine::source::engine_binary(&dir);
    let urgency = if b.background { Urgency::Background } else { Urgency::Now };
    let cards = cards_now(&app);
    let fresh = || cards_fresh(app.clone());
    let mut entry = entry;
    let mut v = plan(&bin, libs.as_deref(), &pack, &entry, &cards, urgency, fresh).await.map_err(fail)?;
    if let Some(longer) = at_longest(&entry, &v) {
        entry = longer;
        let fresh = || cards_fresh(app.clone());
        v = plan(&bin, libs.as_deref(), &pack, &entry, &cards, urgency, fresh).await.map_err(fail)?;
    }
    v["entry"] = entry;
    v["setup"] = json!(setup);
    v["from"] = json!(from);
    Ok(Json(v))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pack of `size` bytes with these sections, each `(name, offset, bytes)` holding `fill` bytes of its first letter.
    pub(crate) fn pack(secs: &[(&str, u64, u64)], size: u64) -> Vec<u8> {
        let mut f = vec![0u8; size as usize];
        f[..8].copy_from_slice(MAGIC);
        f[8..12].copy_from_slice(&2u32.to_le_bytes());
        f[12..16].copy_from_slice(&(secs.len() as u32).to_le_bytes());
        for (i, (name, off, n)) in secs.iter().enumerate() {
            let body = vec![name.as_bytes()[0]; *n as usize];
            f[*off as usize..(*off + *n) as usize].copy_from_slice(&body);
            let e = 64 + i * ENTRY;
            f[e..e + name.len()].copy_from_slice(name.as_bytes());
            f[e + 64..e + 72].copy_from_slice(&off.to_le_bytes());
            f[e + 72..e + 80].copy_from_slice(&n.to_le_bytes());
            f[e + 80..e + 112].copy_from_slice(&Sha256::digest(&body));
        }
        f
    }

    use axum::http::HeaderMap;
    use axum::response::IntoResponse;

    /// Serves `body` with Range; each ranged request's `(start, end)` goes to `asked`. `tamper` flips a byte at that offset.
    async fn serve(body: Vec<u8>, asked: Arc<Mutex<Vec<(u64, u64)>>>, tamper: Option<usize>) -> String {
        let body = Arc::new(body);
        let app = axum::Router::new().route(
            "/p",
            axum::routing::get(move |h: HeaderMap| {
                let (body, asked) = (body.clone(), asked.clone());
                async move {
                    let spec = h.get("range").and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("bytes="));
                    let Some((a, b)) = spec.and_then(|v| v.split_once('-')) else {
                        return (StatusCode::OK, body.to_vec()).into_response();
                    };
                    let (a, b): (usize, usize) = (a.parse().unwrap(), b.parse().unwrap());
                    asked.lock().unwrap().push((a as u64, b as u64 + 1));
                    let mut slice = body[a..=b].to_vec();
                    if let Some(t) = tamper.filter(|t| (a..=b).contains(t)) {
                        slice[t - a] ^= 1;
                    }
                    let cr = format!("bytes {a}-{b}/{}", body.len());
                    (StatusCode::PARTIAL_CONTENT, [("content-range", cr)], slice).into_response()
                }
            }),
        );
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        format!("http://{addr}/p")
    }

    const SIZE: u64 = 8 << 20;
    fn secs() -> Vec<(&'static str, u64, u64)> {
        vec![
            ("tokenizer/vocab.json", 2 << 20, 3000),
            ("dense", 3 << 20, 1 << 20),
            ("dense.index", 4 << 20, 500),
            ("experts", 5 << 20, 2 << 20),
            ("experts.layout", 7 << 20, 100),
            ("meta", (7 << 20) + 65536, 4000),
        ]
    }
    fn remote(body: &[u8]) -> RemoteFile {
        RemoteFile {
            file: "Q-NVFP4.basalt".into(),
            size: body.len() as u64,
            sha256: hex::encode(Sha256::digest(body)),
            revision: "r".into(),
        }
    }

    #[tokio::test]
    async fn a_stub_holds_the_planned_sections_and_holes_for_the_weights_and_is_made_once() {
        // APFS can allocate all of a small file on the first few writes. Leave a
        // realistic gap between the experts and their layout, even on a Mac.
        let mut sections = secs();
        let gap = 32 << 20;
        for (name, at, len) in &mut sections {
            match *name {
                "experts" => *len += gap,
                "experts.layout" | "meta" => *at += gap,
                _ => {}
            }
        }
        let size = SIZE + gap;
        let body = pack(&sections, size);
        let asked = Arc::new(Mutex::new(Vec::new()));
        let url = serve(body.clone(), asked.clone(), None).await;
        let cache = tempfile::tempdir().unwrap();
        let path = stub(&fetch::client(), &url, &remote(&body), cache.path()).await.unwrap();
        assert!(path.starts_with(cache.path()));
        let got = std::fs::read(&path).unwrap();
        assert_eq!(got.len() as u64, size, "the stub has the pack's size");
        let mut want = vec![(0u64, 65536u64)];
        for (name, off, n) in sections {
            let (a, b) = (off as usize, (off + n) as usize);
            if name == "dense" || name == "experts" {
                assert!(got[a..b].iter().all(|&x| x == 0), "{name} is a hole");
            } else {
                assert_eq!(got[a..b], body[a..b], "{name} is the pack's bytes");
                want.push((off, off + n));
            }
        }
        assert_eq!(*asked.lock().unwrap(), want, "only the header and the planned sections are fetched");
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            assert!(std::fs::metadata(&path).unwrap().blocks() * 512 < size / 2, "the weights take no disk");
        }
        // asked again: the stub is there, nothing is fetched
        let again = stub(&fetch::client(), &url, &remote(&body), cache.path()).await.unwrap();
        assert_eq!(again, path);
        assert_eq!(asked.lock().unwrap().len(), want.len());
    }

    #[tokio::test]
    async fn a_section_that_does_not_match_its_hash_leaves_no_stub() {
        let body = pack(&secs(), SIZE);
        let meta = secs().iter().find(|s| s.0 == "meta").unwrap().1 as usize;
        let url = serve(body.clone(), Arc::new(Mutex::new(Vec::new())), Some(meta + 7)).await;
        let cache = tempfile::tempdir().unwrap();
        let e = stub(&fetch::client(), &url, &remote(&body), cache.path()).await.unwrap_err();
        assert!(e.contains("meta does not match its hash"), "{e}");
        assert_eq!(std::fs::read_dir(cache.path()).unwrap().count(), 0, "nothing is kept");
    }

    #[tokio::test]
    async fn a_server_without_ranges_is_refused() {
        let app = axum::Router::new().route("/p", axum::routing::get(|| async { vec![0u8; 100] }));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        let e = fetch::range(&fetch::client(), &format!("http://{addr}/p"), 0, 16).await.unwrap_err();
        assert!(e.contains("HTTP 200 OK for a range"), "{e}");
    }

    /// A GGUF head: one string key-value and one tensor of `dims` dimensions.
    fn gguf(dims: u32) -> Vec<u8> {
        let mut g = b"GGUF".to_vec();
        g.extend(3u32.to_le_bytes());
        g.extend(1u64.to_le_bytes());
        g.extend(1u64.to_le_bytes());
        g.extend(1u64.to_le_bytes());
        g.push(b'a');
        g.extend(8u32.to_le_bytes());
        g.extend(2u64.to_le_bytes());
        g.extend(b"bc");
        g.extend(1u64.to_le_bytes());
        g.push(b't');
        g.extend(dims.to_le_bytes());
        for _ in 0..dims {
            g.extend(4u64.to_le_bytes());
        }
        g.extend(0u32.to_le_bytes());
        g.extend(0u64.to_le_bytes());
        g
    }

    #[test]
    fn a_model_with_no_context_is_planned_at_the_one_its_row_shows() {
        // nothing fits on the cards: the longest context that starts
        let short = json!({"memory": {"kv": "fp8", "context": 8192, "verdict": "ram",
                           "largest_context": {"fp8": {"starts": 1048576, "fits": 0}, "fp16": {"starts": 524288, "fits": 0}}}});
        let e = at_longest(&json!({"gpu": "0"}), &short).unwrap();
        assert_eq!(e, json!({"gpu": "0", "max-context": 1048576}), "the row's context, with the plan's KV");
        assert_eq!(flags(&e), ["--gpu", "0", "--max-context", "1048576"]);
        assert_eq!(at_longest(&json!({}), &short).unwrap()["max-context"], 1048576);
        // a context that keeps the model on the cards: that one, not the longer one that puts experts in RAM
        let fits = json!({"memory": {"kv": "fp16", "context": 8192, "verdict": "fits",
                          "largest_context": {"fp16": {"starts": 722944, "fits": 325632}, "fp8": {"starts": 1048576, "fits": 589824}}}});
        assert_eq!(at_longest(&json!({}), &fits).unwrap()["max-context"], 325632, "the plan's KV format's");
        // the plan at that context: the row's words and the planned context are one number
        let at = json!({"memory": {"kv": "fp8", "context": 1048576, "largest_context": {"fp8": {"starts": 1048576, "fits": 0}}}});
        assert_eq!(at_longest(&e, &at), None, "a context named is kept");
        assert_eq!(at_longest(&json!({}), &at), None, "planned there already");
        let at_fit = json!({"memory": {"kv": "fp16", "context": 325632, "largest_context": {"fp16": {"starts": 722944, "fits": 325632}}}});
        assert_eq!(at_longest(&json!({}), &at_fit), None, "planned where it fits already");
        assert_eq!(at_longest(&json!({"max-context": 65536}), &short), None, "a recommended setup's context is kept");
        let none =
            json!({"memory": {"kv": "fp8", "context": 8192, "largest_context": {"fp8": {"starts": 0, "fits": 0}}}});
        assert_eq!(at_longest(&json!({}), &none), None, "nothing starts: the plan says why");
        assert_eq!(at_longest(&json!({}), &json!({"update": UPDATE})), None);
    }

    #[test]
    fn measures_a_gguf_head_and_waits_for_all_of_it() {
        let g = gguf(2);
        assert_eq!(gguf_head_len(&g), Some(g.len()));
        let mut more = g.clone();
        more.extend([7u8; 100]);
        assert_eq!(gguf_head_len(&more), Some(g.len()), "the tensor data is not the head");
        assert_eq!(gguf_head_len(&g[..g.len() - 1]), None, "a cut tensor list");
        assert_eq!(gguf_head_len(b"GGUX"), None);
    }

    #[tokio::test]
    async fn a_stub_holds_a_drafters_gguf_head_and_not_its_weights() {
        let mut secs = secs();
        secs.push(("dspark/gguf", 6 << 20, 1 << 20));
        let mut body = pack(&secs, SIZE);
        let g = gguf(3);
        body[6 << 20..(6 << 20) + g.len()].copy_from_slice(&g);
        let url = serve(body.clone(), Arc::new(Mutex::new(Vec::new())), None).await;
        let cache = tempfile::tempdir().unwrap();
        let path = stub(&fetch::client(), &url, &remote(&body), cache.path()).await.unwrap();
        let got = std::fs::read(&path).unwrap();
        let at = 6usize << 20;
        assert_eq!(got[at..at + g.len()], g[..], "the head is the pack's bytes");
        assert!(got[at + g.len()..at + (1 << 20)].iter().all(|&x| x == 0), "the weights are a hole");
    }

    #[test]
    fn reads_a_header_and_picks_the_sections_the_plan_reads() {
        let f = pack(&[("tokenizer/vocab.json", 65536, 10), ("dense", 131072, 64), ("meta", 196608, 20)], 262144);
        let s = sections(&f[..65536]).unwrap();
        assert_eq!(s.len(), 3);
        assert_eq!((s[1].name.as_str(), s[1].offset, s[1].bytes), ("dense", 131072, 64));
        assert_eq!(s[2].sha256, hex::encode(Sha256::digest(vec![b'm'; 20])));
        let names: Vec<&str> = s.iter().filter(|x| planned(x)).map(|x| x.name.as_str()).collect();
        assert_eq!(names, ["tokenizer/vocab.json", "meta"]);
        assert!(sections(b"GGUF....").is_err());
        let mut bad = f[..65536].to_vec();
        bad[12..16].copy_from_slice(&10_000u32.to_le_bytes());
        assert!(sections(&bad).is_err(), "more sections than the header holds");
    }

    #[test]
    fn turns_an_entry_into_the_engines_flags() {
        let e = json!({"alias": "q", "model": "/m/q.basalt", "gpu": "0,1", "gpu-mode": "peer", "kv": "int8",
                       "max-context": 262144, "vision": 1, "ple-io": "ram", "kv-pool": "full", "gpu-share": ""});
        assert_eq!(
            flags(&e),
            [
                "--gpu",
                "0,1",
                "--gpu-mode",
                "peer",
                "--kv",
                "int8",
                "--kv-pool",
                "full",
                "--max-context",
                "262144",
                "--ple-io",
                "ram"
            ]
        );
        assert!(flags(&json!({})).is_empty());
    }

    #[tokio::test]
    async fn a_plan_someone_waits_for_goes_before_the_lists() {
        let g: &'static Gate = Box::leak(Box::default());
        let first = g.turn(Urgency::Background).await;
        let order = Arc::new(Mutex::new(Vec::new()));
        let wait = |name: &'static str, u: Urgency| {
            let order = order.clone();
            tokio::spawn(async move {
                let _t = g.turn(u).await;
                order.lock().unwrap().push(name);
                tokio::time::sleep(Duration::from_millis(5)).await;
            })
        };
        let a = wait("list a", Urgency::Background);
        tokio::time::sleep(Duration::from_millis(10)).await;
        let b = wait("list b", Urgency::Background);
        tokio::time::sleep(Duration::from_millis(10)).await;
        // a request that ends before its turn comes is skipped
        let gone = tokio::spawn(async move { g.turn(Urgency::Now).await });
        tokio::time::sleep(Duration::from_millis(10)).await;
        gone.abort();
        let dialog = wait("dialog", Urgency::Now);
        tokio::time::sleep(Duration::from_millis(10)).await;
        assert!(order.lock().unwrap().is_empty(), "one plan at a time");
        drop(first);
        for t in [a, b, dialog] {
            t.await.unwrap();
        }
        assert_eq!(*order.lock().unwrap(), ["dialog", "list a", "list b"]);
        let _again =
            tokio::time::timeout(Duration::from_secs(1), g.turn(Urgency::Background)).await.expect("the gate is free");
    }

    fn gpu(index: u32, vram: u64, used: u64, engine: Option<u64>) -> crate::sample::GpuNow {
        crate::sample::GpuNow {
            index,
            name: "RTX".into(),
            vram_mib: vram,
            used_mib: used,
            util: None,
            power_w: None,
            temp_c: None,
            engine_mib: engine,
        }
    }

    fn hw(gpus: Vec<crate::sample::GpuNow>) -> crate::sample::Hardware {
        crate::sample::Hardware {
            gpus,
            cpu: String::new(),
            cores: 1,
            cpu_load: 0.0,
            ram_total_mib: 0,
            ram_used_mib: 0,
            engine_ram_mib: None,
            disk: None,
            problems: vec![],
        }
    }

    #[test]
    fn the_running_engines_memory_counts_as_free_and_is_passed_to_the_plan() {
        let running = hw(vec![gpu(0, 32607, 22000, Some(21504)), gpu(1, 16311, 3500, Some(3100))]);
        let c = Cards::of(Some(&running), true);
        assert_eq!(c.free, [(0, 32111), (1, 15911)]);
        assert_eq!(c.reclaim_flag().as_deref(), Some("0:21504,1:3100"));
        // stopped: the same cards free, nothing to reclaim; a sample from before the stop counts nothing either
        let stopped = hw(vec![gpu(0, 32607, 500, None), gpu(1, 16311, 400, None)]);
        let s = Cards::of(Some(&stopped), false);
        assert_eq!(s.reclaim_flag(), None);
        assert!(s.close_to(&c), "the engine starting or stopping does not change the plan");
        assert_eq!(Cards::of(Some(&running), false).reclaim_flag(), None);
        // another program taking more than a bucket does
        let other = hw(vec![gpu(0, 32607, 500 + BUCKET_MIB, None), gpu(1, 16311, 400, None)]);
        assert!(!Cards::of(Some(&other), false).close_to(&s));
        let little = hw(vec![gpu(0, 32607, 500 + BUCKET_MIB / 2, None), gpu(1, 16311, 400, None)]);
        assert!(Cards::of(Some(&little), false).close_to(&s));
        // another set of cards
        assert!(!Cards::of(Some(&hw(vec![gpu(0, 32607, 500, None)])), false).close_to(&s));
        assert_eq!(Cards::of(None, false), Cards::default());
    }

    #[test]
    fn a_plan_is_kept_until_the_engine_the_pack_or_the_cards_change() {
        let d = tempfile::tempdir().unwrap();
        let (bin, other_bin, pack) =
            (d.path().join("v1/basalt"), d.path().join("v2/basalt"), d.path().join("q.basalt"));
        for f in [&bin, &other_bin, &pack] {
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, b"x").unwrap();
        }
        let args = vec!["--kv".to_string(), "int8".to_string()];
        let k = key(&bin, &pack, &args);
        let cards = Cards { free: vec![(0, 30000)], ..Default::default() };
        let p = Plans::default();
        p.put(k.clone(), cards.clone(), json!({"memory": 1}));
        assert_eq!(p.get(&k, &cards), Some(json!({"memory": 1})));
        assert_eq!(p.get(&key(&bin, &pack, &args), &cards), Some(json!({"memory": 1})), "the same inputs");
        assert!(
            p.get(&k, &Cards { free: vec![(0, 30000 - BUCKET_MIB)], ..Default::default() }).is_none(),
            "the cards moved"
        );
        assert_ne!(key(&other_bin, &pack, &args), k, "another engine version");
        assert_ne!(key(&bin, &pack, &["--kv".into(), "fp16".into()]), k, "other flags");
        // the pack downloaded over (another size), or deleted
        std::fs::write(&pack, b"xyz").unwrap();
        assert_ne!(key(&bin, &pack, &args), k);
        let now = key(&bin, &pack, &args);
        std::fs::remove_file(&pack).unwrap();
        assert_ne!(key(&bin, &pack, &args), now);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn plans_once_per_inputs_and_tells_the_engine_what_it_reclaims() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let (bin, pack, log) = (d.path().join("bin/basalt"), d.path().join("q.basalt"), d.path().join("args"));
        std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
        std::fs::write(&pack, b"").unwrap();
        let script = format!(
            "#!/bin/sh\necho \"$*\" >> {}\necho '{{\"memory\": {{\"verdict\": \"fits\"}}, \"error\": \"\"}}'\n",
            log.display()
        );
        std::fs::write(&bin, script).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let entry = json!({"kv": "int8"});
        let stopped = Cards { free: vec![(0, 30000)], ..Default::default() };
        let running = Cards { free: vec![(0, 30100)], reclaim: vec![(0, 21504)], engine: true };
        let a = plan(&bin, None, &pack, &entry, &running, Urgency::Now, || async { running.clone() }).await.unwrap();
        assert_eq!(a["memory"]["verdict"], "fits");
        // asked again with the engine's memory moved a little: kept
        let more = Cards { free: vec![(0, 30200)], reclaim: vec![(0, 21600)], engine: true };
        plan(&bin, None, &pack, &entry, &more, Urgency::Background, || async { more.clone() }).await.unwrap();
        let runs = std::fs::read_to_string(&log).unwrap();
        assert_eq!(
            runs.lines().collect::<Vec<_>>(),
            ["--model ".to_string()
                + &pack.display().to_string()
                + " --serve --kv int8 --plan-reclaim-mib 0:21504 --gpu-plan"]
        );
        // stopped: planned once more, without the flag, then kept too
        for _ in 0..2 {
            plan(&bin, None, &pack, &entry, &stopped, Urgency::Background, || async { stopped.clone() }).await.unwrap();
        }
        let runs = std::fs::read_to_string(&log).unwrap();
        assert_eq!(runs.lines().count(), 2, "{runs}");
        assert!(runs.lines().nth(1).unwrap().ends_with("--serve --kv int8 --gpu-plan"), "{runs}");
    }

    #[test]
    fn an_engine_without_the_memory_section_asks_for_an_update() {
        assert_eq!(answer(&json!({"cards": [], "error": ""}))["update"], UPDATE);
        // a refusal of the cards has no memory section either: it is the engine's error, not an update
        let no = answer(&json!({"cards": [], "error": "gpu-mode peer: X takes at most 4 cards; gpu names 8"}));
        assert!(no.get("update").is_none() && no["memory"].is_null());
        assert_eq!(no["error"], "gpu-mode peer: X takes at most 4 cards; gpu names 8");
        let a =
            answer(&json!({"memory": null, "memory_reason": "split", "cards": [{"name": "RTX 5090"}], "error": ""}));
        assert!(a["memory"].is_null() && a["reason"] == "split" && a.get("update").is_none());
    }
}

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
use basalt_common::{context, fetch};

/// A `.basalt` pack's header: the magic, the section count at byte 12, then a 128-byte entry per section.
pub const HEADER: u64 = 65536;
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
/// The engine stopped, started or was replaced during a plan: no figure of the answer holds.
const CHANGED: &str = "The engine changed while measuring. Refresh the preview.";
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

/// The sections the engine's plan reads: the metadata, both dense indexes, the experts layout and the tokenizer.
pub fn planned(s: &Section) -> bool {
    matches!(s.name.as_str(), "meta" | "dense.index" | "mtp/dense.index" | "experts.layout")
        || s.name.starts_with("tokenizer/")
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
    let done = cache.join(format!("{hash}.ready3")); // Includes GGUF heads and the MTP dense index.
    if done.exists() && reusable_stub(&path, remote.size) {
        return Ok(path);
    }
    std::fs::create_dir_all(cache).map_err(|e| format!("{}: {e}", cache.display()))?;
    let head = fetch::range(http, url, 0, HEADER.min(remote.size)).await?;
    let entries = sections(&head)?;
    let mut parts = vec![(0u64, head)];
    // Fetch independent sections concurrently. Keep writes ordered and verify before publishing.
    use futures_util::{stream, StreamExt, TryStreamExt};
    let ranges = entries.into_iter().filter(|s| planned(s) || gguf_head(s)).map(|s| async move {
        if s.offset.checked_add(s.bytes).is_none_or(|end| end > remote.size) {
            return Err(format!("{}: section {} lies past the end of the pack", remote.file, s.name));
        }
        let bytes = if s.bytes == 0 {
            Vec::new()
        } else if planned(&s) {
            fetch::range(http, url, s.offset, s.bytes).await?
        } else {
            fetch_gguf_head(http, url, &s).await.map_err(|e| format!("{}: {e}", remote.file))?
        };
        if planned(&s) && hex::encode(Sha256::digest(&bytes)) != s.sha256 {
            return Err(format!("{}: section {} does not match its hash", remote.file, s.name));
        }
        Ok((s.offset, bytes))
    });
    parts.extend(stream::iter(ranges).buffered(3).try_collect::<Vec<_>>().await?);
    let tmp = cache.join(format!("{hash}.basalt.tmp"));
    write_sparse(&tmp, remote.size, &parts)?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("{}: {e}", path.display()))?;
    std::fs::write(&done, b"").map_err(|e| format!("{}: {e}", done.display()))?;
    Ok(path)
}

fn reusable_stub(path: &Path, size: u64) -> bool {
    let Ok(meta) = std::fs::metadata(path) else { return false };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Rebuild older fully allocated stubs on use, preserving them until replacement succeeds.
        const FILE_ATTRIBUTE_SPARSE_FILE: u32 = 0x200;
        if meta.file_attributes() & FILE_ATTRIBUTE_SPARSE_FILE == 0 {
            return false;
        }
    }
    meta.is_file() && meta.len() == size
}

/// A file of `size` bytes that holds `parts` at their offsets and holes everywhere else.
pub(crate) fn write_sparse(path: &Path, size: u64, parts: &[(u64, Vec<u8>)]) -> Result<(), String> {
    use std::io::{Seek, SeekFrom, Write};
    let err = |e: std::io::Error| format!("{}: {e}", path.display());
    let mut f = std::fs::File::create(path).map_err(err)?;
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::{Ioctl::FSCTL_SET_SPARSE, IO::DeviceIoControl};

        // NTFS reserves the full file on extension unless it is marked sparse first.
        let mut returned = 0;
        // SAFETY: the file owns this synchronous handle and the operation needs no buffers.
        let ok = unsafe {
            DeviceIoControl(
                f.as_raw_handle(),
                FSCTL_SET_SPARSE,
                std::ptr::null(),
                0,
                std::ptr::null_mut(),
                0,
                &mut returned,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(err(std::io::Error::last_os_error()));
        }
    }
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

/// An entry that names no context (a model with no recommended setup) is planned at the context it is added to the
/// config with, from the plan's KV format and the model's limit (`context::fitting`: the longest that stays on the
/// cards, else the longest that starts), not the engine's short default. The entry with that context, or None when it names
/// one, nothing starts, or the plan is at that context already.
pub fn at_longest(entry: &Value, answer: &Value) -> Option<Value> {
    if !entry["max-context"].is_null() {
        return None;
    }
    let m = &answer["memory"];
    let kv = m["kv"].as_str()?;
    let limit = answer["max_context"].as_u64().filter(|&n| n > 0).unwrap_or(u64::MAX);
    let ctx = context::fitting(m, kv, limit);
    if ctx == 0 || m["context"].as_u64() == Some(ctx) {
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

/// Expire plans even if the hardware stream stopped updating.
const PLAN_TTL: Duration = Duration::from_secs(600);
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
    pub pid: Option<u32>,
    devices: Vec<(String, u64)>,
    pub available_ram_mib: Option<u64>,
    pub ram_total_mib: Option<u64>,
    pub unknown: Vec<u32>,
}

impl Cards {
    /// From a hardware sample; the engine's memory only while it runs.
    pub fn of(hw: Option<&crate::sample::Hardware>, engine_runs: bool) -> Cards {
        let gpus = hw.map(|h| h.gpus.as_slice()).unwrap_or_default();
        let held = |g: &crate::sample::GpuNow| {
            g.engine_mib
                .filter(|&m| engine_runs && !g.engine_usage_unknown && m <= g.used_mib && g.used_mib <= g.vram_mib)
                .unwrap_or(0)
        };
        Cards {
            free: gpus
                .iter()
                .map(|g| (g.index, (g.vram_mib.saturating_sub(g.used_mib) + held(g)).min(g.vram_mib)))
                .collect(),
            reclaim: gpus.iter().filter(|g| held(g) > 0).map(|g| (g.index, held(g))).collect(),
            engine: engine_runs,
            pid: None,
            devices: gpus.iter().map(|g| (g.name.clone(), g.vram_mib)).collect(),
            ram_total_mib: hw.map(|h| h.ram_total_mib),
            available_ram_mib: hw.map(|h| h.ram_total_mib.saturating_sub(h.ram_used_mib)),
            unknown: gpus
                .iter()
                .filter(|g| engine_runs && (g.engine_usage_unknown || g.engine_mib.is_some_and(|m| held(g) != m)))
                .map(|g| g.index)
                .collect(),
        }
    }

    /// `--plan-reclaim-mib`'s value; None when the engine holds nothing.
    pub fn reclaim_flag(&self) -> Option<String> {
        (!self.reclaim.is_empty())
            .then(|| self.reclaim.iter().map(|(i, m)| format!("{i}:{m}")).collect::<Vec<_>>().join(","))
    }

    // Catalog checks survive any change of available RAM that leaves the RAM the plan needs on the same side of it.
    // Keep exact measurements for the editor and when a change could flip the verdict.
    fn reusable(&self, now: &Self, answer: &Value, urgency: Urgency) -> bool {
        if self == now {
            return true;
        }
        if urgency == Urgency::Now
            || self.engine != now.engine
            || self.pid != now.pid
            || self.devices != now.devices
            || self.free != now.free
            || self.unknown != now.unknown
            || self.ram_total_mib != now.ram_total_mib
            || self.reclaim != now.reclaim
        {
            return false;
        }
        let host = &answer["memory"]["host"];
        let (Some(old), Some(new), Some(needed)) =
            (self.available_ram_mib, now.available_ram_mib, host["total"].as_u64())
        else {
            return false;
        };
        let fits = |mib: u64| mib.saturating_mul(1 << 20) >= needed;
        fits(old) == fits(new)
    }

    fn check_session(&self, other: &Cards) -> Result<(), String> {
        if self.pid != other.pid || self.engine != other.engine {
            return Err(CHANGED.into());
        }
        Ok(())
    }

    // Do not credit resident RAM: shared and file-backed pages are not necessarily released.
    // Keep the engine's verdict intact for clients that need the raw startup estimate.
    fn describe_restart(&self, answer: &mut Value) {
        if self.engine && answer["memory"].is_object() {
            let mut unknown = self.unknown.clone();
            // CUDA may see devices even when nvidia-smi is unavailable or returned only some rows.
            for index in answer["cards"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| c["smi"].as_u64().and_then(|i| u32::try_from(i).ok()))
            {
                if !self.free.iter().any(|(i, _)| *i == index) && !unknown.contains(&index) {
                    unknown.push(index);
                }
            }
            answer["restart"] =
                json!({"unknown_vram":unknown,"ram_reclaimed":false,"ram_total_mib": self.ram_total_mib});
        }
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
    pub fn get(&self, key: &str, cards: &Cards, urgency: Urgency) -> Option<Value> {
        self.0
            .lock()
            .unwrap()
            .get(key)
            .filter(|(at, c, answer)| at.elapsed() < PLAN_TTL && c.reusable(cards, answer, urgency))
            .map(|(_, _, v)| v.clone())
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
/// `sample(true)` refreshes the hardware once the gate is held. After planning, only recheck the session.
pub async fn plan<F, Fut>(
    bin: &Path,
    libs: Option<&Path>,
    pack: &Path,
    entry: &Value,
    cards: &Cards,
    urgency: Urgency,
    sample: F,
) -> Result<Value, String>
where
    F: Fn(bool) -> Fut,
    Fut: std::future::Future<Output = Result<Cards, String>>,
{
    let args = flags(entry);
    // the same cards with the engine running or not: the plan's figures are the same, and it names what it counts
    let key = |c: &Cards| format!("{}\u{0}{}", key(bin, pack, &args), if c.engine { "engine" } else { "" });
    if let Some(v) = plans().get(&key(cards), cards, urgency) {
        return Ok(v);
    }
    let _turn = gate().turn(urgency).await;
    let measured = sample(true).await?;
    cards.check_session(&measured)?;
    let cards = measured;
    let key = key(&cards);
    if let Some(v) = plans().get(&key, &cards, urgency) {
        return Ok(v);
    }
    let reclaim = cards.reclaim_flag();
    let mut cmd = crate::engine::command(bin);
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
    cards.check_session(&sample(false).await?)?;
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
    let mut v = v;
    cards.describe_restart(&mut v);
    if v["memory"].is_object() {
        plans().put(key, cards, v.clone());
    }
    Ok(v)
}

/// The cards now, from the last hardware sample.
fn cards_now(app: &App) -> Cards {
    let status = app.sup.status();
    let mut cards = Cards::of(app.hardware.last().as_ref(), status.state == crate::server::State::Running);
    cards.pid = status.pid;
    cards
}

/// The cards read again: a new sample while the engine runs (its memory as it is now), else the last one.
async fn cards_fresh(app: Arc<App>, refresh: bool) -> Result<Cards, String> {
    let initial = cards_now(&app);
    if !refresh || !initial.engine {
        return Ok(initial);
    }
    let pid = initial.pid;
    let a = app.clone();
    let hw = tokio::task::spawn_blocking(move || {
        let models = models::writable_dir(&a.settings.read().unwrap().model_dirs).map(|d| d.path.clone());
        a.hardware.sample(&a.paths.engines(), pid, models.as_deref())
    })
    .await
    .map_err(|_| "Could not sample the running engine.".to_string())?;
    initial.check_session(&cards_now(&app))?;
    let mut cards = Cards::of(Some(&hw), true);
    cards.pid = pid;
    Ok(cards)
}

// Only plan files discovered on this server. Never pass an arbitrary client path to the engine.
fn local_choice(local: Vec<models::LocalPack>, id: &str, requested: Option<&Path>) -> Result<Option<PathBuf>, String> {
    let mut paths = local.into_iter().filter(|p| p.model.as_deref() == Some(id)).map(|p| p.path);
    match requested {
        Some(path) => {
            paths.find(|p| p == path).map(Some).ok_or_else(|| "Selected model file changed. Refresh Models.".into())
        }
        None => Ok(paths.next()),
    }
}

/// The pack a catalog model's version is planned from: its path (the pack on this server, else its stub), where that
/// is, its file name and its size in bytes.
struct Pack {
    path: PathBuf,
    from: &'static str,
    file: String,
    bytes: u64,
}

fn entry_of<'a>(cat: &'a Value, id: &str) -> Result<&'a Value, String> {
    cat["models"].as_array().into_iter().flatten().find(|m| m["id"] == id).ok_or(format!("no model {id}"))
}

/// The packs on this server: the models folders' and the ones the config names.
async fn local_packs(app: &App, cat: &Value) -> Vec<models::LocalPack> {
    let dirs = app.settings.read().unwrap().model_dirs.clone();
    let mut local = models::local_found(&dirs, cat);
    let config = crate::api::store(app).path;
    let text = std::fs::read_to_string(&config).unwrap_or_default();
    models::add_configured(&text, config.parent().unwrap_or(&app.paths.root), cat, &mut local);
    local
}

/// What a catalog model is planned from. `file` names one of its versions; with none named, the pack the request names,
/// else the model's first pack on this server, else the published version `preferred` names (the recommended setup's),
/// else its smallest. A pack on this server is planned in place, one that is not from its stub.
async fn pack_of(
    app: &App,
    id: &str,
    requested: Option<&Path>,
    file: Option<&str>,
    preferred: Option<&str>,
) -> Result<Pack, String> {
    let cat = crate::api::catalog(app).await;
    let local = local_packs(app, &cat).await;
    let here = |path: PathBuf| -> Result<Pack, String> {
        let bytes = std::fs::metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?.len();
        let file = path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
        Ok(Pack { path, from: "here", file, bytes })
    };
    match file {
        Some(f) => {
            if let Some(p) = local.into_iter().find(|p| p.model.as_deref() == Some(id) && p.file == f) {
                return here(p.path);
            }
        }
        None => {
            if let Some(path) = local_choice(local, id, requested)? {
                return here(path);
            }
        }
    }
    let m = entry_of(&cat, id)?;
    let repo = m["pack"].as_str().and_then(models::repo_of).ok_or(format!("{id} has no published pack"))?;
    let versions = models::versions(m, &listing(&app.http, &repo).await?);
    let named = |name: &str| versions.iter().find(|v| basalt_common::packs::local_name(&v.file) == Some(name));
    let remote = match file {
        Some(f) => named(f).ok_or(format!("{f} is not a version of {id}"))?,
        None => preferred
            .and_then(named)
            .or_else(|| versions.iter().min_by_key(|v| v.size))
            .ok_or(format!("{repo} has no pack"))?,
    };
    let url = format!("https://huggingface.co/{repo}/resolve/{}/{}", remote.revision, remote.file);
    let path = stub(&app.http, &url, remote, &app.paths.fit_cache()).await?;
    let file = basalt_common::packs::local_name(&remote.file).unwrap_or(&remote.file).to_string();
    Ok(Pack { path, from: "stub", file, bytes: remote.size })
}

/// What a pack says of its routed experts: the share a token reads (`<arch>.expert_used_count` over `<arch>.expert_count`
/// in its metadata, None when it states neither) and the bytes of its `experts` section. A stub holds both.
pub fn experts_read(path: &Path) -> (Option<f64>, Option<u64>) {
    use std::io::{Read, Seek, SeekFrom};
    let read = || -> Option<(Option<f64>, Option<u64>)> {
        let mut f = std::fs::File::open(path).ok()?;
        let mut head = Vec::new();
        f.by_ref().take(HEADER).read_to_end(&mut head).ok()?;
        let all = sections(&head).ok()?;
        let experts = all.iter().find(|s| s.name == "experts").map(|s| s.bytes);
        let meta = all.into_iter().find(|s| s.name == "meta")?;
        f.seek(SeekFrom::Start(meta.offset)).ok()?;
        let mut bytes = Vec::new();
        f.take(meta.bytes).read_to_end(&mut bytes).ok()?;
        let number = |key: &[u8]| -> Option<f64> {
            let at = bytes.windows(key.len()).position(|w| w == key)? + key.len();
            let digits: String = bytes[at..].iter().take_while(|b| b.is_ascii_digit()).map(|&b| b as char).collect();
            digits.parse().ok()
        };
        let share = number(b".expert_count\":")
            .zip(number(b".expert_used_count\":"))
            .filter(|(count, used)| *count > 0.0 && *used > 0.0)
            .map(|(count, used)| (used / count).min(1.0));
        Some((share, experts))
    };
    read().unwrap_or((None, None))
}

/// A catalog model's versions, each with its size in bytes: the published ones (the catalog's `packs`), or when the
/// listing cannot be read, the model's packs on this server.
pub async fn versions_of(app: &App, id: &str) -> Vec<(String, u64)> {
    let cat = crate::api::catalog(app).await;
    let Ok(m) = entry_of(&cat, id) else { return Vec::new() };
    let published = match m["pack"].as_str().and_then(models::repo_of) {
        Some(repo) => listing(&app.http, &repo).await.map(|files| models::versions(m, &files)).unwrap_or_default(),
        None => Vec::new(),
    };
    if !published.is_empty() {
        return published
            .into_iter()
            .map(|f| (basalt_common::packs::local_name(&f.file).unwrap_or(&f.file).to_string(), f.size))
            .collect();
    }
    local_packs(app, &cat)
        .await
        .into_iter()
        .filter(|p| p.model.as_deref() == Some(id))
        .map(|p| (p.file, p.size))
        .collect()
}

/// The engine's plan of catalog model `id`'s version `file` started with `entry` on this server's cards.
pub async fn plan_catalog(
    app: &Arc<App>,
    id: &str,
    file: &str,
    entry: &Value,
) -> Result<crate::recommend::Planned, String> {
    let (_, dir) = install::active(&app.paths).ok_or("no engine installed yet")?;
    let pack = pack_of(app, id, None, Some(file), None).await?;
    let libs = crate::engine::cuda::ready(&app.paths);
    let bin = crate::engine::source::engine_binary(&dir);
    let cards = cards_now(app);
    let fresh = |refresh| cards_fresh(app.clone(), refresh);
    let plan = plan(&bin, libs.as_deref(), &pack.path, entry, &cards, Urgency::Now, fresh).await?;
    let (active, expert_section) = experts_read(&pack.path);
    Ok(crate::recommend::Planned { plan, file: pack.file, bytes: pack.bytes, active, expert_section })
}

/// A repository's `.basalt` files, the listing kept for ten minutes.
async fn listing(http: &reqwest::Client, repo: &str) -> Result<Vec<RemoteFile>, String> {
    static LIST: OnceLock<Kept<Vec<RemoteFile>>> = OnceLock::new();
    let list = LIST.get_or_init(Default::default);
    let kept =
        list.lock().unwrap().get(repo).filter(|(t, _)| t.elapsed() < Duration::from_secs(600)).map(|(_, f)| f.clone());
    match kept {
        Some(f) => Ok(f),
        None => {
            let f = models::remote_files(http, repo).await?;
            list.lock().unwrap().insert(repo.to_string(), (Instant::now(), f.clone()));
            Ok(f)
        }
    }
}

#[derive(serde::Deserialize)]
pub struct Ask {
    /// The catalog id.
    model: String,
    /// Optional exact inventory path when multiple packs share a catalog id.
    pack: Option<PathBuf>,
    /// The version to plan: a file name of the model's `packs`, on this server or not.
    #[serde(default)]
    file: Option<String>,
    /// The model entry to plan; the recommended setup's when absent.
    entry: Option<Value>,
    /// The Models list's plan of a row: it waits behind the plans someone has a dialog open on.
    #[serde(default)]
    background: bool,
}

/// A configured entry or editor preview uses the engine default when the context is unset.
/// Only an unconfigured catalog row searches for the longest context.
fn configured(mut entry: Value) -> Value {
    if entry.is_object() && entry["max-context"].is_null() {
        entry["max-context"] = json!(8192);
    }
    entry
}

/// A check made to improve on a plan that is already verified, of `entry`. When it fails the verified plan stands: None,
/// and `log` gets the reason. Only a changed engine is still an error, as the verified plan no longer holds either.
fn optional(entry: &Value, checked: Result<Value, String>, log: &impl Fn(&str)) -> Result<Option<Value>, String> {
    match checked {
        Ok(v) => Ok(Some(v)),
        Err(e) if e == CHANGED => Err(e),
        Err(e) => {
            log(&format!("the check with {} failed, the plan before it is kept: {e}", flags(entry).join(" ")));
            Ok(None)
        }
    }
}

/// How much of a card a recommended setup leaves free beyond the engine's own reserve, so a desktop session or another
/// program holding a few hundred MiB does not tip a setup that fits on the edge into "does not fit".
const MARGIN_MIB: u64 = 384;
/// The shortest context worth offering in place of a recommended one that misses.
const FLOOR_CONTEXT: u64 = 8192;

/// The plan says the model starts: it fits the cards, or fits with its experts in RAM, and the engine found no error.
fn starts(plan: &Value) -> bool {
    matches!(plan["memory"]["verdict"].as_str(), Some("fits" | "ram"))
        && plan["error"].as_str().unwrap_or("").is_empty()
}

/// The room the tightest card has left, in MiB, beyond the engine's reserve, when the plan names it.
fn slack_mib(plan: &Value) -> Option<f64> {
    let cards = plan["memory"]["cards"].as_array()?;
    let room = |c: &Value| {
        let n = |k: &str| c[k].as_f64();
        Some((n("free")? - n("used")? - n("reserve").unwrap_or(0.)) / 1048576.)
    };
    cards.iter().filter_map(room).reduce(f64::min)
}

/// A recommended setup that misses the cards, or fits within a few hundred MiB of their edge, is planned again with
/// the margin and the longest context that fits it (or the smaller KV format when the same one has no room), and
/// carries `reduced` with the context it was recommended at. None when nothing shorter than the floor fits.
async fn within_margin<Fut>(
    entry: &Value,
    first: &Value,
    candidate: &impl Fn(Value) -> Fut,
    log: &impl Fn(&str),
) -> Result<Option<Value>, String>
where
    Fut: std::future::Future<Output = Result<Value, String>>,
{
    let tight = starts(first) && slack_mib(first).is_some_and(|m| m < MARGIN_MIB as f64);
    if (starts(first) && !tight) || !first["memory"].is_object() {
        return Ok(None);
    }
    let reserve = first["memory"]["cards"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| c["reserve"].as_f64())
        .fold(0., f64::max);
    let reserve = entry["vram-reserve-mib"].as_f64().unwrap_or((reserve / 1048576.).ceil()) as u64 + MARGIN_MIB;
    let mut kept = entry.clone();
    kept["vram-reserve-mib"] = json!(reserve);
    let Some(at) = optional(&kept, candidate(kept.clone()).await, log)? else { return Ok(None) };
    if starts(&at) {
        return Ok(Some(at));
    }
    let asked = entry["max-context"].as_u64().or(first["memory"]["context"].as_u64()).unwrap_or(0);
    let kv = at["memory"]["kv"].as_str().or(entry["kv"].as_str()).unwrap_or_default();
    let fits = |kv: &str| at["memory"]["largest_context"][kv]["fits"].as_u64().unwrap_or(0).min(asked);
    let pick = if fits(kv) >= FLOOR_CONTEXT {
        Some((kv.to_owned(), fits(kv)))
    } else {
        at["memory"]["largest_context"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, _)| (k.clone(), fits(k)))
            .filter(|(_, n)| *n >= FLOOR_CONTEXT)
            .max_by_key(|(_, n)| *n)
    };
    let Some((kv, context)) = pick else { return Ok(None) };
    let mut shorter = kept;
    shorter["max-context"] = json!(context);
    shorter["kv"] = json!(kv);
    let Some(result) = optional(&shorter, candidate(shorter.clone()).await, log)? else { return Ok(None) };
    Ok(starts(&result).then(|| {
        let mut r = result;
        r["reduced"] = json!({"from": asked, "kv": kv != entry["kv"].as_str().unwrap_or(&kv)});
        r
    }))
}

/// More experts on the cards: how many of a mixture-of-experts model's experts a plan leaves in RAM.
fn experts_in_ram(plan: &Value) -> Option<u64> {
    (plan["memory"]["experts"]["total"].as_u64()? > 0).then(|| plan["memory"]["host"]["experts"].as_u64().unwrap_or(0))
}

/// Plan a row. A recommended setup that misses or sits on the edge is shortened to what fits with a margin. When the
/// single-card setup was rejected, split and peer across the cards are tried. When a mixture-of-experts model fits one
/// card only with experts in RAM, peer across the cards is planned too and kept when it holds more experts on the
/// cards (Jay, 2026-12-18: measured 207 against 121 tok/s on two 5060 Ti); a dense model, or a model that fits one card
/// whole, keeps the single-card plan. Configured entries and explicit previews have no alternate cards. Only the first
/// plan has to succeed: the checks after it are `optional`.
pub(crate) async fn choose_plan<Fut>(
    entry: Value,
    devices: &[String],
    recommended: bool,
    measure: impl Fn(Value) -> Fut,
    log: impl Fn(&str),
) -> Result<Value, String>
where
    Fut: std::future::Future<Output = Result<Value, String>>,
{
    let (measure, log) = (&measure, &log);
    let candidate = |mut e: Value| async move {
        let mut result = measure(e.clone()).await?;
        if let Some(longer) = at_longest(&e, &result) {
            // A combined memory estimate can overload one card: only a verified plan replaces a working one.
            let checked = optional(&longer, measure(longer.clone()).await, log)?;
            if let Some(checked) = checked.filter(|c| matches!(c["memory"]["verdict"].as_str(), Some("fits" | "ram"))) {
                e = longer;
                result = checked;
            }
        }
        result["entry"] = e;
        Ok::<_, String>(result)
    };
    let mut single = candidate(entry.clone()).await?;
    if recommended {
        if let Some(shorter) = within_margin(&entry, &single, &candidate, log).await? {
            single = shorter;
        }
    }
    if devices.len() < 2 || !entry["gpu-mode"].is_null() {
        return Ok(single);
    }
    let modes: &[&str] = if single["memory"]["verdict"] == "no" {
        &["split", "peer"]
    } else if single["memory"]["verdict"] == "ram" && experts_in_ram(&single).is_some_and(|n| n > 0) {
        &["peer"]
    } else {
        return Ok(single);
    };
    let rejected = single["memory"]["verdict"] == "no";
    for mode in modes {
        // a layout comparison keeps the context and KV the single card was planned at
        let mut multi = if rejected { entry.clone() } else { single["entry"].clone() };
        multi["gpu"] = json!(devices.join(","));
        multi["gpu-mode"] = json!(mode);
        let Some(result) = optional(&multi, candidate(multi.clone()).await, log)? else { continue };
        let across = result["memory"]["cards"].as_array().is_some_and(|cards| cards.len() >= 2);
        if starts(&result) && across && (rejected || experts_in_ram(&result) < experts_in_ram(&single)) {
            return Ok(result);
        }
    }
    Ok(single)
}

/// The entry a request's pack `file` is planned with, and whether it is the recommended setup's: the request's own, else
/// the setup's when it is of this file, else only the main card. Another version's setup holds the context that version
/// has room for, so `at_longest` finds this one's.
fn first_entry(
    asked: Option<Value>,
    setup: Option<crate::recommend::Setup>,
    file: &str,
    main: Option<&String>,
) -> (Value, bool) {
    match (asked, setup.filter(|s| s.file == file)) {
        (Some(e), _) => (configured(e), false),
        (None, Some(s)) => (s.entry, true),
        (None, None) => (main.map_or(json!({}), |m| json!({"gpu": m})), false),
    }
}

/// `POST /m/v1/models/fit`: the engine's plan of the model with the entry, on this server's cards.
pub async fn route(State(app): State<Arc<App>>, Json(b): Json<Ask>) -> Result<Json<Value>, ApiError> {
    let fail = |e: String| ApiError(StatusCode::BAD_GATEWAY, e);
    let (_, dir) =
        install::active(&app.paths).ok_or(ApiError(StatusCode::BAD_REQUEST, "no engine installed yet".into()))?;
    // Only catalog rows can choose a layout. An explicit entry always keeps the requested devices.
    let (setup, devices) = match &b.entry {
        Some(_) => (None, Vec::new()),
        None => {
            let machine = crate::api::probe().await;
            let devices = crate::recommend::compatible(&machine).map(|g| g.index.to_string()).collect::<Vec<_>>();
            let setups = crate::api::recommend_for(&app, &machine).await;
            (setups.into_iter().find(|s| s.model == b.model && s.fit != "no"), devices)
        }
    };
    let recommended = setup.as_ref().map(|s| s.file.clone());
    let preferred = recommended.as_deref();
    let Pack { path: pack, from, file, .. } =
        pack_of(&app, &b.model, b.pack.as_deref(), b.file.as_deref(), preferred).await.map_err(fail)?;
    let (entry, setup) = first_entry(b.entry, setup, &file, devices.first());
    let libs = crate::engine::cuda::ready(&app.paths);
    let bin = crate::engine::source::engine_binary(&dir);
    let urgency = if b.background { Urgency::Background } else { Urgency::Now };
    let cards = cards_now(&app);
    let fresh = |refresh| cards_fresh(app.clone(), refresh);
    let measure = |e| {
        let (bin, libs, pack, cards) = (&bin, libs.as_deref(), &pack, &cards);
        async move { plan(bin, libs, pack, &e, cards, urgency, fresh).await }
    };
    let log = |line: &str| app.hub.log("manager", &format!("fit of {}: {line}", b.model));
    let mut v = choose_plan(entry.clone(), &devices, setup, measure, log).await.map_err(fail)?;
    cards.check_session(&cards_now(&app)).map_err(fail)?;
    v["setup"] = json!(setup && (entry == v["entry"] || v["reduced"].is_object()));
    v["from"] = json!(from);
    v["file"] = json!(file);
    // the version the model's recommended setup is of, whichever this plan is of
    v["recommended"] = json!(recommended);
    Ok(Json(v))
}

#[cfg(test)]
pub(crate) mod tests;

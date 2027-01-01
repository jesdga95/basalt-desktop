//! What fits: the engine's own plan of a start (`basalt --gpu-plan`, its `memory` section) for a pack and a model entry.
//! A pack that is not here is planned from a stub: its header, metadata and small sections fetched by HTTP Range into a
//! small file in the Manager's cache folder, one per pack hash, each section checked against the hash the header gives
//! it, and the head of each GGUF section the plan reads (its tensor list). The engine plans from a file of the pack's
//! size with holes, which is there only while it plans (`stub::Whole`).
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use std::sync::Arc;

use crate::api::{ApiError, App};
use crate::engine::install;
use crate::models::{self, RemoteFile};
use basalt_common::context;

mod plans;
mod stub;
pub(crate) use plans::Urgency;
use plans::{key, plans, Cards, GATE};
#[cfg(test)]
pub(crate) use stub::write_sparse;
pub(crate) use stub::Whole;
use stub::{alone, bytes_of, sections_of};
pub(crate) use stub::{sections, stub, HEADER};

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

/// At the start: no file of a pack's size stays in the fit cache, whatever was left there.
pub async fn clean(cache: &Path) {
    stub::tidy(cache).await;
    let _turn = GATE.turn(Urgency::Now).await;
    stub::sweep(cache);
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

/// The plan of `pack` with `entry`'s flags by the engine at `bin` on `cards`, kept while it still answers
/// (`Cards::reusable`). One plan runs at a time (`GATE`), the one someone waits for first; the running engine's memory
/// counts as free. `sample(true)` reads the hardware again once the gate is held, when no other plan holds memory. After
/// planning, only recheck the session.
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
    let _turn = GATE.turn(urgency).await;
    // the turn before may have made this plan
    if urgency != Urgency::Now {
        let last = sample(false).await?;
        cards.check_session(&last)?;
        if let Some(v) = plans().get(&key(&last), &last, urgency) {
            return Ok(v);
        }
    }
    let measured = sample(true).await?;
    cards.check_session(&measured)?;
    let cards = measured;
    let key = key(&cards);
    if let Some(v) = plans().get(&key, &cards, urgency) {
        return Ok(v);
    }
    let reclaim = cards.reclaim_flag();
    // before the command, so that it is also deleted after one that is given up
    let whole = Whole::of(pack)?;
    let mut cmd = crate::engine::command(bin);
    cmd.arg("--model").arg(&whole.path).arg("--serve").args(&args);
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
    drop(whole);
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
    let refused = v["error"].as_str().is_some_and(|e| e.starts_with("gpu-mode "));
    if v["memory"].is_object() || v["update"].is_string() || refused {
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

/// The cards read again with `refresh`, else from the last sample, which can count the memory a plan held as it was taken.
async fn cards_fresh(app: Arc<App>, refresh: bool) -> Result<Cards, String> {
    let initial = cards_now(&app);
    if !refresh {
        return Ok(initial);
    }
    let pid = initial.pid;
    let a = app.clone();
    let hw = tokio::task::spawn_blocking(move || {
        let models = models::writable_dir(&a.settings.read().unwrap().model_dirs).map(|d| d.path.clone());
        a.hardware.sample(&a.paths.engines(), pid, models.as_deref())
    })
    .await
    .map_err(|_| "Could not read the hardware.".to_string())?;
    initial.check_session(&cards_now(&app))?;
    let mut cards = Cards::of(Some(&hw), initial.engine);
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

pub(crate) fn entry_of<'a>(cat: &'a Value, id: &str) -> Result<&'a Value, String> {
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
    urgency: Urgency,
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
    let versions = published(&app.http, m, &repo, file).await?;
    let named = |name: &str| versions.iter().find(|v| basalt_common::packs::local_name(&v.file) == Some(name));
    let remote = match file {
        Some(f) => named(f).ok_or(format!("{f} is not a version of {id}"))?,
        None => preferred
            .and_then(named)
            .or_else(|| versions.iter().min_by_key(|v| v.size))
            .ok_or(format!("{repo} has no pack"))?,
    };
    let repo = basalt_common::packs::source(m, &remote.file, &repo);
    let url = format!("https://huggingface.co/{repo}/resolve/{}/{}", remote.revision, remote.file);
    let cache = app.paths.fit_cache();
    let path = app.removal.unless_removing(stub(&app.http, &url, remote, &cache, urgency)).await?;
    let file = basalt_common::packs::local_name(&remote.file).unwrap_or(&remote.file).to_string();
    Ok(Pack { path, from: "stub", file, bytes: remote.size })
}

type Experts = (Option<f64>, Option<u64>);

/// What a pack says of its routed experts: the share a token reads (`<arch>.expert_used_count` over `<arch>.expert_count`
/// in its metadata, None when it states neither) and the bytes of its `experts` section. A stub holds both. Kept by file:
/// the metadata is megabytes.
pub fn experts_read(path: &Path) -> Experts {
    static READ: OnceLock<Mutex<HashMap<String, Experts>>> = OnceLock::new();
    let kept = READ.get_or_init(Default::default);
    let key = plans::stamp(path);
    if let Some(v) = kept.lock().unwrap().get(&key) {
        return *v;
    }
    let read = || -> Option<(Option<f64>, Option<u64>)> {
        let all = sections_of(path)?;
        let experts = all.iter().find(|s| s.name == "experts").map(|s| s.bytes);
        let meta = all.into_iter().find(|s| s.name == "meta")?;
        let bytes = bytes_of(path, meta.offset, meta.bytes)?;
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
    let v = read().unwrap_or((None, None));
    kept.lock().unwrap().insert(key, v);
    v
}

/// A catalog model's versions, each with its size in bytes: the published ones (the catalog's `packs`), or when the
/// listing cannot be read, the model's packs on this server.
pub async fn versions_of(app: &App, id: &str) -> Vec<(String, u64)> {
    let cat = crate::api::catalog(app).await;
    let Ok(m) = entry_of(&cat, id) else { return Vec::new() };
    let published = match m["pack"].as_str().and_then(models::repo_of) {
        Some(repo) => published(&app.http, m, &repo, None).await.unwrap_or_default(),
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
    urgency: Urgency,
) -> Result<crate::recommend::Planned, String> {
    let (_, dir) = install::active(&app.paths).ok_or("no engine installed yet")?;
    let pack = pack_of(app, id, None, Some(file), None, urgency).await?;
    let libs = crate::engine::cuda::ready(&app.paths);
    let bin = crate::engine::source::engine_binary(&dir);
    let cards = cards_now(app);
    let fresh = |refresh| cards_fresh(app.clone(), refresh);
    let plan = plan(&bin, libs.as_deref(), &pack.path, entry, &cards, urgency, fresh).await?;
    let (active, expert_section) = experts_read(&pack.path);
    Ok(crate::recommend::Planned { plan, file: pack.file, bytes: pack.bytes, active, expert_section })
}

/// Only take a version from its declared repository, even if another lists the same file name.
pub(crate) async fn published(
    http: &reqwest::Client,
    m: &Value,
    primary: &str,
    file: Option<&str>,
) -> Result<Vec<RemoteFile>, String> {
    use basalt_common::packs;
    let mut repos = Vec::new();
    if let Some(name) = file {
        repos.push(packs::source(m, name, primary));
    } else {
        repos.push(primary);
        for name in packs::names(m).unwrap_or_default() {
            let repo = packs::source(m, name, primary);
            if !repos.contains(&repo) {
                repos.push(repo);
            }
        }
    }
    let mut files = Vec::new();
    let mut error = None;
    for repo in repos {
        match listing(http, repo).await {
            Ok(list) => files.extend(list.into_iter().filter(|f| packs::source(m, &f.file, primary) == repo)),
            Err(e) => {
                eprintln!("basalt-manager: cannot list {repo}: {e}");
                error = Some(e);
            }
        }
    }
    let versions = models::unique_versions(m, &files)?;
    if versions.is_empty() {
        if let Some(e) = error {
            return Err(e);
        }
    }
    Ok(versions)
}

static LIST: OnceLock<Kept<Vec<RemoteFile>>> = OnceLock::new();

/// A repository's `.basalt` files, the listing kept for ten minutes and asked for once however many wait for it.
async fn listing(http: &reqwest::Client, repo: &str) -> Result<Vec<RemoteFile>, String> {
    let list = LIST.get_or_init(Default::default);
    let kept = || {
        let list = list.lock().unwrap();
        list.get(repo).filter(|(t, _)| t.elapsed() < Duration::from_secs(600)).map(|(_, f)| f.clone())
    };
    if let Some(f) = kept() {
        return Ok(f);
    }
    let _alone = alone(repo.to_string()).await;
    if let Some(f) = kept() {
        return Ok(f);
    }
    let f = models::remote_files(http, repo).await?;
    list.lock().unwrap().insert(repo.to_string(), (Instant::now(), f.clone()));
    Ok(f)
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
    // an explicit entry names its cards
    let gpus = if b.entry.is_some() { Vec::new() } else { crate::api::gpus().await };
    fit(&app, &gpus, b).await.map(Json)
}

/// The answer to `b` on `gpus`. It waits for the plans of its own model alone.
async fn fit(app: &Arc<App>, gpus: &[crate::hw::Gpu], b: Ask) -> Result<Value, ApiError> {
    let fail = |e: String| ApiError(StatusCode::BAD_GATEWAY, e);
    let (_, dir) =
        install::active(&app.paths).ok_or(ApiError(StatusCode::BAD_REQUEST, "no engine installed yet".into()))?;
    // Only catalog rows can choose a layout. An explicit entry always keeps the requested devices.
    let (setup, devices) = match &b.entry {
        Some(_) => (None, Vec::new()),
        None => {
            let devices = crate::recommend::compatible(gpus).map(|g| g.index.to_string()).collect::<Vec<_>>();
            (crate::api::setup_for(app, gpus, &b.model).await, devices)
        }
    };
    let recommended = setup.as_ref().map(|s| s.file.clone());
    let preferred = recommended.as_deref();
    let urgency = if b.background { Urgency::Row } else { Urgency::Now };
    let Pack { path: pack, from, file, .. } =
        pack_of(app, &b.model, b.pack.as_deref(), b.file.as_deref(), preferred, urgency).await.map_err(fail)?;
    let (entry, setup) = first_entry(b.entry, setup, &file, devices.first());
    let libs = crate::engine::cuda::ready(&app.paths);
    let bin = crate::engine::source::engine_binary(&dir);
    let cards = cards_now(app);
    let fresh = |refresh| cards_fresh(app.clone(), refresh);
    let measure = |e| {
        let (bin, libs, pack, cards) = (&bin, libs.as_deref(), &pack, &cards);
        async move { plan(bin, libs, pack, &e, cards, urgency, fresh).await }
    };
    let log = |line: &str| app.hub.log("manager", &format!("fit of {}: {line}", b.model));
    let mut v = choose_plan(entry.clone(), &devices, setup, measure, log).await.map_err(fail)?;
    cards.check_session(&cards_now(app)).map_err(fail)?;
    v["setup"] = json!(setup && (entry == v["entry"] || v["reduced"].is_object()));
    v["from"] = json!(from);
    v["file"] = json!(file);
    // the version the model's recommended setup is of, whichever this plan is of
    v["recommended"] = json!(recommended);
    Ok(v)
}

#[cfg(test)]
pub(crate) mod tests;

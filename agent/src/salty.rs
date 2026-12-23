//! Salty's tools: live_state is the machine's state from its Manager (the engine's frame, the cards, the configured
//! models and the packs on disk) plus the config file and command line; search_docs and
//! read_doc read Basalt's own docs, fetched as data and never run.
use serde_json::{json, Value};

use crate::app::App;
use crate::model::{request, Endpoint};

fn ok(v: &Value) -> Option<f64> {
    v.as_f64().filter(|x| x.is_finite())
}
fn okp(v: &Value) -> Option<f64> {
    ok(v).filter(|x| *x > 0.0)
}
/// A string or number as text, empty for anything else, "undefined" and "null".
fn txt(v: &Value) -> String {
    let t = match v {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    };
    if t == "undefined" || t == "null" {
        String::new()
    } else {
        t
    }
}
/// A number as JavaScript prints it: whole numbers without a decimal point.
fn n(x: f64) -> String {
    if x.fract() == 0.0 && x.abs() < 1e15 {
        format!("{}", x as i64)
    } else {
        format!("{x}")
    }
}
fn gib(b: f64) -> String {
    format!("{:.1}", b / 1024f64.powi(3))
}
fn or_empty(v: &Value) -> &Value {
    static EMPTY: Value = Value::Null;
    if v.is_null() {
        &EMPTY
    } else {
        v
    }
}

fn model_status(m: &Value) -> String {
    let s = &m["status"];
    let val = txt(&s["value"]);
    if val != "loading" {
        if let Some(p) = ok(&m["parked_mib"]) {
            return format!(
                "parked in RAM{}",
                if p > 0.0 { format!(" ({:.1} GiB)", p / 1024.0) } else { String::new() }
            );
        }
    }
    if val == "loaded" && m["asleep"] == true {
        return "asleep".into();
    }
    if val == "failed" {
        let e = txt(&s["error"]);
        return format!(
            "failed{}",
            if e.is_empty() { String::new() } else { format!(" ({})", e.chars().take(160).collect::<String>()) }
        );
    }
    if val.is_empty() {
        "unknown".into()
    } else {
        val
    }
}

/// The expert tiers of the last request in percent, as the console's legend reckons them; None for a dense model.
/// (vram, peer, cpu, ssd)
pub fn tiers(m: &Value) -> Option<(f64, Option<f64>, f64, Option<f64>)> {
    let eng = or_empty(&m["engine"]);
    let r = &m["requests"][0];
    if m["experts_map"]["kind"] == "weights" {
        return None;
    }
    let resident = eng["spill"] != true
        && okp(&eng["expert_slots"]).is_some()
        && okp(&eng["expert_total"]).is_some()
        && ok(&eng["expert_slots"]) >= ok(&eng["expert_total"]);
    let peer = ok(&r["pcie_share"]);
    let hit = if resident { Some(1.0) } else { ok(&r["hit_rate"]) }?;
    let spill = eng["spill"] == true || (!eng["spill"].is_null() && eng["spill"] != false && eng["spill"] != 0);
    let ssd = if spill { ok(&r["ssd_share"]).unwrap_or(0.0) } else { 0.0 };
    let p = peer.unwrap_or(0.0);
    Some((
        hit * (1.0 - p) * 100.0,
        peer.map(|x| x * 100.0),
        ((1.0 - hit) * (1.0 - p) - ssd).max(0.0) * 100.0,
        spill.then_some(ssd * 100.0),
    ))
}

/// What the live state is read from, all through the machine's Manager: the engine's state frame (Null while it is
/// stopped), the box's hardware from its sampler, the config file, the packs in the models folder, and the engine's
/// status with its command line. Each is its answer or the error it gave, so a failure shows in the text.
pub struct Sources {
    pub frame: Value,
    pub hardware: Result<Value, String>,
    pub config: Result<Value, String>,
    pub models: Result<Value, String>,
    pub server: Result<Value, String>,
}

/// Read the sources from the Manager, all at once.
pub async fn gather(app: &App, ep: &Endpoint) -> Sources {
    let get = |path: &'static str| request(&app.clients, ep, reqwest::Method::GET, path, None);
    let (frame, hardware, config, models, server) = tokio::join!(
        get("/m/v1/state"),
        get("/m/v1/hardware"),
        get("/m/v1/config"),
        get("/m/v1/models"),
        get("/m/v1/server")
    );
    Sources { frame: frame.unwrap_or(Value::Null), hardware, config, models, server }
}

/// The card name without "NVIDIA" and "GeForce".
fn card_name(s: &str) -> String {
    let t = s.trim_start();
    let t = if t.len() >= 7 && t[..6].eq_ignore_ascii_case("nvidia") && t[6..].starts_with(char::is_whitespace) {
        t[6..].trim_start()
    } else {
        t
    };
    if t.len() >= 9 && t[..8].eq_ignore_ascii_case("geforce ") {
        t[8..].trim_start().to_string()
    } else {
        t.to_string()
    }
}

/// The loaded model by its alias when the engine lists it, else as the engine names it; empty while none is.
fn loaded_name(frame: &Value) -> String {
    frame["models"]
        .as_array()
        .and_then(|a| a.iter().find(|m| m["status"]["value"] == "loaded"))
        .map(|m| txt(&m["id"]))
        .filter(|x| !x.is_empty())
        .unwrap_or_else(|| txt(&frame["engine"]["model"]))
}

/// The box's hardware from the Manager's sampler, whether the engine runs or not: every card with its VRAM, load,
/// power and temperature and whether the loaded model is on it, then RAM (and the engine's share), the CPU and the
/// models folder's disk.
fn hardware_lines(src: &Sources, l: &mut Vec<String>) {
    let h = match &src.hardware {
        Ok(h) => h,
        Err(e) => {
            l.push(format!("Hardware: could not be read ({e})"));
            return;
        }
    };
    let model = loaded_name(&src.frame);
    let mib = |v: &Value| ok(v).map(|x| x * 1048576.0);
    let cards: Vec<String> = h["gpus"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|g| {
            let mut d = Vec::new();
            if let (Some(u), Some(t)) = (mib(&g["used_mib"]), mib(&g["vram_mib"]).filter(|x| *x > 0.0)) {
                d.push(format!("{} of {} GiB used", gib(u), gib(t)));
            }
            if let Some(x) = ok(&g["util"]) {
                d.push(format!("{}% busy", n(x)));
            }
            if let Some(x) = ok(&g["power_w"]) {
                d.push(format!("{} W", x.round() as i64));
            }
            if let Some(x) = ok(&g["temp_c"]) {
                d.push(format!("{} °C", n(x)));
            }
            d.push(match (mib(&g["engine_mib"]), model.is_empty()) {
                _ if g["engine_usage_unknown"] == true => "engine usage unknown".into(),
                (Some(e), true) => format!("the engine holds {} GiB", gib(e)),
                (Some(e), false) => format!("used by {model} ({} GiB)", gib(e)),
                (None, true) => "not used".into(),
                (None, false) => format!("not used by {model}"),
            });
            let name = card_name(&txt(&g["name"]));
            format!(
                "GPU {} {} ({})",
                ok(&g["index"]).map_or("?".into(), n),
                if name.is_empty() { "GPU" } else { &name },
                d.join(", ")
            )
        })
        .collect();
    if cards.is_empty() {
        l.push("GPUs: none seen (no NVIDIA driver, or no NVIDIA GPU)".into());
    } else {
        l.push(format!("GPUs ({}): {}", cards.len(), cards.join("; ")));
    }
    if let (Some(u), Some(t)) = (mib(&h["ram_used_mib"]), mib(&h["ram_total_mib"]).filter(|x| *x > 0.0)) {
        let engine =
            mib(&h["engine_ram_mib"]).map_or(String::new(), |e| format!(", the engine holds {} GiB of it", gib(e)));
        l.push(format!("RAM: {} of {} GiB used{engine}", gib(u), gib(t)));
    }
    let cpu = txt(&h["cpu"]);
    if !cpu.is_empty() || okp(&h["cores"]).is_some() {
        let p = [
            (!cpu.is_empty()).then(|| cpu.clone()),
            okp(&h["cores"]).map(|c| format!("{} cores", n(c))),
            ok(&h["cpu_load"]).map(|x| format!("{}% busy", x.round() as i64)),
        ];
        l.push(format!("CPU: {}", p.into_iter().flatten().collect::<Vec<_>>().join(", ")));
    }
    let d = &h["disk"];
    if let (Some(f), Some(t)) = (mib(&d["free_mib"]), mib(&d["total_mib"])) {
        l.push(format!("Models folder disk: {} of {} GiB free ({})", gib(f), gib(t), txt(&d["path"])));
    }
}

/// The config file's model entries: alias, pack, cards and the rest of their keys.
fn entries(src: &Sources) -> Result<Vec<Value>, String> {
    let c = src.config.as_ref().map_err(|e| e.clone())?;
    let text = c["text"].as_str().unwrap_or("");
    let v: Value = serde_json::from_str(text).map_err(|e| format!("the config file is not valid JSON: {e}"))?;
    Ok(v["models"].as_array().cloned().unwrap_or_default())
}

/// Every model in the config with its pack, status and cards, then the packs in the models folder the config does
/// not name.
fn model_lines(src: &Sources, l: &mut Vec<String>) {
    let frame_models: Vec<&Value> = src.frame["models"].as_array().map(|a| a.iter().collect()).unwrap_or_default();
    let loaded = txt(&src.frame["engine"]["model"]);
    let running = src.frame.is_object();
    let mut named: Vec<String> = Vec::new();
    match entries(src) {
        Ok(list) if list.is_empty() => l.push("Configured models: none; the config file names no model.".into()),
        Ok(list) => {
            l.push(format!("Configured models ({}, from the config file):", list.len()));
            for e in &list {
                let alias = txt(&e["alias"]);
                let pack = txt(&e["model"]);
                named.push(pack.clone());
                let status = match frame_models.iter().find(|m| txt(&m["id"]) == alias) {
                    Some(m) => model_status(m),
                    None if running && !alias.is_empty() && alias == loaded => "loaded".into(),
                    None if running => "not loaded".into(),
                    None => "not loaded (the engine is stopped)".into(),
                };
                let cards = match &e["gpu"] {
                    Value::Null => "cards: engine default".to_string(),
                    g => format!("cards: {}", txt_any(g)),
                };
                let shown = basalt_common::entry_edit::hide_secrets(e);
                let extra: Vec<String> = shown
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter(|(k, _)| !matches!(k.as_str(), "alias" | "model" | "gpu"))
                    .map(|(k, v)| format!("{k} {}", txt_any(v)))
                    .collect();
                l.push(format!(
                    "- {}: pack {}, {status}, {cards}{}",
                    if alias.is_empty() { "(no alias)" } else { &alias },
                    if pack.is_empty() { "(none)" } else { &pack },
                    if extra.is_empty() { String::new() } else { format!(", {}", extra.join(", ")) }
                ));
            }
        }
        Err(e) => l.push(format!("Configured models: could not be read ({e})")),
    }
    match &src.models {
        Ok(m) => {
            let spare: Vec<String> = m["local"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|p| {
                    let (path, file) = (txt(&p["path"]), txt(&p["file"]));
                    !named
                        .iter()
                        .any(|x| !x.is_empty() && (*x == path || x.ends_with(&format!("/{file}")) || *x == file))
                })
                .map(|p| {
                    let size = okp(&p["size"]).map_or(String::new(), |b| format!(", {} GiB", gib(b)));
                    format!("- {} ({}{size})", txt(&p["file"]), txt(&p["path"]))
                })
                .collect();
            if !spare.is_empty() {
                l.push(format!("On disk, not in the config ({}):", spare.len()));
                l.extend(spare);
            }
        }
        Err(e) => l.push(format!("Packs in the models folder: could not be read ({e})")),
    }
}

/// Salty's two greeting suggestions, picked by code from the live state (no model call), in priority order with one of
/// each kind: a failing check or a model that failed to load; the engine stopped with a model configured; a pack on
/// disk the config does not name; more cards than the loaded model uses; a context below the model's longest; then
/// two that always fit. `doctor` is the Manager's /m/v1/engine/doctor answer, or null.
pub fn suggest(src: &Sources, doctor: &Value) -> Vec<String> {
    let list = entries(src).unwrap_or_default();
    let loaded = loaded_name(&src.frame);
    let alias = if !loaded.is_empty() {
        loaded.clone()
    } else {
        list.iter().map(|e| txt(&e["alias"])).find(|a| !a.is_empty()).unwrap_or_else(|| "the model".into())
    };
    let models = src.models.as_ref().ok();
    let catalog: Vec<&Value> =
        models.and_then(|m| m["catalog"]["models"].as_array()).map(|a| a.iter().collect()).unwrap_or_default();
    let local: Vec<&Value> = models.and_then(|m| m["local"].as_array()).map(|a| a.iter().collect()).unwrap_or_default();
    let server = src.server.as_ref().ok().map(|s| txt(&s["state"])).unwrap_or_default();
    let mut out: Vec<String> = Vec::new();

    // 1: a model that failed to load, else a failing check
    let failed = src.frame["models"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|m| m["status"]["value"] == "failed")
        .map(|m| txt(&m["id"]))
        .or_else(|| (server == "failed").then(|| alias.clone()));
    let check = doctor["lines"].as_array().into_iter().flatten().find(|l| l["level"] == "error").map(|l| {
        if txt(&l["label"]).is_empty() {
            txt(&l["what"])
        } else {
            txt(&l["label"])
        }
    });
    if let Some(m) = failed {
        out.push(format!("Why did {m} fail to load?"));
    } else if let Some(c) = check {
        out.push(format!("Why is {c} failing?"));
    }
    // 2: the engine stopped while the config names a model
    if !list.is_empty() && (server == "stopped" || (server.is_empty() && !src.frame.is_object())) {
        out.push("Why isn't the engine running?".into());
    }
    // 3: a pack on disk the config does not name
    let named: Vec<String> = list.iter().map(|e| txt(&e["model"])).collect();
    if let Some(p) = local.iter().find(|p| {
        let (path, file) = (txt(&p["path"]), txt(&p["file"]));
        !named.iter().any(|x| !x.is_empty() && (*x == path || x.ends_with(&format!("/{file}")) || *x == file))
    }) {
        let id = txt(&p["model"]);
        let name = catalog
            .iter()
            .find(|m| !id.is_empty() && txt(&m["id"]) == id)
            .map(|m| txt(&m["name"]))
            .unwrap_or_else(|| txt(&p["file"]).trim_end_matches(".basalt").to_string());
        out.push(format!("Set up {name}"));
    }
    // 4: more cards on the box than the loaded model uses
    if !loaded.is_empty() {
        let gpus: Vec<&Value> = src
            .hardware
            .as_ref()
            .ok()
            .and_then(|h| h["gpus"].as_array())
            .map(|a| a.iter().collect())
            .unwrap_or_default();
        let used = gpus.iter().filter(|g| !g["engine_mib"].is_null()).count();
        if used >= 1 && used < gpus.len() && !gpus.iter().any(|g| g["engine_usage_unknown"] == true) {
            out.push(if gpus.len() == 2 {
                format!("Can {loaded} use both GPUs?")
            } else {
                format!("Can {loaded} use all {} GPUs?", gpus.len())
            });
        }
    }
    // 5: a context below the model's longest
    if !loaded.is_empty() {
        let entry = list.iter().find(|e| txt(&e["alias"]) == loaded);
        let pack = entry.map(|e| txt(&e["model"])).unwrap_or_default();
        let id = local
            .iter()
            .find(|p| !pack.is_empty() && (txt(&p["path"]) == pack || pack.ends_with(&format!("/{}", txt(&p["file"])))))
            .map(|p| txt(&p["model"]))
            .unwrap_or_default();
        let max = catalog.iter().find(|m| !id.is_empty() && txt(&m["id"]) == id).and_then(|m| ok(&m["maxContext"]));
        let now = ok(&src.frame["engine"]["max_context"]).or_else(|| entry.and_then(|e| ok(&e["max-context"])));
        if let (Some(max), Some(now)) = (max, now) {
            if now < max {
                out.push(format!("Can I give {loaded} a longer context?"));
            }
        }
    }
    // 6: always
    out.push(format!("How fast is {alias} on my box?"));
    out.push(format!("What can I tune for {alias}?"));
    out.truncate(2);
    out
}

/// The live-state text the model reads: the console's snapshot of the state frame, every card the machine has, and
/// every model the config names or the models folder holds.
pub fn snapshot(src: &Sources, chat: &str, time: &str) -> String {
    let frame = &src.frame;
    let mut l = vec![format!("Live server state (as of {time})")];
    if !frame.is_object() {
        l.push("The engine is not running.".into());
        hardware_lines(src, &mut l);
        model_lines(src, &mut l);
        return l.join("\n");
    }
    let (eng, live, best) = (&frame["engine"], &frame["live"], &frame["best"]);
    let reqs: Vec<&Value> = frame["requests"].as_array().map(|a| a.iter().collect()).unwrap_or_default();
    let r = reqs.first().copied().unwrap_or(&Value::Null);
    let commit =
        if !eng["commit"].is_null() && eng["commit"] != "unknown" && eng["commit"] != false && eng["commit"] != "" {
            format!("commit {}", txt(&eng["commit"]))
        } else {
            String::new()
        };
    let ver = [txt(&eng["version"]), commit].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(", ");
    if !ver.is_empty() {
        l.push(format!("Basalt: {ver}"));
    }
    hardware_lines(src, &mut l);
    if !chat.is_empty() {
        l.push(format!("The chat talks to: {chat}"));
    }
    model_lines(src, &mut l);
    if !txt(&eng["model"]).is_empty() {
        let q = txt(&eng["quant"]);
        l.push(format!(
            "Loaded model: {}{}",
            txt(&eng["model"]),
            if q.is_empty() { String::new() } else { format!(" ({q})") }
        ));
    }
    let sl = or_empty(&live["slots"]);
    let busy = match frame["slots"].as_array() {
        Some(a) => Some(a.iter().filter(|x| x["is_processing"] == true).count() as f64),
        None => ok(&sl["active"]),
    };
    let ctx: Vec<String> = [
        okp(&eng["max_context"]).map(|c| format!("context {} tokens", n(c))),
        okp(&sl["total"]).map(|t| {
            format!(
                "{} slot{}{}",
                n(t),
                if t == 1.0 { "" } else { "s" },
                busy.map_or(String::new(), |b| format!(" ({} busy)", n(b)))
            )
        }),
    ]
    .into_iter()
    .flatten()
    .collect();
    if !ctx.is_empty() {
        l.push(format!("Context and slots: {}", ctx.join(", ")));
    }
    let uncached = |x: &Value| x["prompt_tokens"].as_f64().unwrap_or(0.0) - x["reused"].as_f64().unwrap_or(0.0);
    let real = |x: &&&Value| x["prompt_ms"].as_f64().unwrap_or(0.0) > 0.0 && uncached(x) >= 512.0;
    let rate = |x: &Value| uncached(x) / (x["prompt_ms"].as_f64().unwrap_or(1.0) / 1000.0);
    let mut rates = |lab: &str, now: Option<f64>, top: Option<f64>, d: usize| {
        let p: Vec<String> = [now.map(|x| format!("recent {x:.d$} tok/s")), top.map(|x| format!("best {x:.d$} tok/s"))]
            .into_iter()
            .flatten()
            .collect();
        if !p.is_empty() {
            l.push(format!("{lab}: {}", p.join(", ")));
        }
    };
    rates("Decode", okp(&live["tok_s"]).or_else(|| okp(&r["decode_tok_s"])), okp(&best["decode"]["tok_s"]), 1);
    let rp = reqs.iter().find(real);
    let prefill = if okp(&live["prefill_tok_s_mean"]).is_some() && live["state"] == "reading" {
        okp(&live["prefill_tok_s_mean"])
    } else {
        rp.map(|x| rate(x))
    };
    rates("Prefill", prefill.filter(|x| *x > 0.0), okp(&best["prefill"]["tok_s"]), 0);
    if let Some(p) = okp(&r["prompt_tokens"]) {
        let cached =
            ok(&r["reused"]).map_or(String::new(), |u| format!(", {}% cached", (u / p * 100.0).round() as i64));
        l.push(format!("Last prompt: {} tokens{cached}", n(p)));
    }
    if let Some((vram, peer, cpu, ssd)) = tiers(frame) {
        let p: Vec<String> = [
            Some(format!("VRAM {vram:.0}%")),
            peer.map(|x| format!("peer card {x:.0}%")),
            Some(format!("CPU/RAM {cpu:.0}%")),
            ssd.filter(|x| *x > 0.0).map(|x| format!("SSD {x:.0}%")),
        ]
        .into_iter()
        .flatten()
        .collect();
        l.push(format!("Expert lookups of the last request: {}", p.join(", ")));
    }
    l.join("\n")
}

/// live_state's answer: the snapshot, then the config file as the Manager holds it and the command line the running
/// engine was started with.
pub fn live_state(snap: &str, src: &Sources) -> String {
    let word = |w: &str| {
        if w.contains(|c: char| c.is_whitespace() || c == '"' || c == '\'') {
            json!(w).to_string()
        } else {
            w.to_string()
        }
    };
    let c = match &src.config {
        Ok(c) => {
            let p = txt(&c["path"]);
            format!(
                "Config file{}, as written:\n{}",
                if p.is_empty() { String::new() } else { format!(" {p}") },
                basalt_common::entry_edit::hide_keys(c["text"].as_str().unwrap_or("")).trim_end()
            )
        }
        Err(e) => format!("Config file: could not be read ({e})"),
    };
    let cli = match &src.server {
        Ok(s) => match s["command"].as_array() {
            Some(a) => format!("Command line: {}", hide_argv(a).iter().map(|w| word(w)).collect::<Vec<_>>().join(" ")),
            None => "Command line: none, the engine is not running.".to_string(),
        },
        Err(e) => format!("Command line: could not be read ({e})"),
    };
    [snap.to_string(), c, cli].join("\n\n")
}

/// The command line's words without an API key's value, given as `--api-key KEY` or `--api-key=KEY`.
fn hide_argv(argv: &[Value]) -> Vec<String> {
    let words: Vec<String> = argv.iter().map(txt_any).collect();
    let mut out = Vec::new();
    let mut hide = false;
    for w in words {
        if std::mem::take(&mut hide) {
            out.push(basalt_common::entry_edit::HIDDEN.to_string());
        } else if w == "--api-key" {
            hide = true;
            out.push(w);
        } else if w.starts_with("--api-key=") {
            out.push(format!("--api-key={}", basalt_common::entry_edit::HIDDEN));
        } else {
            out.push(w);
        }
    }
    out
}

fn txt_any(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        o => o.to_string(),
    }
}

/// A docs search as the model reads it: path#heading, then a snippet, for each section.
pub fn search_text(r: &Value) -> String {
    match r["results"].as_array().filter(|a| !a.is_empty()) {
        Some(a) => a
            .iter()
            .map(|x| format!("{}#{}\n{}", txt_any(&x["path"]), txt_any(&x["heading"]), txt_any(&x["snippet"])))
            .collect::<Vec<_>>()
            .join("\n\n"),
        None => "No matching documentation sections.".into(),
    }
}

/// The pack files of the config's model entries, each once: with engine and server, the values suggest_config's
/// `target` takes.
pub fn config_files(src: &Sources) -> Vec<String> {
    basalt_common::entry_edit::files(&entries(src).unwrap_or_default())
}

/// suggest_config: the target block of the config the Manager holds now with the change applied. Nothing is written;
/// the app shows the block as a card the user saves.
pub async fn suggest_config(app: &App, ep: &Endpoint, a: &Value) -> Result<basalt_common::entry_edit::Applied, String> {
    let c = request(&app.clients, ep, reqwest::Method::GET, "/m/v1/config", None).await?;
    basalt_common::entry_edit::apply(c["text"].as_str().unwrap_or(""), a)
}

/// What suggest_config tells the model: the card is on screen, nothing is saved yet, and for an engine change the
/// entries that keep their own value.
pub fn suggested_text(args: &Value, a: &basalt_common::entry_edit::Applied) -> String {
    let target = args["target"].as_str().unwrap_or("");
    let what = basalt_common::entry_edit::what(target);
    let (lead, block) = match args["action"].as_str() {
        Some("add") => ("The new model entry would read".to_string(), a.block.clone()),
        Some("remove") => (format!("The {what} would be removed; it reads"), a.block["remove"].clone()),
        Some("move") => (format!("The {what} would read, moved to its new pack"), a.block.clone()),
        _ => (format!("The {what} would read"), a.block.clone()),
    };
    let block = basalt_common::entry_edit::hide_secrets(&block);
    let mut out = format!(
        "Shown to the user as a config card below your answer (refer to it as the card below); nothing is written until they press Save to config. {lead}:\n{block:#}"
    );
    if !a.own.is_empty() {
        out.push_str(&format!(
            "\nThese entries set a changed key themselves, and an entry's own value wins over the engine block, so they keep theirs: {}. To change them too, suggest removing the key from each entry.",
            a.own.join(", ")
        ));
    }
    out
}

/// One Salty tool call.
pub async fn exec(
    app: &App,
    ep: &Endpoint,
    chat: &str,
    tz_min: i32,
    asked: &str,
    name: &str,
    a: &Value,
) -> Result<String, String> {
    match name {
        "live_state" => {
            let src = gather(app, ep).await;
            Ok(live_state(&snapshot(&src, chat, &crate::app::clock(tz_min)), &src))
        }
        "search_docs" => Ok(search_text(&app.docs_search(ep, a["query"].as_str().unwrap_or(""), asked).await?)),
        "read_doc" => {
            let v = app.docs_read(ep, a["path"].as_str().unwrap_or(""), a["section"].as_str().unwrap_or("")).await?;
            Ok(v["content"].as_str().map(String::from).unwrap_or_else(|| v.to_string()))
        }
        other => Ok(format!("Error: no tool named {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An API key's value reaches the model by none of live_state's parts: not the config text, not an entry's keys, not
    /// the command line.
    #[test]
    fn live_state_leaves_out_api_key_values() {
        let src = Sources {
            frame: Value::Null,
            hardware: Err("x".into()),
            config: Ok(
                json!({"path": "/d/c.json", "text": "{\"server\": {\"api-key\": \"sk-SECRET1\", \"port\": 1}, \"models\": [{\"alias\": \"a\", \"model\": \"/a.basalt\", \"api-key\": \"sk-SECRET2\"}]}"}),
            ),
            models: Ok(json!({"local": []})),
            server: Ok(
                json!({"command": ["/e/basalt", "serve", "--api-key", "sk-SECRET3", "--api-key=sk-SECRET4", "--api-key-file", "/d/engine.key"]}),
            ),
        };
        let s = live_state(&snapshot(&src, "", "t"), &src);
        assert!(!s.contains("SECRET"), "{s}");
        assert!(s.contains("\"port\": 1") && s.contains("--api-key-file /d/engine.key"), "{s}");
        assert!(s.contains("--api-key (hidden) --api-key=(hidden)"), "{s}");
    }

    #[test]
    fn the_snapshot_reads_the_state_frame() {
        let f = json!({
            "engine": {"version": "1.2", "commit": "abc", "model": "qwen4", "quant": "Q4", "max_context": 32768},
            "hardware": {"gpus": [{"index": 0, "mem_total": 17179869184u64, "mem_used": 8589934592u64}]},
            "hardware_static": {"gpus": [{"name": "NVIDIA GeForce RTX 5060 Ti"}]},
            "models": [{"id": "qwen4", "status": {"value": "loaded"}}, {"id": "big", "status": {"value": "failed", "error": "oom"}, "context_length": 4096}],
            "live": {"slots": {"total": 2, "active": 1}, "tok_s": 123.45},
            "requests": [{"prompt_tokens": 1000, "reused": 500}],
        });
        let src = |frame: Value| Sources {
            frame,
            hardware: Err("HTTP 401".into()),
            config: Ok(
                json!({"text": "{\"models\": [{\"alias\": \"qwen4\", \"model\": \"/m/q.basalt\"}, {\"alias\": \"big\", \"model\": \"/m/b.basalt\", \"gpu\": \"all\"}]}"}),
            ),
            models: Ok(json!({"local": []})),
            server: Err("HTTP 500".into()),
        };
        let s = snapshot(&src(f), "qwen4", "10:00:00");
        for want in [
            "Live server state (as of 10:00:00)",
            "Basalt: 1.2, commit abc",
            "Hardware: could not be read (HTTP 401)",
            "The chat talks to: qwen4",
            "- qwen4: pack /m/q.basalt, loaded, cards: engine default",
            "- big: pack /m/b.basalt, failed (oom), cards: all",
            "Loaded model: qwen4 (Q4)",
            "Context and slots: context 32768 tokens, 2 slots (1 busy)",
            "Decode: recent 123.5 tok/s",
            "Last prompt: 1000 tokens, 50% cached",
        ] {
            assert!(s.contains(want), "{want}\n{s}");
        }
        let stopped = snapshot(&src(Value::Null), "", "t");
        assert!(
            stopped.starts_with(
                "Live server state (as of t)\nThe engine is not running.\nHardware: could not be read (HTTP 401)"
            ),
            "{stopped}"
        );
        assert!(stopped.contains("- qwen4: pack /m/q.basalt, not loaded (the engine is stopped)"), "{stopped}");
    }

    #[test]
    fn with_the_engine_stopped_the_hardware_still_shows_and_no_card_is_used() {
        let src = Sources {
            frame: Value::Null,
            hardware: Ok(json!({"gpus": [
                {"index": 0, "name": "RTX 5090", "vram_mib": 32607, "used_mib": 600, "util": 0, "temp_c": 30},
                {"index": 1, "name": "RTX 5060 Ti", "vram_mib": 16311, "used_mib": 2}],
                "cpu": "CPU X", "cores": 16, "cpu_load": 3.0, "ram_total_mib": 65536, "ram_used_mib": 8192})),
            config: Ok(json!({"text": "{\"models\": []}"})),
            models: Ok(json!({"local": []})),
            server: Ok(json!({"state": "stopped"})),
        };
        let t = snapshot(&src, "", "t");
        for want in [
            "The engine is not running.",
            "GPUs (2): GPU 0 RTX 5090 (0.6 of 31.8 GiB used, 0% busy, 30 °C, not used); GPU 1 RTX 5060 Ti (0.0 of 15.9 GiB used, not used)",
            "RAM: 8.0 of 64.0 GiB used\n",
            "CPU: CPU X, 16 cores, 3% busy",
            "Configured models: none",
        ] {
            assert!(t.contains(want), "{want}\n{t}");
        }
    }

    fn box_with(frame: Value, gpus: Value, config: &str, local: Value, server: &str) -> Sources {
        Sources {
            frame,
            hardware: Ok(json!({ "gpus": gpus })),
            config: Ok(json!({ "text": config })),
            models: Ok(json!({"local": local, "catalog": {"models": [
                {"id": "Qwen4-35B-A3B", "name": "Qwen4 35B A3B", "maxContext": 1048576},
                {"id": "Qwen3.8-27B", "name": "Qwen3.8 27B", "maxContext": 262144}]}})),
            server: Ok(json!({ "state": server })),
        }
    }

    #[test]
    fn salty_suggests_from_the_live_state_in_priority_order() {
        let cfg =
            r#"{"models": [{"alias": "qwen4", "model": "/m/Qwen4-35B-A3B-NVFP4.basalt", "max-context": 131072}]}"#;
        let q4 = json!({"file": "Qwen4-35B-A3B-NVFP4.basalt", "path": "/m/Qwen4-35B-A3B-NVFP4.basalt", "model": "Qwen4-35B-A3B"});
        let q27 =
            json!({"file": "Qwen3.8-27B-NVFP4.basalt", "path": "/m/Qwen3.8-27B-NVFP4.basalt", "model": "Qwen3.8-27B"});
        let loaded =
            json!({"engine": {"max_context": 131072}, "models": [{"id": "qwen4", "status": {"value": "loaded"}}]});
        let two = json!([{"index": 0, "engine_mib": 20000}, {"index": 1, "engine_mib": null}]);
        let mut unknown = two.clone();
        unknown[1]["engine_usage_unknown"] = json!(true);
        let report = box_with(loaded.clone(), unknown, cfg, json!([q4.clone()]), "running");
        let mut lines = Vec::new();
        hardware_lines(&report, &mut lines);
        assert!(lines.join(" ").contains("engine usage unknown"));
        assert!(!suggest(&report, &Value::Null).iter().any(|s| s.contains("both GPUs")));
        // a model that failed comes first, then the pack the config does not name
        let failed = json!({"models": [{"id": "qwen4", "status": {"value": "failed", "error": "oom"}}]});
        assert_eq!(
            suggest(&box_with(failed, two.clone(), cfg, json!([q4.clone(), q27.clone()]), "running"), &Value::Null),
            ["Why did qwen4 fail to load?", "Set up Qwen3.8 27B"]
        );
        // a failing check, and the engine stopped with a model configured
        let doctor = json!({"lines": [{"level": "ok", "label": "Driver"}, {"level": "error", "label": "cuBLAS", "what": "cuBLAS is not fetched yet"}]});
        assert_eq!(
            suggest(&box_with(Value::Null, json!([]), cfg, json!([q4.clone()]), "stopped"), &doctor),
            ["Why is cuBLAS failing?", "Why isn't the engine running?"]
        );
        // loaded on one of two cards with a shorter context than the model's
        assert_eq!(
            suggest(&box_with(loaded.clone(), two, cfg, json!([q4.clone()]), "running"), &Value::Null),
            ["Can qwen4 use both GPUs?", "Can I give qwen4 a longer context?"]
        );
        // three cards, all used, at the model's longest: one of the specific kind, then a fallback
        let full = r#"{"models": [{"alias": "qwen4", "model": "/m/Qwen4-35B-A3B-NVFP4.basalt"}]}"#;
        let three = json!([{"engine_mib": 1}, {"engine_mib": 1}, {"engine_mib": null}]);
        let long =
            json!({"engine": {"max_context": 1048576}, "models": [{"id": "qwen4", "status": {"value": "loaded"}}]});
        assert_eq!(
            suggest(&box_with(long.clone(), three, full, json!([q4.clone()]), "running"), &Value::Null),
            ["Can qwen4 use all 3 GPUs?", "How fast is qwen4 on my box?"]
        );
        // nothing to point at: the two that always fit
        assert_eq!(
            suggest(&box_with(long, json!([{"engine_mib": 1}]), full, json!([q4]), "running"), &Value::Null),
            ["How fast is qwen4 on my box?", "What can I tune for qwen4?"]
        );
    }

    #[test]
    fn live_state_adds_the_config_and_command_line_or_says_why_not() {
        let src = Sources {
            frame: Value::Null,
            hardware: Ok(json!({"gpus": []})),
            config: Ok(json!({"path": "/c.json", "text": "{\"models\": []}\n"})),
            models: Ok(json!({"local": []})),
            server: Ok(json!({"state": "running", "command": ["serve", "--name", "a b"]})),
        };
        assert_eq!(
            live_state("S", &src),
            "S\n\nConfig file /c.json, as written:\n{\"models\": []}\n\nCommand line: serve --name \"a b\""
        );
        let down = Sources { config: Err("HTTP 401".into()), server: Ok(json!({"state": "stopped"})), ..src };
        let t = live_state("S", &down);
        assert!(t.contains("Config file: could not be read (HTTP 401)"), "{t}");
        assert!(t.contains("Command line: none, the engine is not running."), "{t}");
        assert_eq!(search_text(&json!({})), "No matching documentation sections.");
    }
}

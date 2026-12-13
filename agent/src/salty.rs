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
/// stopped), the machine with every card it sees, the config file, the packs in the models folder, and the engine's
/// status with its command line. Each is its answer or the error it gave, so a failure shows in the text.
pub struct Sources {
    pub frame: Value,
    pub machine: Result<Value, String>,
    pub config: Result<Value, String>,
    pub models: Result<Value, String>,
    pub server: Result<Value, String>,
}

/// Read the sources from the Manager, all at once.
pub async fn gather(app: &App, ep: &Endpoint) -> Sources {
    let get = |path: &'static str| request(&app.clients, ep, reqwest::Method::GET, path, None);
    let (frame, machine, config, models, server) = tokio::join!(
        get("/m/v1/state"),
        get("/m/v1/machine"),
        get("/m/v1/config"),
        get("/m/v1/models"),
        get("/m/v1/server")
    );
    Sources { frame: frame.unwrap_or(Value::Null), machine, config, models, server }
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

/// Every card the Manager sees, with its VRAM, and whether the loaded model uses it (the engine's own cards are the
/// ones its state frame reports). Without the machine, the engine's cards alone.
fn gpu_line(src: &Sources) -> Option<String> {
    let (hw, st, eng) = (&src.frame["hardware"], &src.frame["hardware_static"], &src.frame["engine"]);
    // the loaded model by its alias when the engine lists it, else as the engine names it
    let model = src.frame["models"]
        .as_array()
        .and_then(|a| a.iter().find(|m| m["status"]["value"] == "loaded"))
        .map(|m| txt(&m["id"]))
        .filter(|x| !x.is_empty())
        .unwrap_or_else(|| txt(&eng["model"]));
    let engine: Vec<&Value> = hw["gpus"].as_array().map(|a| a.iter().collect()).unwrap_or_default();
    let names: Vec<String> =
        st["gpus"].as_array().map(|a| a.iter().map(|g| card_name(&txt(&g["name"]))).collect()).unwrap_or_default();
    let parts = |g: &Value| {
        let vp = &g["vram_parts"];
        if !vp.is_object() {
            return String::new();
        }
        let p = [
            ok(&vp["experts"]).map(|x| format!("experts {}", gib(x))),
            ok(&vp["kv"]).map(|x| format!("KV cache {}", gib(x))),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(", ");
        if p.is_empty() {
            p
        } else {
            format!(", of which {p} GiB")
        }
    };
    let cards: Vec<String> = match &src.machine {
        Ok(m) if m["gpus"].as_array().is_some_and(|a| !a.is_empty()) => m["gpus"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|g| {
                let i = ok(&g["index"]).unwrap_or(0.0);
                let mine = engine.iter().find(|e| ok(&e["index"]) == Some(i));
                let mib = |k: &str| ok(&g[k]).map(|x| x * 1048576.0);
                let (used, total) = match mine.map(|e| (ok(&e["mem_used"]), okp(&e["mem_total"]))) {
                    Some((Some(u), Some(t))) => (Some(u), Some(t)),
                    _ => (mib("used_mib"), mib("vram_mib").filter(|x| *x > 0.0)),
                };
                let vram = match (used, total) {
                    (Some(u), Some(t)) => format!("{} of {} GiB used", gib(u), gib(t)),
                    _ => String::new(),
                };
                // which cards the model is on is known only from the engine's own list
                let by = match (model.is_empty() || engine.is_empty(), mine) {
                    (true, _) => String::new(),
                    (false, Some(e)) => format!("used by {model}{}", parts(e)),
                    (false, None) => format!("not used by {model}"),
                };
                let detail = [vram, by].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(", ");
                let name = card_name(&txt(&g["name"]));
                format!(
                    "GPU {} {}{}",
                    n(i),
                    if name.is_empty() { "GPU" } else { &name },
                    if detail.is_empty() { String::new() } else { format!(" ({detail})") }
                )
            })
            .collect(),
        _ => engine
            .iter()
            .enumerate()
            .map(|(i, g)| {
                let nm = format!(
                    "{}{}",
                    ok(&g["index"]).map_or(String::new(), |x| format!("GPU {} ", n(x))),
                    names.get(i).filter(|x| !x.is_empty()).map_or("GPU", |x| x.as_str())
                );
                match (okp(&g["mem_total"]), ok(&g["mem_used"])) {
                    (Some(t), Some(u)) => format!("{nm} ({} of {} GiB used{})", gib(u), gib(t), parts(g)),
                    _ => nm,
                }
            })
            .collect(),
    };
    let missing = match &src.machine {
        Err(e) => format!(" (the machine's own list could not be read: {e})"),
        _ => String::new(),
    };
    if cards.is_empty() {
        return src.machine.as_ref().err().map(|e| format!("GPUs: could not be read ({e})"));
    }
    Some(format!("GPUs ({}){missing}: {}", cards.len(), cards.join("; ")))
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
                let extra: Vec<String> = e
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

/// The live-state text the model reads: the console's snapshot of the state frame, every card the machine has, and
/// every model the config names or the models folder holds.
pub fn snapshot(src: &Sources, chat: &str, time: &str) -> String {
    let frame = &src.frame;
    let mut l = vec![format!("Live server state (as of {time})")];
    if !frame.is_object() {
        l.push("The engine is not running.".into());
        l.extend(gpu_line(src));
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
    l.extend(gpu_line(src));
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
                c["text"].as_str().unwrap_or("").trim_end()
            )
        }
        Err(e) => format!("Config file: could not be read ({e})"),
    };
    let cli = match &src.server {
        Ok(s) => match s["command"].as_array() {
            Some(a) => format!("Command line: {}", a.iter().map(|w| word(&txt_any(w))).collect::<Vec<_>>().join(" ")),
            None => "Command line: none, the engine is not running.".to_string(),
        },
        Err(e) => format!("Command line: could not be read ({e})"),
    };
    [snap.to_string(), c, cli].join("\n\n")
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

/// The live state Salty's every question carries in its system prompt, so facts about the server never wait on a tool
/// call: the snapshot without the config file, which stays in live_state.
pub async fn state_block(app: &App, ep: &Endpoint, chat: &str, tz_min: i32) -> String {
    snapshot(&gather(app, ep).await, chat, &crate::app::clock(tz_min))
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
        "search_docs" => Ok(search_text(&app.docs_search(Some(ep), a["query"].as_str().unwrap_or(""), asked).await?)),
        "read_doc" => {
            let v =
                app.docs_read(Some(ep), a["path"].as_str().unwrap_or(""), a["section"].as_str().unwrap_or("")).await?;
            Ok(v["content"].as_str().map(String::from).unwrap_or_else(|| v.to_string()))
        }
        other => Ok(format!("Error: no tool named {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
            machine: Err("HTTP 401".into()),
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
            "GPUs (1) (the machine's own list could not be read: HTTP 401): GPU 0 RTX 5060 Ti (8.0 of 16.0 GiB used)",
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
                "Live server state (as of t)\nThe engine is not running.\nGPUs: could not be read (HTTP 401)"
            ),
            "{stopped}"
        );
        assert!(stopped.contains("- qwen4: pack /m/q.basalt, not loaded (the engine is stopped)"), "{stopped}");
    }

    #[test]
    fn live_state_adds_the_config_and_command_line_or_says_why_not() {
        let src = Sources {
            frame: Value::Null,
            machine: Ok(json!({"gpus": []})),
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

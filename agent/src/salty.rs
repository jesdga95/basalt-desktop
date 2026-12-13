//! Salty's tools: live_state is the engine's state frame (from the machine's Manager) plus its config; search_docs and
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

/// The live-state text the model reads: the console's snapshot of the state frame.
pub fn snapshot(frame: &Value, chat: &str, time: &str) -> String {
    let mut l = vec![format!("Live server state (as of {time})")];
    if !frame.is_object() {
        l.push("The engine is not running.".into());
        return l.join("\n");
    }
    let (eng, live, best, hw, st) =
        (&frame["engine"], &frame["live"], &frame["best"], &frame["hardware"], &frame["hardware_static"]);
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
    let strip = |s: String| {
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
    };
    let names: Vec<String> =
        st["gpus"].as_array().map(|a| a.iter().map(|g| strip(txt(&g["name"]))).collect()).unwrap_or_default();
    let gp: Vec<String> = hw["gpus"]
        .as_array()
        .map(|a| {
            a.iter()
                .enumerate()
                .map(|(i, g)| {
                    let nm = format!(
                        "{}{}",
                        ok(&g["index"]).map_or(String::new(), |x| format!("GPU {} ", n(x))),
                        names.get(i).filter(|x| !x.is_empty()).map_or("GPU", |x| x.as_str())
                    );
                    let vp = &g["vram_parts"];
                    let parts = if vp.is_object() {
                        [
                            ok(&vp["experts"]).map(|x| format!("experts {}", gib(x))),
                            ok(&vp["kv"]).map(|x| format!("KV cache {}", gib(x))),
                        ]
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>()
                        .join(", ")
                    } else {
                        String::new()
                    };
                    match (okp(&g["mem_total"]), ok(&g["mem_used"])) {
                        (Some(t), Some(u)) => format!(
                            "{nm} ({} of {} GiB VRAM used{})",
                            gib(u),
                            gib(t),
                            if parts.is_empty() { String::new() } else { format!(", of which {parts} GiB") }
                        ),
                        _ => nm,
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    if !gp.is_empty() {
        l.push(format!("GPUs ({}): {}", gp.len(), gp.join("; ")));
    }
    if !chat.is_empty() {
        l.push(format!("The chat talks to: {chat}"));
    }
    let models: Vec<&Value> = frame["models"]
        .as_array()
        .map(|a| a.iter().filter(|m| !txt(&m["id"]).is_empty()).collect())
        .unwrap_or_default();
    let others: Vec<&&Value> = models.iter().filter(|m| m["id"] != eng["model"]).collect();
    if !others.is_empty() {
        l.push("Other configured models:".into());
        for m in others {
            l.push(format!(
                "- {}: {}{}",
                txt(&m["id"]),
                model_status(m),
                okp(&m["context_length"]).map_or(String::new(), |c| format!(", context {}", n(c)))
            ));
        }
    }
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

/// live_state's answer: the snapshot, the config file as written and the command line from /api/salty/config.
pub fn live_state(snap: &str, cfg: &Value) -> String {
    let word = |w: &str| {
        if w.contains(|c: char| c.is_whitespace() || c == '"' || c == '\'') {
            json!(w).to_string()
        } else {
            w.to_string()
        }
    };
    let cli = match cfg["command_line"].as_array() {
        Some(a) => format!(
            "Command line: {}",
            if a.is_empty() {
                "(no flags)".to_string()
            } else {
                a.iter().map(|w| word(&txt_any(w))).collect::<Vec<_>>().join(" ")
            }
        ),
        None => String::new(),
    };
    let c = if cfg["config"].is_object() {
        let p = txt(&cfg["config_path"]);
        format!(
            "Config file{}, as written:\n{}",
            if p.is_empty() { String::new() } else { format!(" {p}") },
            cfg["config"]
        )
    } else if !cli.is_empty() {
        "Started without a config file.".to_string()
    } else {
        let e = txt(&cfg["error"]);
        format!("Server settings: not available ({})", if e.is_empty() { "unknown" } else { &e })
    };
    [snap.to_string(), c, cli].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join("\n\n")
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

/// One Salty tool call.
pub async fn exec(
    app: &App,
    ep: Option<&Endpoint>,
    chat: &str,
    tz_min: i32,
    name: &str,
    a: &Value,
) -> Result<String, String> {
    match name {
        "live_state" => {
            let Some(ep) = ep else { return Ok("No server is paired yet, so there is no live state to read.".into()) };
            let cfg = request(&app.clients, ep, reqwest::Method::GET, "/api/salty/config", None)
                .await
                .unwrap_or_else(|e| json!({"error": e}));
            let frame =
                request(&app.clients, ep, reqwest::Method::GET, "/m/v1/state", None).await.unwrap_or(Value::Null);
            Ok(live_state(&snapshot(&frame, chat, &crate::app::clock(tz_min)), &cfg))
        }
        "search_docs" => Ok(search_text(&app.docs_search(ep, a["query"].as_str().unwrap_or("")).await?)),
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
        let s = snapshot(&f, "qwen4", "10:00:00");
        for want in [
            "Live server state (as of 10:00:00)",
            "Basalt: 1.2, commit abc",
            "GPUs (1): GPU 0 RTX 5060 Ti (8.0 of 16.0 GiB VRAM used)",
            "The chat talks to: qwen4",
            "- big: failed (oom), context 4096",
            "Loaded model: qwen4 (Q4)",
            "Context and slots: context 32768 tokens, 2 slots (1 busy)",
            "Decode: recent 123.5 tok/s",
            "Last prompt: 1000 tokens, 50% cached",
        ] {
            assert!(s.contains(want), "{want}\n{s}");
        }
        assert_eq!(snapshot(&Value::Null, "", "t"), "Live server state (as of t)\nThe engine is not running.");
    }

    #[test]
    fn live_state_adds_the_config_and_command_line() {
        let cfg =
            json!({"config": {"models": []}, "config_path": "/c.json", "command_line": ["serve", "--name", "a b"]});
        let t = live_state("S", &cfg);
        assert_eq!(t, "S\n\nConfig file /c.json, as written:\n{\"models\":[]}\n\nCommand line: serve --name \"a b\"");
        assert!(live_state("S", &json!({"error": "down"})).contains("not available (down)"));
        assert_eq!(search_text(&json!({})), "No matching documentation sections.");
    }
}

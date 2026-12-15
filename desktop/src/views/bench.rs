//! The benchmark: the rig's four fixtures in their fixed order (conv, struct, prose, prefill), the same
//! payloads, filler and figures as the server dashboard's (bench.sh/bench.js, ported from `app/src/renderer/bench.ts`).
//! The Electron page draws the result as a shareable canvas card; here the figures are drawn as text rows
//! (the card image and its copy/save are not ported), and the last result is kept in `bench.json`.

use std::collections::HashMap;
use std::time::Instant;

use gpui::Context;
use serde_json::{json, Value};

use crate::app::{BasaltApp, Pending};

pub const BENCH_ORDER: [&str; 4] = ["conv", "struct", "prose", "prefill"];

const PROMPTS: [(&str, &str, u64, f64); 3] = [
    ("conv", "Explain how a B-tree differs from an LSM tree, with a worked example of each. About 600 words.", 1200, 0.6),
    (
        "struct",
        "Output a JSON array of 200 objects, no prose, no fence. Keys in order: \"id\" (1..200), \"name\" (\"item_\"+id), \"category\" (cycle alpha,beta,gamma,delta), \"value\" (id*7), \"active\" (true if id even), \"tags\" ([\"t1\",\"t2\"]). Start with [ end with ].",
        8192,
        0.0,
    ),
    ("prose", "Write an essay on the Odyssey.", 1200, 0.6),
];

const FILLER_CHARS: usize = 32700;

fn bench_filler(chars: usize) -> String {
    // JS Math.imul semantics on i32.
    let mut a: i32 = 20260910;
    let rnd = |a: &mut i32| -> f64 {
        *a |= 0;
        *a = a.wrapping_add(0x6D2B79F5);
        let mut t = (*a ^ ((*a as u32) >> 15) as i32).wrapping_mul(*a | 1);
        t = (t.wrapping_add((t ^ (((t as u32) >> 7) as i32)).wrapping_mul(t | 61))) ^ t;
        (((t ^ (((t as u32) >> 14) as i32)) as u32) as f64) / 4294967296.0
    };
    let syl = [
        "ba", "ko", "ne", "tri", "su", "mx", "dh", "ra", "qu", "li", "vo", "ze", "pro", "net", "sync", "dat", "mon",
        "gw", "ssl", "rpc", "ftp", "smt", "ldap", "ntp", "x11",
    ];
    let words = [
        "service", "gateway", "remote", "control", "protocol", "server", "agent", "daemon", "transfer", "session",
        "monitor", "relay", "name", "mail", "port", "bridge", "access", "message", "registry", "channel",
    ];
    fn pick<'a>(r: f64, list: &'a [&'a str]) -> &'a str {
        list[(r * list.len() as f64) as usize % list.len()]
    }
    let mut out = String::new();
    while out.len() < chars {
        let mut name = String::new();
        for _ in 0..3 + (rnd(&mut a) * 3.0) as usize {
            name.push_str(pick(rnd(&mut a), &syl));
        }
        let port = 1 + (rnd(&mut a) * 65535.0) as u64;
        let proto = if rnd(&mut a) < 0.5 { "tcp" } else { "udp" };
        out.push_str(&format!("{name}\t\t{port}/{proto}\t\t# {}", pick(rnd(&mut a), &words)));
        if rnd(&mut a) < 0.5 {
            out.push_str(&format!(" {}", pick(rnd(&mut a), &words)));
        }
        out.push('\n');
    }
    out.truncate(chars);
    out
}

pub fn bench_body(id: &str, model: &str, nonce: u64) -> Value {
    if id == "prefill" {
        return json!({
            "model": model,
            "messages": [{"role": "user", "content": format!("Document {nonce}:\n{}\n\nIn one sentence, what is this document?", bench_filler(FILLER_CHARS))}],
            "max_tokens": 32,
            "temperature": 0,
            "chat_template_kwargs": {"enable_thinking": false},
        });
    }
    let (_, prompt, max_tokens, temperature) =
        PROMPTS.iter().find(|(n, _, _, _)| *n == id).copied().unwrap_or(PROMPTS[0]);
    json!({
        "model": model,
        "messages": [{"role": "user", "content": prompt}],
        "max_tokens": max_tokens,
        "temperature": temperature,
        "chat_template_kwargs": {"enable_thinking": false},
    })
}

fn num(v: &Value) -> Option<f64> {
    v.as_f64().filter(|f| f.is_finite() && *f > 0.0)
}

/// One response's figures: the server's `timings` when it has them; per field, else usage over the wall clock.
pub fn bench_timings(resp: &Value, wall_ms: f64) -> Option<Value> {
    let t = resp.get("timings").cloned().unwrap_or(Value::Null);
    let u = resp.get("usage").cloned().unwrap_or(Value::Null);
    let mut est = false;
    let take = |v: Option<f64>, fb: f64, est: &mut bool| match v {
        Some(x) => x,
        None => {
            *est = true;
            fb
        }
    };
    let s = wall_ms / 1000.0;
    let n = num(&t["predicted_n"]).or_else(|| num(&u["completion_tokens"])).unwrap_or(0.0);
    let prompt_n = num(&t["prompt_n"]).or_else(|| num(&u["prompt_tokens"])).unwrap_or(0.0);
    if n == 0.0 && prompt_n == 0.0 {
        return None;
    }
    let tps = {
        let fb = if n > 0.0 && s > 0.0 { n / s } else { 0.0 };
        take(num(&t["predicted_per_second"]), fb, &mut est)
    };
    let prompt_tps = {
        let fb = if prompt_n > 0.0 && s > 0.0 { prompt_n / s } else { 0.0 };
        take(num(&t["prompt_per_second"]), fb, &mut est)
    };
    let draft_n = num(&t["draft_n"]).unwrap_or(0.0);
    let accepted = t["draft_n_accepted"].as_f64().unwrap_or(0.0);
    let spec = if draft_n > 0.0 && n > accepted {
        Some(json!({"acc": 100.0 * accepted / draft_n, "len": n / (n - accepted)}))
    } else {
        None
    };
    let est = est || resp.get("timings").is_none();
    Some(json!({
        "n": n, "tps": tps, "promptN": prompt_n, "promptTps": prompt_tps,
        "draftN": draft_n, "accepted": accepted, "spec": spec, "est": est,
    }))
}

pub fn bench_row(id: &str, t: &Value) -> Value {
    if id == "prefill" {
        json!({"tps": t["promptTps"], "n": t["promptN"], "est": t["est"]})
    } else {
        json!({
            "tps": t["tps"], "n": t["n"],
            "acc": t["spec"]["acc"],
            "len": t["spec"]["len"],
            "est": t["est"],
        })
    }
}

fn short_gpu(s: &str) -> String {
    let s = s.strip_prefix("NVIDIA ").unwrap_or(s);
    let s = s.strip_prefix("GeForce ").unwrap_or(s);
    s.trim().to_string()
}

fn short_cpu(s: &str) -> String {
    let s = s.replace("(R)", "").replace("(TM)", "");
    let s = s.replace(" Processor", "");
    if let Some(at) = s.find(" CPU @") {
        s[..at].trim().to_string()
    } else {
        s.trim().to_string()
    }
}

/// What the result shows about the rig, read from the engine's state frame.
pub struct RigInfo {
    pub model: String,
    pub ready: bool,
    pub busy: bool,
    pub gpu: String,
    pub cpu: String,
    pub build: String,
}

pub fn rig(frame: &Value, loaded: &str) -> RigInfo {
    let gpu = frame["hardware_static"]["gpus"]
        .as_array()
        .map(|gs| {
            gs.iter()
                .filter_map(|g| g["name"].as_str())
                .map(short_gpu)
                .filter(|g| !g.is_empty())
                .collect::<Vec<_>>()
                .join(" + ")
        })
        .unwrap_or_default();
    let ram_total = frame["hardware"]["ram_total"].as_f64().unwrap_or(0.0);
    let ram = if ram_total > 0.0 {
        format!("{} GB RAM", (ram_total / 1024f64.powi(3)).round() as i64)
    } else {
        String::new()
    };
    let cpu_name = frame["hardware_static"]["cpu_name"].as_str().unwrap_or_default();
    let cpu = [short_cpu(cpu_name), ram].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("  /  ");
    let live_state = frame["live"]["state"].as_str().unwrap_or_default();
    let queued = frame["live"]["queued"].as_f64().unwrap_or(0.0);
    let slots_active = frame["live"]["slots"]["active"].as_f64().unwrap_or(0.0);
    let busy = matches!(live_state, "reading" | "generating" | "loading") || queued > 0.0 || slots_active > 0.0;
    let build = {
        let version = frame["engine"]["version"].as_str().unwrap_or_default();
        let commit = frame["engine"]["commit"].as_str().unwrap_or_default();
        let v = if version.starts_with('v') {
            version.to_string()
        } else if version.is_empty() {
            String::new()
        } else {
            format!("v{version}")
        };
        [v, if commit.is_empty() || commit == "unknown" { String::new() } else { commit.to_string() }]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · ")
    };
    RigInfo { model: loaded.to_string(), ready: !loaded.is_empty() && live_state != "asleep", busy, gpu, cpu, build }
}

#[derive(Debug)]
pub struct BenchRun {
    pub model: String,
    pub gpu: String,
    pub cpu: String,
    pub build: String,
    pub rows: HashMap<String, Value>,
    pub current: String,
    pub started: Instant,
    pub tag: u64,
}

impl BasaltApp {
    pub fn load_bench_last(&mut self) {
        let path = self.user_data.join("bench.json");
        if let Ok(text) = std::fs::read_to_string(&path) {
            if let Ok(v) = serde_json::from_str::<Value>(&text) {
                self.bench_last = Some(v);
            }
        }
    }

    pub fn start_bench(&mut self, cx: &mut Context<Self>) {
        let Some(frame) = self.frame.clone() else {
            self.toast("No model to measure: the engine is not answering.", false);
            return;
        };
        let loaded = self.loaded_model();
        let rig = rig(&frame, &loaded);
        if !rig.ready {
            self.toast("No model to measure. Load a model first; the benchmark runs against it.", false);
            return;
        }
        if rig.busy {
            self.toast("The engine is busy. Let the current reply finish, then run the benchmark: it measures the engine alone.", false);
            return;
        }
        if self.confirm.as_deref() != Some("bench-run") {
            self.confirm = Some("bench-run".into());
            self.toast(format!("Press Run benchmark again to measure {loaded} (conversation, structured JSON, prose, and a 16K-token prompt; about a minute)."), false);
            cx.notify();
            return;
        }
        self.confirm = None;
        self.bench = Some(BenchRun {
            model: rig.model,
            gpu: rig.gpu,
            cpu: rig.cpu,
            build: rig.build,
            rows: HashMap::new(),
            current: BENCH_ORDER[0].to_string(),
            started: Instant::now(),
            tag: 0,
        });
        self.send_next_fixture(cx);
        cx.notify();
    }

    fn send_next_fixture(&mut self, cx: &mut Context<Self>) {
        let Some(run) = &self.bench else { return };
        let fixture = run.current.clone();
        let model = run.model.clone();
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let body = bench_body(&fixture, &model, nonce);
        let tag = self.manager_request(Pending::Bench(fixture), "POST", "/v1/chat/completions", Some(body));
        if let Some(run) = &mut self.bench {
            run.tag = tag;
            run.started = Instant::now();
        }
        let _ = cx;
    }

    pub fn cancel_bench(&mut self, cx: &mut Context<Self>) {
        if let Some(run) = self.bench.take() {
            if run.tag != 0 {
                let _ = self.cmd.send(crate::service::Cmd::CancelManagerRequest { tag: run.tag });
            }
            self.toast("Benchmark stopped.", false);
        }
        cx.notify();
    }

    /// One fixture's answer landed: record its row and send the next, or finish and save the result.
    pub fn bench_reply(&mut self, fixture: &str, result: Result<Value, String>, cx: &mut Context<Self>) {
        let Some(run) = &mut self.bench else { return };
        if run.current != fixture {
            return;
        }
        let wall_ms = run.started.elapsed().as_secs_f64() * 1000.0;
        let model = run.model.clone();
        match result {
            Ok(resp) => {
                let Some(t) = bench_timings(&resp, wall_ms) else {
                    self.bench = None;
                    self.toast("The benchmark stopped: the engine answered with no tokens.", false);
                    cx.notify();
                    return;
                };
                let row = bench_row(fixture, &t);
                run.rows.insert(fixture.to_string(), row);
                let next = BENCH_ORDER.iter().position(|f| *f == fixture).map(|i| i + 1).unwrap_or(4);
                if next >= BENCH_ORDER.len() {
                    let rows: serde_json::Map<String, Value> =
                        run.rows.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
                    let result = json!({
                        "model": model,
                        "gpu": run.gpu.clone(),
                        "cpu": run.cpu.clone(),
                        "build": run.build.clone(),
                        "rows": rows,
                        "at": std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0),
                    });
                    let _ = std::fs::write(
                        self.user_data.join("bench.json"),
                        serde_json::to_string(&result).unwrap_or_default(),
                    );
                    self.bench_last = Some(result);
                    self.bench = None;
                    self.toast("Benchmark done.", true);
                } else {
                    run.current = BENCH_ORDER[next].to_string();
                    let model2 = run.model.clone();
                    let _ = model2;
                    self.send_next_fixture(cx);
                }
            }
            Err(e) => {
                self.bench = None;
                self.toast(format!("The benchmark stopped: {e}"), false);
            }
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filler_length_and_timings() {
        assert_eq!(bench_filler(32700).chars().count(), 32700);
        let resp = json!({"timings": {"predicted_n": 100, "predicted_per_second": 50.0, "prompt_n": 10, "prompt_per_second": 200.0, "draft_n": 80, "draft_n_accepted": 40}, "usage": {}});
        let t = bench_timings(&resp, 2000.0).unwrap();
        assert_eq!(t["tps"], 50.0);
        assert_eq!(t["spec"]["acc"], 50.0);
        let row = bench_row("conv", &t);
        assert_eq!(row["acc"], 50.0);
        let none = bench_timings(&json!({"usage": {}}), 100.0);
        assert!(none.is_none());
    }

    #[test]
    fn payload_shapes() {
        let b = bench_body("struct", "my-model", 7);
        assert_eq!(b["model"], "my-model");
        assert_eq!(b["max_tokens"], 8192);
        let p = bench_body("prefill", "m", 42);
        assert!(p["messages"][0]["content"].as_str().unwrap().starts_with("Document 42:"));
    }
}

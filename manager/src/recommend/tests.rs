use super::*;
use crate::hw::Gpu;
use std::sync::Mutex;

const CATALOG: &str = include_str!("../testdata/models.json");
const GIB: f64 = 1073741824.0;

fn catalog() -> Value {
    serde_json::from_str(CATALOG).unwrap()
}

fn machine(gpus: &[(u64, &str)], ram_free_gib: u64) -> Machine {
    Machine {
        os: "linux".into(),
        os_name: String::new(),
        arch: "x64".into(),
        glibc: None,
        cpu: String::new(),
        cores: 1,
        ram_mib: ram_free_gib * 1024,
        ram_free_mib: ram_free_gib * 1024,
        disks: vec![],
        gpus: gpus
            .iter()
            .enumerate()
            .map(|(i, (v, sm))| Gpu {
                index: i as u32,
                name: format!("NVIDIA GeForce g{i}"),
                sm: sm.to_string(),
                vram_mib: *v,
                used_mib: 0,
            })
            .collect(),
        driver: None,
        cuda: None,
        problems: vec![],
    }
}

/// What a model takes of a machine, as the engine's plan would find it: every weight (`resident`), the weights without
/// the routed experts (`dense`), and the bytes a position takes with each KV format.
struct Spec {
    resident_gib: f64,
    dense_gib: f64,
    per_token: fn(&str) -> f64,
    moe: bool,
}

fn per_token(kv: &str) -> f64 {
    match kv {
        "fp16" | "f32" => 55000.0,
        "int8" => 27500.0,
        "fp8" => 16384.0,
        _ => 9000.0,
    }
}

fn spec(id: &str, moe: bool) -> Spec {
    match id {
        "Gemma-4-12B" => Spec { resident_gib: 11.5, dense_gib: 11.5, per_token, moe: false },
        "Qwen4-35B-A3B" => Spec { resident_gib: 22.0, dense_gib: 1.4, per_token, moe: true },
        "Qwen3.8-27B" => Spec { resident_gib: 19.7, dense_gib: 19.7, per_token, moe: false },
        "Qwen3.6-35B-A3B" => Spec { resident_gib: 21.1, dense_gib: 21.1, per_token, moe: false },
        _ if moe => Spec { resident_gib: 150.0, dense_gib: 3.0, per_token, moe: true },
        _ => Spec { resident_gib: 22.0, dense_gib: 22.0, per_token, moe: false },
    }
}

const RUNTIME_GIB: f64 = 1.5;
const LIMIT: f64 = 1048576.0;

/// The engine's plan (as fit.rs `answer` hands it on) of a model with an entry, on one card of `card_mib` and `ram_gib`.
fn answer(id: &str, moe: bool, entry: &Value, card_mib: u64, ram_gib: f64) -> Value {
    let s = spec(id, moe);
    let card = card_mib as f64 / 1024.0;
    let kv = entry["kv"].as_str().unwrap_or("fp16");
    let ctx = entry["max-context"].as_f64().unwrap_or(8192.0);
    let kv_gib = |kv: &str, ctx: f64| (s.per_token)(kv) * ctx / GIB;
    let free_for =
        |held: f64, kv: &str| (((card - held - RUNTIME_GIB) * GIB / (s.per_token)(kv)).floor()).clamp(0., LIMIT) as u64;
    let on_card = s.resident_gib + kv_gib(kv, ctx) + RUNTIME_GIB;
    let (verdict, used, host) = if on_card <= card {
        ("fits", on_card, 1.0)
    } else if s.moe
        && s.dense_gib + kv_gib(kv, ctx) + RUNTIME_GIB <= card
        && s.resident_gib - (card - kv_gib(kv, ctx) - RUNTIME_GIB) + 1.0 <= ram_gib
    {
        ("ram", card - 0.2, s.resident_gib - (card - kv_gib(kv, ctx) - RUNTIME_GIB) + 1.0)
    } else {
        ("no", on_card.min(card), 1.0)
    };
    let largest = |kv: &str| json!({"fits": free_for(s.resident_gib, kv), "starts": if s.moe { free_for(s.dense_gib, kv) } else { free_for(s.resident_gib, kv) }});
    json!({
        "memory": {
            "kv": kv, "context": ctx as u64, "verdict": verdict, "why": "",
            "cards": [{"device": 0, "role": "main", "free": card_mib * 1048576, "total": card_mib * 1048576,
                       "used": (used * GIB) as u64, "kv": {"per_token": (s.per_token)(kv) as u64}}],
            "host": {"total": (host * GIB) as u64, "available": (ram_gib * GIB) as u64},
            "largest_context": {"fp16": largest("fp16"), "int8": largest("int8"), "fp8": largest("fp8"), "nvfp4": largest("nvfp4")},
        },
        "reason": null, "error": "", "kv": {"supported": ["fp16", "int8", "fp8", "nvfp4"]},
    })
}

struct Run {
    plans: Mutex<Vec<(String, Value)>>,
}

async fn recommend(m: &Machine, speeds: &[Speed], limit: usize) -> (Vec<Setup>, Run) {
    let cat = catalog();
    let moe: HashMap<String, bool> = cat["models"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (e["id"].as_str().unwrap().to_string(), e["type"] == "moe"))
        .collect();
    let run = Run { plans: Mutex::new(Vec::new()) };
    let (card, ram) = (m.gpus[0].vram_mib, m.ram_free_mib as f64 / 1024.0);
    let out = setups_of(
        m,
        &cat,
        speeds,
        limit,
        |c: Candidate| {
            let bytes = (spec(&c.id, moe[&c.id]).resident_gib * GIB) as u64;
            async move { Some(bytes) }
        },
        |c: Candidate, entry: Value| {
            run.plans.lock().unwrap().push((c.id.clone(), entry.clone()));
            let plan = answer(&c.id, moe[&c.id], &entry, card, ram);
            let file = format!("{}-NVFP4.basalt", c.id);
            async move { Ok(Planned { plan, file, bytes: 20 << 30 }) }
        },
    )
    .await;
    (out, run)
}

fn of<'a>(s: &'a [Setup], id: &str) -> &'a Setup {
    s.iter()
        .find(|x| x.model == id)
        .unwrap_or_else(|| panic!("no setup for {id}: {:?}", s.iter().map(|x| &x.model).collect::<Vec<_>>()))
}

#[tokio::test]
async fn gemma_4_12b_on_a_16_gb_card_gets_a_setup_the_engine_starts() {
    let m = machine(&[(16311, "12.0")], 64);
    let (s, _) = recommend(&m, &[], PLANNED).await;
    let g = of(&s, "Gemma-4-12B");
    // the fp16 KV the old table asked for (64K tokens) needs more than the card has; fp8 at 131,072 starts
    assert_eq!(g.entry, json!({"gpu": "0", "kv": "fp8", "max-context": 131072}));
    assert_eq!(g.fit, "vram");
    let again = answer("Gemma-4-12B", false, &g.entry, 16311, 64.0);
    assert_eq!(again["memory"]["verdict"], "fits");
    let old = answer("Gemma-4-12B", false, &json!({"kv": "fp16", "max-context": 65536}), 16311, 64.0);
    assert_eq!(old["memory"]["verdict"], "no", "the setup the old table gave did not start");
}

#[tokio::test]
async fn a_16_gb_card_puts_what_sits_on_it_ahead_of_experts_in_ram() {
    let m = machine(&[(16311, "12.0")], 64);
    let (s, _) = recommend(&m, &[], PLANNED).await;
    assert!(
        s[0].recommended && s[0].fit == "vram" && s[0].model == "Gemma-4-12B",
        "{:?}",
        s.iter().map(|x| (&x.model, &x.fit)).collect::<Vec<_>>()
    );
    let q = of(&s, "Qwen4-35B-A3B");
    assert_eq!((q.fit.as_str(), q.entry["kv"].as_str()), ("ram", Some("int8")));
    assert!(q.ram_gib > 0 && q.entry["max-context"].as_u64().unwrap() >= FLOOR_CONTEXT);
    let tiers: Vec<_> = s.iter().map(|x| x.fit.as_str()).collect();
    let rank = |t: &&str| ["vram", "ram", "no"].iter().position(|x| x == t).unwrap();
    assert!(tiers.windows(2).all(|w| rank(&w[0]) <= rank(&w[1])), "{tiers:?}");
    // with little RAM Qwen4 does not start, and is not offered as fitting
    let (s, _) = recommend(&machine(&[(16311, "12.0")], 8), &[], PLANNED).await;
    let q = of(&s, "Qwen4-35B-A3B");
    assert!(q.fit == "no" && q.entry.as_object().unwrap().is_empty() && !q.fit_note.is_empty());
    assert_eq!(s[0].model, "Gemma-4-12B");
}

#[tokio::test]
async fn a_32_gb_card_holds_qwen4_and_takes_the_guides_context() {
    let m = machine(&[(32607, "12.0")], 96);
    let (s, run) = recommend(&m, &[], PLANNED).await;
    assert_eq!((s[0].model.as_str(), s[0].fit.as_str()), ("Qwen4-35B-A3B", "vram"));
    assert_eq!(s[0].entry, json!({"gpu": "0", "kv": "int8", "max-context": 262144}));
    assert!(s[0].recommended && s[0].why.contains("262144"), "{}", s[0].why);
    for setup in &s {
        let keys: Vec<_> = setup.entry.as_object().unwrap().keys().collect();
        assert_eq!(keys, setup.reasons.as_object().unwrap().keys().collect::<Vec<_>>(), "a reason for every key");
    }
    // one plan each for the best five, a second only where the settings differ from what was asked
    let plans = run.plans.lock().unwrap();
    let mut firsts = plans.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>();
    firsts.sort();
    firsts.dedup();
    assert!(firsts.len() <= PLANNED && plans.len() <= 2 * PLANNED, "{} plans", plans.len());
}

#[test]
fn settings_come_from_the_first_format_that_starts_the_floor() {
    let c = Candidate {
        id: "m".into(),
        name: "m".into(),
        guide: "m.md".into(),
        max_context: 262144,
        experts_in_ram: false,
        kv: vec!["fp16".into(), "int8".into()],
        context: 262144,
    };
    let plan = |fp16: u64, int8: u64| json!({"memory": {"largest_context": {"fp16": {"starts": fp16}, "int8": {"starts": int8}}}, "kv": {"supported": ["fp16", "int8"]}});
    assert_eq!(choose(&c, &plan(300000, 900000)), Some(("fp16".into(), 262144)));
    assert_eq!(choose(&c, &plan(20000, 70000)), Some(("int8".into(), 65536)), "below 32,768 the next format");
    assert_eq!(choose(&c, &plan(20000, 30000)), None);
    // the engine's list for this pack leaves out a format
    let narrow = json!({"memory": {"largest_context": {"fp16": {"starts": 99999}, "int8": {"starts": 99999}}}, "kv": {"supported": ["int8"]}});
    assert_eq!(choose(&c, &narrow), Some(("int8".into(), 65536)));
    let short = Candidate { max_context: 40000, ..c };
    assert_eq!(
        choose(&short, &plan(300000, 300000)),
        Some(("fp16".into(), 32768)),
        "the model's own limit, rounded down"
    );
}

#[tokio::test]
async fn every_model_with_a_pack_gets_a_setup_from_a_plan() {
    let m = machine(&[(32607, "12.0")], 192);
    let (s, run) = recommend(&m, &[], 99).await;
    let cat = catalog();
    let packed: Vec<&str> = cat["models"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["pack"].is_string())
        .map(|e| e["id"].as_str().unwrap())
        .collect();
    assert!(packed.len() >= 12, "{packed:?}");
    for id in &packed {
        let setup = of(&s, id);
        let e = cat["models"].as_array().unwrap().iter().find(|e| e["id"] == *id).unwrap();
        assert!(setup.fit != "no", "{id}: {}", setup.fit_note);
        assert!(e["recommend"]["kv"].as_array().unwrap().contains(&setup.entry["kv"]), "{id}");
        assert!(setup.entry["max-context"].as_u64().unwrap() <= e["maxContext"].as_u64().unwrap(), "{id}");
        assert!(run.plans.lock().unwrap().iter().any(|(p, _)| p == id), "{id} was planned");
        assert!(setup.source.starts_with("models/") && !setup.reasons["max-context"].as_str().unwrap().is_empty());
    }
    assert_eq!(s.len(), packed.len());
}

#[tokio::test]
async fn a_measured_speed_orders_models_on_the_card_and_shows_only_when_measured() {
    let m = machine(&[(32607, "12.0")], 96);
    let speed = |model: &str, quant: &str, tps: u32| Speed {
        model: model.to_lowercase(),
        quant: quant.into(),
        card: card_key("g0"),
        tps,
        runs: 3,
    };
    let (s, _) = recommend(&m, &[], PLANNED).await;
    assert!(s.iter().all(|x| x.speed_tps.is_none() && !x.measured), "no runs, no number");
    assert_eq!(s[0].model, "Qwen4-35B-A3B");
    // a speed for another quant, or another card, is not used
    let other = [
        speed("Qwen3.8-27B", "MXFP8", 900),
        Speed { card: card_key("RTX 5090"), ..speed("Qwen3.8-27B", "NVFP4", 900) },
    ];
    let (s, _) = recommend(&m, &other, PLANNED).await;
    assert!(s.iter().all(|x| x.speed_tps.is_none()));
    let fast = [speed("Qwen3.8-27B", "NVFP4", 300), speed("Qwen4-35B-A3B", "NVFP4", 200)];
    let (s, _) = recommend(&m, &fast, PLANNED).await;
    assert_eq!((s[0].model.as_str(), s[0].speed_tps, s[0].measured), ("Qwen3.8-27B", Some(300), true));
    assert!(s[0].why.contains("up to 300 tokens a second"), "{}", s[0].why);
    assert_eq!(of(&s, "Qwen4-35B-A3B").speed_tps, Some(200));
}

#[tokio::test]
async fn a_pack_that_cannot_fit_the_card_and_the_ram_is_not_planned() {
    let m = machine(&[(16311, "12.0")], 32);
    let cat = catalog();
    let plans = Mutex::new(Vec::new());
    let out = setups_of(
        &m,
        &cat,
        &[],
        PLANNED,
        |c: Candidate| {
            let big = c.id != "Gemma-4-12B" && c.id != "Qwen4-35B-A3B";
            async move { Some(if big { 200 << 30 } else { 14 << 30 }) }
        },
        |c: Candidate, entry: Value| {
            plans.lock().unwrap().push(c.id.clone());
            let plan = answer(&c.id, c.id == "Qwen4-35B-A3B", &entry, 16311, 32.0);
            let file = format!("{}-NVFP4.basalt", c.id);
            async move { Ok(Planned { plan, file, bytes: 14 << 30 }) }
        },
    )
    .await;
    let mut asked = plans.lock().unwrap().clone();
    asked.sort();
    asked.dedup();
    assert_eq!(asked, ["Gemma-4-12B", "Qwen4-35B-A3B"]);
    assert_eq!(out.len(), 2);
}

#[test]
fn quants_are_named_as_the_runs_name_them() {
    assert_eq!(quant_of("Qwen4-35B-A3B-NVFP4.basalt"), "NVFP4");
    assert_eq!(quant_of("Gemma-4-12B-it-F8.basalt"), "FP8");
    assert_eq!(quant_of("Gemma-4-26B-A4B-it-NVFP4-F8.basalt"), "NVFP4");
    assert_eq!(quant_of("Mistral-5-Nano-Preview-MXFP4.basalt"), "MXFP4");
}

#[test]
fn an_engine_from_before_recommend_blocks_has_none_and_the_repository_catalog_does() {
    let mut old = catalog();
    for m in old["models"].as_array_mut().unwrap() {
        m.as_object_mut().unwrap().remove("recommend");
    }
    assert!(!has_recommend(&old) && has_recommend(&catalog()));
    assert!(candidates(&old).is_empty());
}

#[test]
fn candidates_are_the_catalogs_models_with_a_pack() {
    let cat = catalog();
    let with_pack = cat["models"].as_array().unwrap().iter().filter(|m| m["pack"].is_string()).count();
    assert_eq!(candidates(&cat).len(), with_pack);
    assert!(candidates(&cat).iter().all(|c| !c.kv.is_empty() && c.context <= c.max_context));
}

#[test]
fn aliases_are_the_first_word_of_the_id() {
    assert_eq!(alias("Qwen4-35B-A3B"), "qwen4");
    assert_eq!(alias("Qwen3.8-Flash-Next"), "qwen3");
    assert_eq!(alias("-"), "model");
}

#[test]
fn apply_replaces_the_same_pack_and_keeps_the_rest() {
    let s = Setup {
        title: String::new(),
        model: "Qwen4-35B-A3B".into(),
        measured: false,
        source: String::new(),
        entry: json!({"gpu": "0", "kv": "int8", "max-context": 262144}),
        reasons: json!({}),
        fit: "vram".into(),
        fit_note: String::new(),
        pack_gib: 0.,
        vram_gib: 0,
        ram_gib: 0,
        speed_tps: None,
        recommended: true,
        why: String::new(),
    };
    let cur = json!({"version": 2, "engine": {"idle-sleep": 300}, "models": [{"model": "/m/a.basalt"}, {"model": "/m/q.basalt", "kv": "fp16"}]});
    let out = apply(&cur, &s, "/m/q.basalt", "qwen4");
    assert_eq!(out["models"].as_array().unwrap().len(), 2);
    assert_eq!(out["models"][0]["kv"], "int8");
    assert_eq!(out["models"][0]["alias"], "qwen4");
    assert_eq!(out["engine"]["idle-sleep"], 300);
}

#[test]
fn setups_use_keys_and_kv_values_basalt_accepts() {
    let flags = include_str!("../testdata/flags.toml");
    for m in candidates(&catalog()) {
        for kv in &m.kv {
            assert!(
                flags
                    .lines()
                    .filter(|l| l.starts_with("kv.help") || l.starts_with("kv.doc"))
                    .any(|l| l.contains(&format!("`{kv}`")) || l.contains(&format!("--kv {kv}"))),
                "{}: kv {kv} is not in the reference",
                m.id
            );
        }
    }
    for key in ["gpu", "kv", "max-context"] {
        assert!(flags.lines().any(|l| l.starts_with(&format!("{key}.flag "))), "{key} is not a Basalt flag");
    }
}

/// The recommendation on a real engine and card, for the models of the catalog: run it with
/// `BASALT_BIN=<engine binary> BASALT_CARD=<nvidia-smi number> BASALT_CARD_MIB=<its memory> BASALT_RAM_GIB=<free RAM>
/// cargo test -p basalt-manager live_recommendation -- --ignored --nocapture`. A pack found in `BASALT_PACKS` is
/// planned in place, any other from a stub fetched by HTTP Range into `BASALT_STUBS`; `BASALT_WRAP` is a command that
/// runs the engine (for example a systemd scope) and `BASALT_RECLAIM_MIB` (`card:MiB`) counts memory another program
/// holds on a card as free (`--plan-reclaim-mib`). Prints each plan's time and the setups.
#[tokio::test]
#[ignore = "needs a Basalt engine and a card"]
async fn live_recommendation() {
    let (Ok(bin), Ok(card), Ok(mib), Ok(ram)) = (
        std::env::var("BASALT_BIN"),
        std::env::var("BASALT_CARD"),
        std::env::var("BASALT_CARD_MIB"),
        std::env::var("BASALT_RAM_GIB"),
    ) else {
        return;
    };
    let packs = std::env::var("BASALT_PACKS").ok();
    let stubs = std::path::PathBuf::from(std::env::var("BASALT_STUBS").unwrap_or_else(|_| "/tmp/basalt-stubs".into()));
    let wrap: Vec<String> =
        std::env::var("BASALT_WRAP").unwrap_or_default().split_whitespace().map(str::to_string).collect();
    let mut m = machine(&[(mib.parse().unwrap(), "12.0")], ram.parse().unwrap());
    m.gpus[0].index = card.parse().unwrap();
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let http = reqwest::Client::builder().build().unwrap();
    let cat = catalog();
    let find = |id: &str| -> Option<(std::path::PathBuf, u64)> {
        let dir = packs.as_ref()?;
        let e = std::fs::read_dir(dir).ok()?.flatten().find(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            n.starts_with(id.split('-').take(3).collect::<Vec<_>>().join("-").as_str()) && n.ends_with(".basalt")
        })?;
        Some((e.path(), e.metadata().ok()?.len()))
    };
    let log = Mutex::new(Vec::new());
    let out = setups(
        &m,
        &cat,
        &[],
        |c: Candidate| {
            let (http, local) = (http.clone(), find(&c.id));
            let url = cat["models"].as_array().unwrap().iter().find(|e| e["id"] == c.id.as_str()).unwrap()["pack"]
                .as_str()
                .unwrap()
                .to_string();
            async move {
                if let Some((_, n)) = local {
                    return Some(n);
                }
                let files = crate::models::remote_files(&http, &crate::models::repo_of(&url)?).await.ok()?;
                crate::models::pick_file(&files, &c.id).map(|f| f.size)
            }
        },
        |c: Candidate, entry: Value| {
            let (http, stubs, bin, wrap, log) = (http.clone(), stubs.clone(), bin.clone(), wrap.clone(), &log);
            let local = find(&c.id);
            let url = cat["models"].as_array().unwrap().iter().find(|e| e["id"] == c.id.as_str()).unwrap()["pack"]
                .as_str()
                .unwrap()
                .to_string();
            async move {
                let (path, file, bytes) = match local {
                    Some((p, n)) => (p.clone(), p.file_name().unwrap().to_string_lossy().into_owned(), n),
                    None => {
                        let repo = crate::models::repo_of(&url).unwrap();
                        let files = crate::models::remote_files(&http, &repo).await?;
                        let f = crate::models::pick_file(&files, &c.id).ok_or("no pack")?;
                        let u = format!("https://huggingface.co/{repo}/resolve/{}/{}", f.revision, f.file);
                        (crate::fit::stub(&http, &u, &f, &stubs).await?, f.file.clone(), f.size)
                    }
                };
                let started = std::time::Instant::now();
                let mut argv = wrap.clone();
                argv.push(bin.clone());
                let mut cmd = std::process::Command::new(&argv[0]);
                cmd.args(&argv[1..])
                    .arg("--model")
                    .arg(&path)
                    .arg("--serve")
                    .args(crate::fit::flags(&entry))
                    .arg("--gpu-plan");
                if let Ok(r) = std::env::var("BASALT_RECLAIM_MIB") {
                    cmd.arg("--plan-reclaim-mib").arg(r);
                }
                if let Some(dir) = std::path::Path::new(&bin).parent().and_then(std::path::Path::parent) {
                    cmd.current_dir(dir);
                }
                let out = cmd.output().map_err(|e| e.to_string())?;
                let text = String::from_utf8_lossy(&out.stdout).into_owned();
                let line = text.lines().rev().find(|l| l.trim_start().starts_with('{')).unwrap_or("");
                let plan =
                    crate::fit::answer(&serde_json::from_str::<Value>(line).map_err(|e| format!("{}: {e}", c.id))?);
                log.lock().unwrap().push(format!("{} {} ms  {}", c.id, started.elapsed().as_millis(), entry));
                Ok(Planned { plan, file, bytes })
            }
        },
    )
    .await;
    for l in log.lock().unwrap().iter() {
        println!("plan {l}");
    }
    for s in &out {
        println!("{} {} {} {} | {}", if s.recommended { "*" } else { " " }, s.model, s.fit, s.entry, s.fit_note);
    }
    assert!(!out.is_empty());
}

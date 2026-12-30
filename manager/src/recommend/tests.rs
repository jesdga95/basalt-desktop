use super::*;
use crate::hw::Gpu;
use std::collections::HashMap;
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
    let experts_gib = s.resident_gib - s.dense_gib;
    let experts_on_card = match verdict {
        "fits" => experts_gib,
        "ram" => (card - kv_gib(kv, ctx) - RUNTIME_GIB - s.dense_gib).clamp(0., experts_gib),
        _ => 0.0,
    };
    let largest = |kv: &str| json!({"fits": free_for(s.resident_gib, kv), "starts": if s.moe { free_for(s.dense_gib, kv) } else { free_for(s.resident_gib, kv) }});
    json!({
        "memory": {
            "kv": kv, "context": ctx as u64, "verdict": verdict, "why": "",
            "experts": {"total": if s.moe { 10240 } else { 0 }, "bytes": (experts_gib * GIB) as u64},
            "cards": [{"device": 0, "role": "main", "free": card_mib * 1048576, "total": card_mib * 1048576,
                       "used": (used * GIB) as u64, "weights": (s.dense_gib * GIB) as u64,
                       "experts": {"bytes": (experts_on_card * GIB) as u64},
                       "kv": {"per_token": (s.per_token)(kv) as u64}}],
            "host": {"total": (host * GIB) as u64, "available": (ram_gib * GIB) as u64},
            "largest_context": {"fp16": largest("fp16"), "int8": largest("int8"), "fp8": largest("fp8"), "nvfp4": largest("nvfp4")},
        },
        "reason": null, "error": "", "kv": {"supported": ["fp16", "int8", "fp8", "nvfp4"]},
    })
}

struct Run {
    plans: Mutex<Vec<(String, Value)>>,
}

/// What the helper uses for the card's bandwidth, GB/s (an RTX 5060 Ti's).
const GBPS: f64 = 448.0;

async fn recommend(m: &Machine, speeds: &[Speed]) -> (Vec<Setup>, Run) {
    recommend_with(m, speeds, Some(GBPS), true).await
}

/// `used` false: the packs do not say which share of their experts a token reads.
async fn recommend_with(m: &Machine, speeds: &[Speed], gbps: Option<f64>, used: bool) -> (Vec<Setup>, Run) {
    recommend_in(catalog(), m, speeds, gbps, used).await
}

async fn recommend_in(cat: Value, m: &Machine, speeds: &[Speed], gbps: Option<f64>, used: bool) -> (Vec<Setup>, Run) {
    let moe: HashMap<String, bool> = cat["models"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (e["id"].as_str().unwrap().to_string(), e["type"] == "moe"))
        .collect();
    let run = Run { plans: Mutex::new(Vec::new()) };
    let (card, ram) = (m.gpus[0].vram_mib, m.ram_free_mib as f64 / 1024.0);
    let out = setups(
        m,
        &cat,
        speeds,
        gbps,
        |c: Candidate| {
            let bytes = (spec(&c.id, moe[&c.id]).resident_gib * GIB) as u64;
            async move { vec![(format!("{}-NVFP4.basalt", c.id), bytes)] }
        },
        |c: Candidate, file: String, entry: Value| {
            run.plans.lock().unwrap().push((c.id.clone(), entry.clone()));
            let plan = answer(&c.id, moe[&c.id], &entry, card, ram);
            let active = (used && spec(&c.id, moe[&c.id]).moe).then_some(8.0 / 256.0);
            async move { Ok(Planned { plan, file, bytes: 20 << 30, active, expert_section: None }) }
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
    let (s, _) = recommend(&m, &[]).await;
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
async fn a_16_gb_card_ranks_by_estimated_speed_alone() {
    let m = machine(&[(16311, "12.0")], 64);
    let (s, _) = recommend(&m, &[]).await;
    // no runs: every setup that starts has an estimate and no measured speed, and they are in order of it
    let fast: Vec<_> = s.iter().filter(|x| x.fit != "no").collect();
    assert!(fast.iter().all(|x| x.speed_tps.is_none() && x.estimated_tps.is_some() && !x.measured));
    let est: Vec<_> = fast.iter().map(|x| x.estimated_tps.unwrap()).collect();
    assert!(est.windows(2).all(|w| w[0] >= w[1]), "{est:?}");
    // Qwen4 keeps most experts in RAM yet reads far fewer bytes a token than the dense 12B on the card: it is first,
    // with no priority for the model on the card or for any name
    assert!(
        s[0].recommended && s[0].model == "Qwen4-35B-A3B" && s[0].fit == "ram",
        "{:?}",
        s.iter().map(|x| (&x.model, &x.fit, x.estimated_tps)).collect::<Vec<_>>()
    );
    assert!(of(&s, "Gemma-4-12B").estimated_tps < s[0].estimated_tps);
    assert!(s[0].why.contains("estimated") && s[0].why.contains("fastest"), "{}", s[0].why);
    let q = &s[0];
    assert_eq!(q.entry["kv"], "int8");
    assert!(q.ram_gib > 0 && q.entry["max-context"].as_u64().unwrap() >= FLOOR_CONTEXT);
    // setups that do not start come last
    let tiers: Vec<_> = s.iter().map(|x| x.fit == "no").collect();
    assert!(tiers.windows(2).all(|w| w[0] <= w[1]), "{tiers:?}");
    // with little RAM Qwen4 does not start, and is not offered as fitting
    let (s, _) = recommend(&machine(&[(16311, "12.0")], 8), &[]).await;
    let q = of(&s, "Qwen4-35B-A3B");
    assert!(q.fit == "no" && q.entry.as_object().unwrap().is_empty() && !q.fit_note.is_empty());
    assert_eq!(s[0].model, "Gemma-4-12B");
}

/// The catalog with `successor` set on the models named (and none elsewhere).
fn with_successors(links: &[(&str, &str)]) -> Value {
    let mut cat = catalog();
    for e in cat["models"].as_array_mut().unwrap() {
        e.as_object_mut().unwrap().remove("successor");
        if let Some((_, to)) = links.iter().find(|(from, _)| e["id"] == *from) {
            e["successor"] = json!(to);
        }
    }
    cat
}

fn run(model: &str, tps: u32) -> Speed {
    Speed { model: model.to_lowercase(), quant: "NVFP4".into(), card: card_key("g0"), tps, runs: 3 }
}

#[test]
fn the_catalog_names_the_successor_of_qwen_3_6() {
    let c = candidates(&catalog());
    assert_eq!(c.iter().find(|c| c.id == "Qwen3.6-35B-A3B").unwrap().successor.as_deref(), Some("Qwen4-35B-A3B"));
    assert!(c.iter().find(|c| c.id == "Qwen4-35B-A3B").unwrap().successor.is_none());
}

#[tokio::test]
async fn a_successor_that_starts_is_picked_even_when_the_older_model_is_faster() {
    let m = machine(&[(32607, "12.0")], 64);
    let speeds = [run("Qwen3.6-35B-A3B", 300), run("Qwen4-35B-A3B", 100)];
    let (s, _) = recommend(&m, &speeds).await;
    let (old, new) = (of(&s, "Qwen3.6-35B-A3B"), of(&s, "Qwen4-35B-A3B"));
    assert!(old.fit != "no" && new.fit != "no");
    // the older model stays in the list in its speed order, ahead of the newer one, and is not the pick
    let at = |id: &str| s.iter().position(|x| x.model == id).unwrap();
    assert!(at("Qwen3.6-35B-A3B") < at("Qwen4-35B-A3B"));
    assert!(
        !old.recommended && new.recommended,
        "{:?}",
        s.iter().map(|x| (&x.model, x.recommended)).collect::<Vec<_>>()
    );
    assert!(new.why.contains("Qwen3.6 35B A3B is faster here, but Qwen4 35B A3B replaces it."), "{}", new.why);
    // exactly one pick
    assert_eq!(s.iter().filter(|x| x.recommended).count(), 1);
}

#[tokio::test]
async fn a_successor_that_does_not_start_leaves_the_older_model_to_be_picked() {
    // 16 GB card with 8 GB of RAM: Qwen4 does not start, Gemma 12B does
    let m = machine(&[(16311, "12.0")], 8);
    let cat = with_successors(&[("Gemma-4-12B", "Qwen4-35B-A3B")]);
    let (s, _) = recommend_in(cat, &m, &[], Some(GBPS), true).await;
    assert_eq!(of(&s, "Qwen4-35B-A3B").fit, "no");
    let g = of(&s, "Gemma-4-12B");
    assert!(
        g.recommended && s[0].model == "Gemma-4-12B",
        "{:?}",
        s.iter().map(|x| (&x.model, &x.fit)).collect::<Vec<_>>()
    );
    assert!(!g.why.contains("replaces"), "{}", g.why);
}

#[tokio::test]
async fn a_replacement_is_followed_along_the_chain() {
    // Gemma 12B -> Qwen3.6 -> Qwen4 on a 16 GB card with 64 GB of RAM: Qwen3.6 (dense, 21 GB) does not start, Qwen4 does,
    // so Gemma is replaced by Qwen4 through the model between them
    let m = machine(&[(16311, "12.0")], 64);
    let cat = with_successors(&[("Gemma-4-12B", "Qwen3.6-35B-A3B"), ("Qwen3.6-35B-A3B", "Qwen4-35B-A3B")]);
    let speeds = [run("Gemma-4-12B", 900)];
    let (s, _) = recommend_in(cat.clone(), &m, &speeds, Some(GBPS), true).await;
    assert!(s.iter().all(|x| x.model != "Qwen3.6-35B-A3B"), "the pack is larger than the card: not planned");
    assert_eq!(s[0].model, "Gemma-4-12B", "still first in speed order");
    assert!(!s[0].recommended);
    let pick = s.iter().find(|x| x.recommended).unwrap();
    assert_eq!(pick.model, "Qwen4-35B-A3B");
    assert!(pick.why.contains("Gemma 4 12B is faster here, but Qwen4 35B A3B replaces it."), "{}", pick.why);
    // a chain with a cycle in the catalog ends
    let cyc = with_successors(&[("Gemma-4-12B", "Qwen4-35B-A3B"), ("Qwen4-35B-A3B", "Gemma-4-12B")]);
    let (s, _) = recommend_in(cyc, &m, &[], Some(GBPS), true).await;
    assert!(s.iter().filter(|x| x.recommended).count() <= 1);
}

#[tokio::test]
async fn a_32_gb_card_takes_the_guides_context_for_the_fastest() {
    let m = machine(&[(32607, "12.0")], 96);
    let (s, run) = recommend_with(&m, &[], Some(1792.), true).await;
    assert_eq!((s[0].model.as_str(), s[0].fit.as_str()), ("Qwen4-35B-A3B", "vram"));
    assert_eq!(s[0].entry, json!({"gpu": "0", "kv": "int8", "max-context": 262144}));
    assert!(s[0].recommended && s[0].why.contains("262144"), "{}", s[0].why);
    for setup in &s {
        let keys: Vec<_> = setup.entry.as_object().unwrap().keys().collect();
        assert_eq!(keys, setup.reasons.as_object().unwrap().keys().collect::<Vec<_>>(), "a reason for every key");
    }
    // one plan for every candidate, a second only where the settings differ from what was asked
    let plans = run.plans.lock().unwrap();
    assert!(plans.len() <= 2 * s.len() && plans.len() >= s.len(), "{} plans for {} setups", plans.len(), s.len());
}

#[tokio::test]
async fn the_estimate_is_used_when_there_are_no_runs_and_measured_beats_it_for_the_same_model() {
    let m = machine(&[(16311, "12.0")], 64);
    let speed = |model: &str, quant: &str, tps: u32| Speed {
        model: model.to_lowercase(),
        quant: quant.into(),
        card: card_key("g0"),
        tps,
        runs: 3,
    };
    let (s, _) = recommend(&m, &[]).await;
    let estimated = of(&s, "Qwen4-35B-A3B").estimated_tps.unwrap();
    // a speed for another quant, or another card, is not used
    let other = [
        speed("Qwen4-35B-A3B", "MXFP8", 9),
        Speed { card: card_key("RTX 5090"), ..speed("Qwen4-35B-A3B", "NVFP4", 9) },
    ];
    let (s, _) = recommend(&m, &other).await;
    assert_eq!(of(&s, "Qwen4-35B-A3B").estimated_tps, Some(estimated));
    assert_eq!(of(&s, "Qwen4-35B-A3B").speed_tps, None);
    // measured slower than the estimate: the measured number is the speed, the estimate is dropped, and it ranks by it
    let slow = [speed("Qwen4-35B-A3B", "NVFP4", 10)];
    let (s, _) = recommend(&m, &slow).await;
    let q = of(&s, "Qwen4-35B-A3B");
    assert_eq!((q.speed_tps, q.estimated_tps, q.measured), (Some(10), None, true));
    assert_ne!(s[0].model, "Qwen4-35B-A3B", "a measured 10 tok/s is behind the others' estimates");
    assert!(s[0].why.contains("estimated"), "{}", s[0].why);
    // a single run counts as measured, and replaces the estimate of a model with no other runs
    let one = [Speed { runs: 1, ..speed("Qwen4-35B-A3B", "NVFP4", 400) }];
    let (s, _) = recommend(&m, &one).await;
    let q = of(&s, "Qwen4-35B-A3B");
    assert_eq!((q.speed_tps, q.estimated_tps, q.measured), (Some(400), None, true));
    assert!(of(&s, "Gemma-4-12B").estimated_tps.is_some(), "models with no runs keep their estimate");
    // measured faster than every estimate: first, and the why says measured
    let quick = [speed("Qwen3.8-27B", "NVFP4", 900)];
    let (s, _) = recommend(&machine(&[(32607, "12.0")], 64), &quick).await;
    assert_eq!((s[0].model.as_str(), s[0].speed_tps), ("Qwen3.8-27B", Some(900)));
    assert!(s[0].why.contains("up to 900 tokens a second, measured"), "{}", s[0].why);
}

#[tokio::test]
async fn a_model_whose_expert_share_or_card_bandwidth_is_unknown_has_no_estimate_and_ranks_after_those_that_do() {
    let m = machine(&[(16311, "12.0")], 64);
    let (s, _) = recommend_with(&m, &[], Some(GBPS), false).await;
    let q = of(&s, "Qwen4-35B-A3B");
    assert!(q.fit == "ram" && q.estimated_tps.is_none());
    assert_eq!(s[0].model, "Gemma-4-12B", "the dense model still has one");
    let (s, _) = recommend_with(&m, &[], None, true).await;
    assert!(s.iter().all(|x| x.estimated_tps.is_none()));
}

#[test]
fn the_estimate_is_the_bytes_a_token_reads_over_the_bandwidth() {
    let plan = |experts_on_card: u64| {
        json!({"memory": {"context": 262144, "experts": {"bytes": 10_000_000_000u64},
                          "cards": [{"weights": 2_000_000_000u64, "kv": {"per_token": 10000},
                                     "experts": {"bytes": experts_on_card}}]}})
    };
    // all on the card: (2 GB + 16,384 positions x 10 kB + 10% of the 10 GB experts) over 1,000 GB/s
    let t = estimate_tps(&plan(10_000_000_000), Some(0.1), None, 1000.).unwrap();
    assert!((t - ESTIMATE_FACTOR * 1e9 / (2.0e9 + 163_840_000.0 + 1.0e9) * 1000.).abs() < 1e-6 * t, "{t}");
    // half the experts in RAM: their share of the used bytes is read at the host's bandwidth
    let half = estimate_tps(&plan(5_000_000_000), Some(0.1), None, 1000.).unwrap();
    assert!(half < t);
    let seconds = (2.0e9 + 163_840_000.0 + 0.5e9) / 1000e9 + 0.5e9 / (HOST_GBPS * 1e9);
    assert!((half - ESTIMATE_FACTOR / seconds).abs() < 1e-6 * half);
    assert!(estimate_tps(&plan(5_000_000_000), None, None, 1000.).is_none(), "experts but no share read");
    // a plan that lists no experts: the pack's experts section says how many of the weights they are
    let flat =
        json!({"memory": {"experts": {"bytes": 0}, "cards": [{"weights": 12_000_000_000u64, "kv": {"per_token": 0}}]}});
    let t = estimate_tps(&flat, Some(0.1), Some(10_000_000_000), 1000.).unwrap();
    assert!((t - ESTIMATE_FACTOR / ((2.0e9 + 1.0e9) / 1000e9)).abs() < 1e-6 * t);
    let dense =
        json!({"memory": {"experts": {"bytes": 0}, "cards": [{"weights": 10_000_000_000u64, "kv": {"per_token": 0}}]}});
    assert!((estimate_tps(&dense, None, None, 1000.).unwrap() - ESTIMATE_FACTOR * 100.).abs() < 1e-9);
}

#[test]
fn bandwidth_is_the_memory_clock_times_the_cards_bus_width() {
    assert_eq!(card_gbps("RTX 5090", 14001), Some(1792.0 * 14001. / 14000.));
    assert_eq!(card_gbps("NVIDIA GeForce RTX 5060 Ti", 14001).map(|g| g.round()), Some(448.0));
    assert_eq!(card_gbps("RTX 5070 Ti", 14001).map(|g| g.round()), Some(896.0));
    assert_eq!(card_gbps("RTX 5050", 10001).map(|g| g.round()), Some(320.0));
    assert!(card_gbps("RTX 5090 Laptop GPU", 14001).is_none() && card_gbps("GB10", 8000).is_none());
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
        successor: None,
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
    let (s, run) = recommend(&m, &[]).await;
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
async fn only_a_model_whose_weights_all_sit_on_the_card_is_judged_by_its_file() {
    let m = machine(&[(16311, "12.0")], 32);
    let cat = catalog();
    let plans = Mutex::new(Vec::new());
    setups(
        &m,
        &cat,
        &[],
        Some(GBPS),
        |c: Candidate| {
            let big = c.id != "Gemma-4-12B" && c.id != "Qwen4-35B-A3B";
            async move { vec![(format!("{}-NVFP4.basalt", c.id), if big { 200 << 30 } else { 14 << 30 })] }
        },
        |c: Candidate, file: String, entry: Value| {
            plans.lock().unwrap().push(c.id.clone());
            let plan = answer(&c.id, c.id == "Qwen4-35B-A3B", &entry, 16311, 32.0);
            async move { Ok(Planned { plan, file, bytes: 14 << 30, active: Some(0.03), expert_section: None }) }
        },
    )
    .await;
    let mut asked = plans.lock().unwrap().clone();
    asked.sort();
    asked.dedup();
    // a file can hold a table the start never loads: a model with experts in RAM is the plan's to judge, whatever its size
    let mut want: Vec<String> =
        candidates(&cat).into_iter().filter(|c| c.experts_in_ram || c.id == "Gemma-4-12B").map(|c| c.id).collect();
    want.sort();
    assert_eq!(asked, want);
    assert!(!asked.iter().any(|id| id == "Qwen3.8-27B"), "a dense pack larger than the card is not planned");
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
        in_use_gib: None,
        pack_gib: 0.,
        vram_gib: 0,
        ram_gib: 0,
        speed_tps: None,
        estimated_tps: None,
        recommended: true,
        why: String::new(),
        file: "Qwen4-35B-A3B-NVFP4.basalt".into(),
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

/// What the live tests run against, from the environment: `BASALT_BIN` the engine binary, `BASALT_PACKS` a folder of
/// packs planned in place (any other pack is planned from a stub fetched by HTTP Range into `BASALT_STUBS`),
/// `BASALT_WRAP` a command that runs the engine (for example a systemd scope), `BASALT_RECLAIM_MIB` (`card:MiB`)
/// counting memory another program holds on a card as free (`--plan-reclaim-mib`). Set `BASALT_CATALOG` to a
/// models.json path to test a specific catalog instead of the fixture.
struct Live {
    bin: String,
    packs: Option<String>,
    stubs: std::path::PathBuf,
    wrap: Vec<String>,
    reclaim: Option<String>,
    http: reqwest::Client,
    cat: Value,
    log: Mutex<Vec<String>>,
}

impl Live {
    fn new() -> Option<Live> {
        let bin = std::env::var("BASALT_BIN").ok()?;
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        Some(Live {
            bin,
            packs: std::env::var("BASALT_PACKS").ok(),
            stubs: std::env::var("BASALT_STUBS").unwrap_or_else(|_| "/tmp/basalt-stubs".into()).into(),
            wrap: std::env::var("BASALT_WRAP").unwrap_or_default().split_whitespace().map(str::to_string).collect(),
            reclaim: std::env::var("BASALT_RECLAIM_MIB").ok().filter(|r| !r.is_empty()),
            http: reqwest::Client::builder().build().unwrap(),
            cat: match std::env::var_os("BASALT_CATALOG") {
                Some(path) => serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap(),
                None => catalog(),
            },
            log: Mutex::new(Vec::new()),
        })
    }

    fn local(&self, id: &str) -> Option<(std::path::PathBuf, u64)> {
        let prefix = id.split('-').take(3).collect::<Vec<_>>().join("-");
        let e = std::fs::read_dir(self.packs.as_ref()?).ok()?.flatten().find(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            n.starts_with(&prefix) && n.ends_with(".basalt")
        })?;
        Some((e.path(), e.metadata().ok()?.len()))
    }

    /// The model's published versions in the catalog's order, or the pack in `BASALT_PACKS` alone.
    async fn versions(&self, id: &str) -> Vec<(String, u64)> {
        if let Some((p, n)) = self.local(id) {
            return vec![(p.file_name().unwrap().to_string_lossy().into_owned(), n)];
        }
        let Some(entry) = self.cat["models"].as_array().unwrap().iter().find(|e| e["id"] == id) else { return vec![] };
        let Some(repo) = entry["pack"].as_str().and_then(crate::models::repo_of) else { return vec![] };
        crate::fit::published(&self.http, entry, &repo, None)
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|f| (f.file, f.size))
            .collect()
    }

    /// The path of version `file` (a stub when it is not here), its file name and size.
    async fn pack(&self, id: &str, file: &str) -> Result<(std::path::PathBuf, String, u64), String> {
        if let Some((p, n)) = self.local(id).filter(|(p, _)| p.file_name().is_some_and(|f| f == file)) {
            return Ok((p.clone(), file.to_string(), n));
        }
        let entry = self.cat["models"].as_array().unwrap().iter().find(|e| e["id"] == id).unwrap();
        let repo = crate::models::repo_of(entry["pack"].as_str().unwrap()).unwrap();
        let files = crate::fit::published(&self.http, entry, &repo, Some(file)).await?;
        let f = files.into_iter().find(|f| f.file == file).ok_or("no pack")?;
        let repo = basalt_common::packs::source(entry, &f.file, &repo);
        let u = format!("https://huggingface.co/{repo}/resolve/{}/{}", f.revision, f.file);
        Ok((crate::fit::stub(&self.http, &u, &f, &self.stubs, crate::fit::Urgency::Now).await?, f.file.clone(), f.size))
    }

    async fn plan(&self, id: &str, file: &str, entry: &Value) -> Result<Planned, String> {
        let (path, file, bytes) = self.pack(id, file).await?;
        let whole = crate::fit::Whole::of(&path)?;
        let started = std::time::Instant::now();
        let mut argv = self.wrap.clone();
        argv.push(self.bin.clone());
        let mut cmd = std::process::Command::new(&argv[0]);
        cmd.args(&argv[1..])
            .arg("--model")
            .arg(&whole.path)
            .arg("--serve")
            .args(crate::fit::flags(entry))
            .arg("--gpu-plan");
        if let Some(r) = &self.reclaim {
            cmd.arg("--plan-reclaim-mib").arg(r);
        }
        if let Some(dir) = std::path::Path::new(&self.bin).parent().and_then(std::path::Path::parent) {
            cmd.current_dir(dir);
        }
        let out = cmd.output().map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let line = text.lines().rev().find(|l| l.trim_start().starts_with('{')).unwrap_or("");
        let plan = crate::fit::answer(&serde_json::from_str::<Value>(line).map_err(|e| format!("{id}: {e}"))?);
        self.log.lock().unwrap().push(format!("{id} {file} {} ms  {entry}", started.elapsed().as_millis()));
        let (active, expert_section) = crate::fit::experts_read(&path);
        Ok(Planned { plan, file, bytes, active, expert_section })
    }
}

/// The recommendation on a real engine and card: run it with
/// `BASALT_CARD=<nvidia-smi number> BASALT_CARD_MIB=<its memory> BASALT_RAM_GIB=<free RAM>` and the variables of `Live`:
/// `cargo test -p basalt-manager live_recommendation -- --ignored --nocapture`. Prints each plan's time and the setups.
#[tokio::test]
#[ignore = "needs a Basalt engine and a card"]
async fn live_recommendation() {
    let (Some(live), Ok(card), Ok(mib), Ok(ram)) =
        (Live::new(), std::env::var("BASALT_CARD"), std::env::var("BASALT_CARD_MIB"), std::env::var("BASALT_RAM_GIB"))
    else {
        return;
    };
    let mut m = machine(&[(mib.parse().unwrap(), "12.0")], ram.parse().unwrap());
    m.gpus[0].index = card.parse().unwrap();
    // the card's own name and clock, as the Manager reads them
    let real = crate::hw::probe();
    let real = real.gpus.iter().find(|g| g.index == m.gpus[0].index).expect("the card");
    m.gpus[0].name = real.name.clone();
    let gbps = crate::hw::max_memory_clock(real.index).and_then(|mhz| card_gbps(&real.name, mhz));
    println!("card {} {:?} GB/s", real.name, gbps);
    let speeds = std::env::var("BASALT_RUNS")
        .map(|d| crate::runs::aggregate(&crate::runs::read_dir(std::path::Path::new(&d))))
        .unwrap_or_default();
    let out = setups(
        &m,
        &live.cat,
        &speeds,
        gbps,
        |c: Candidate| {
            let live = &live;
            async move { live.versions(&c.id).await }
        },
        |c: Candidate, file: String, e: Value| {
            let live = &live;
            async move { live.plan(&c.id, &file, &e).await }
        },
    )
    .await;
    for l in live.log.lock().unwrap().iter() {
        println!("plan {l}");
    }
    for s in &out {
        println!(
            "{} {} {} {} {} measured={:?} runs={:?} estimated={:?} | {}",
            if s.recommended { "*" } else { " " },
            s.model,
            s.file,
            s.fit,
            s.entry,
            s.speed_tps,
            speeds
                .iter()
                .find(|x| x.model == s.model.to_lowercase() && x.card == card_key(&m.gpus[0].name))
                .map(|x| x.runs),
            s.estimated_tps,
            s.fit_note
        );
    }
    assert!(!out.is_empty());
}

/// Estimate against the community runs. `BASALT_CLASSES` lists `card:card MiB:class GiB` (a smaller class is the card with
/// `vram-reserve-mib` taking the rest), `BASALT_RUNS` is docs/community/runs. For every model, class and card name
/// with runs of the pack's quant it prints the median measured prose decode, the estimate before the factor, and their
/// ratio, then the median ratio: the factor to set in `ESTIMATE_FACTOR`.
#[tokio::test]
#[ignore = "needs a Basalt engine and cards"]
async fn calibration() {
    let (Some(live), Ok(classes), Ok(runs)) =
        (Live::new(), std::env::var("BASALT_CLASSES"), std::env::var("BASALT_RUNS"))
    else {
        return;
    };
    let mut runs_by: HashMap<(String, String, u64, String), Vec<f64>> = HashMap::new();
    for dir in std::fs::read_dir(&runs).unwrap().flatten() {
        for f in std::fs::read_dir(dir.path()).unwrap().flatten() {
            let Ok(r) = serde_json::from_str::<Value>(&std::fs::read_to_string(f.path()).unwrap()) else { continue };
            let (Some(g), Some(t)) = (r["gpus"].as_array().filter(|g| g.len() == 1), r["decode_prose_tps"].as_f64())
            else {
                continue;
            };
            let key = (
                r["model"].as_str().unwrap_or("").to_string(),
                r["quant"].as_str().unwrap_or("").to_string(),
                g[0]["vram_gib"].as_u64().unwrap_or(0),
                g[0]["name"].as_str().unwrap_or("").to_string(),
            );
            runs_by.entry(key).or_default().push(t);
        }
    }
    let mut ratios = Vec::new();
    println!("model | card | GiB | quant | runs | measured | estimated | measured/estimated");
    for class in classes.split(',') {
        let f: Vec<u64> = class.split(':').map(|n| n.parse().unwrap()).collect();
        let (card, total, gib) = (f[0], f[1], f[2]);
        let reserve = total.saturating_sub(gib * 1024);
        for c in candidates(&live.cat) {
            let mut entry = json!({"gpu": card.to_string(), "kv": c.kv[0], "max-context": 32768});
            if reserve > 600 {
                entry["vram-reserve-mib"] = json!(reserve);
            }
            let Some((file, _)) = live.versions(&c.id).await.into_iter().next() else { continue };
            let Ok(p) = live.plan(&c.id, &file, &entry).await else { continue };
            if !p.plan["memory"].is_object() || tier(&p.plan) == "no" {
                continue;
            }
            let quant = quant_of(&p.file);
            for ((model, q, v, name), tps) in &runs_by {
                if *model != c.id || *q != quant || *v != gib {
                    continue;
                }
                let clock = if card_key(name).contains("5050") { 10001 } else { 14001 };
                let Some(gbps) = card_gbps(name, clock) else { continue };
                let Some(est) = estimate_tps(&p.plan, p.active, p.expert_section, gbps) else { continue };
                let mut t = tps.clone();
                t.sort_by(|a, b| a.partial_cmp(b).unwrap());
                let med = t[t.len() / 2];
                ratios.push(med / (est / ESTIMATE_FACTOR));
                println!(
                    "{model} | {name} | {gib} | {q} | {} | {med:.0} | {:.0} | {:.2}",
                    t.len(),
                    est / ESTIMATE_FACTOR,
                    med / (est / ESTIMATE_FACTOR)
                );
            }
        }
    }
    ratios.sort_by(|a, b| a.partial_cmp(b).unwrap());
    if !ratios.is_empty() {
        println!(
            "rows {} median ratio {:.3} (q1 {:.3}, q3 {:.3})",
            ratios.len(),
            ratios[ratios.len() / 2],
            ratios[ratios.len() / 4],
            ratios[ratios.len() * 3 / 4]
        );
    }
}

/// A model with several versions: each the machine can hold is planned, and the setup is of the one `packs::recommend`
/// picks (here, with no native one that can be held, the largest that stays in RAM).
#[tokio::test]
async fn a_model_with_versions_is_set_up_with_the_picked_one() {
    let cat = json!({"models": [{"id": "DeepSeek-V4.1-Flash", "name": "DeepSeek V4.1 Flash", "type": "moe",
        "maxContext": 1048576, "expertsInRam": true, "pack": "https://huggingface.co/o/r", "guide": "deepseek41.md",
        "packs": ["DS-UD-IQ1_M.basalt", "DS-UD-IQ2_XXS.basalt", "DS-NVFP4.basalt"],
        "recommend": {"kv": ["fp8"], "context": 262144}}]});
    // a 32 GB card and 300 GB of free RAM: the 428 GB pack reads experts from the SSD, the others keep them in RAM
    let m = machine(&[(32768, "12.0")], 300);
    let sizes = [("DS-UD-IQ1_M.basalt", 260u64), ("DS-UD-IQ2_XXS.basalt", 285), ("DS-NVFP4.basalt", 428)];
    let asked = Mutex::new(Vec::new());
    let out = setups(
        &m,
        &cat,
        &[],
        Some(GBPS),
        |_: Candidate| async move { sizes.iter().map(|(f, gb)| (f.to_string(), gb * 1_000_000_000)).collect() },
        |_: Candidate, file: String, entry: Value| {
            asked.lock().unwrap().push(file.clone());
            let gb = sizes.iter().find(|(f, _)| *f == file).unwrap().1;
            let off = (gb - 30) * 10;
            let held = off.min(3000);
            let plan = json!({"error": "", "kv": {"supported": ["fp8"]}, "memory": {"verdict": "ram", "kv": "fp8",
                "context": entry["max-context"], "largest_context": {"fp8": {"starts": 262144, "fits": 0}},
                "experts": {"total": gb * 10, "bytes": gb * 1_000_000_000},
                "host": {"experts": off, "expert_bytes": held * 100_000_000, "total": held * 100_000_000, "available": 300u64 << 30},
                "cards": [{"used": 30u64 << 30, "total": 32u64 << 30, "weights": 1u64 << 30}]}});
            async move { Ok(Planned { plan, file, bytes: gb * 1_000_000_000, active: Some(0.03), expert_section: None }) }
        },
    )
    .await;
    let s = of(&out, "DeepSeek-V4.1-Flash");
    assert_eq!((s.file.as_str(), s.fit.as_str()), ("DS-UD-IQ2_XXS.basalt", "ram"));
    assert_eq!(s.pack_gib, 265.4, "the setup carries its own version's size");
    let mut asked = asked.into_inner().unwrap();
    asked.dedup();
    assert_eq!(asked, sizes.map(|(f, _)| f), "the plan judges each version, not its file's size");
}

/// With two cards a version is weighed across them, as the Models list plans its row: of the native ones that fit both
/// cards whole the largest is the setup's, though on the main card alone the smaller one keeps less in RAM.
#[tokio::test]
async fn versions_are_weighed_across_the_cards() {
    let cat = &json!({"models": [{"id": "Qwen3.8-Flash-Next", "name": "Qwen3.8 Flash-Next", "type": "moe",
        "maxContext": 262144, "expertsInRam": true, "pack": "https://huggingface.co/o/r", "guide": "fn.md",
        "recommend": {"kv": ["fp8"], "context": 262144}}]});
    let sizes = [("FN-UD-IQ1_S.basalt", 70u64), ("FN-NVFP4-DQ6_K.basalt", 131), ("FN-NVFP4-DQ8.basalt", 132)];
    let pick = |cards: &'static [(u64, &'static str)]| async move {
        let out = setups(
            &machine(cards, 380),
            cat,
            &[],
            Some(GBPS),
            |_: Candidate| async move { sizes.iter().map(|(f, gb)| (f.to_string(), gb * 1_000_000_000)).collect() },
            |_: Candidate, file: String, entry: Value| {
                let gb = sizes.iter().find(|(f, _)| *f == file).unwrap().1;
                let across = entry["gpu-mode"] == "peer";
                let off = gb.saturating_sub(if across { 180 } else { 90 }) * 10;
                let card = json!({"used": 90u64 << 30, "total": 96u64 << 30, "weights": 1u64 << 30});
                let plan = json!({"error": "", "kv": {"supported": ["fp8"]}, "memory": {
                    "verdict": if off == 0 { "fits" } else { "ram" }, "kv": "fp8", "context": entry["max-context"],
                    "largest_context": {"fp8": {"starts": 262144, "fits": 0}},
                    "experts": {"total": gb * 10, "bytes": gb * 1_000_000_000},
                    "host": {"experts": off, "expert_bytes": gb * 1_000_000_000, "total": gb * 1_000_000_000, "available": 380u64 << 30},
                    "cards": if across { vec![card.clone(), card] } else { vec![card] }}});
                async move { Ok(Planned { plan, file, bytes: gb * 1_000_000_000, active: Some(0.03), expert_section: None }) }
            },
        )
        .await;
        let s = of(&out, "Qwen3.8-Flash-Next").clone();
        (s.file, s.entry)
    };
    let main = json!({"gpu": "0", "kv": "fp8", "max-context": 262144});
    let two: &[(u64, &str)] = &[(97887, "12.0"), (97887, "12.0")];
    assert_eq!(pick(two).await, ("FN-NVFP4-DQ8.basalt".into(), main.clone()));
    // one card holds the 1-bit version whole, and the native ones in RAM still go before it
    assert_eq!(pick(&two[..1]).await, ("FN-NVFP4-DQ6_K.basalt".into(), main));
}

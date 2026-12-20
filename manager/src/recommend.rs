//! Recommended setups: the candidates are the engine's own model list (docs/models/models.json), the fit and the settings
//! come from the engine's own plan (`basalt --gpu-plan`, see fit.rs). Each entry with a pack lists in `recommend` the KV
//! formats to try, in order, and the context its guide's setups use. The app keeps no table of sizes: for each of the
//! best few candidates it asks the engine for one plan on the main card, takes the first KV format whose largest starting
//! context reaches the floor, and asks again at the context it chose when that differs from the one planned. A setup
//! measured on this machine's card class (community runs) says so; anything else is offered as unmeasured and never
//! preselected on speed.
use std::collections::HashMap;
use std::future::Future;

use futures_util::stream::{self, StreamExt};
use serde::Serialize;
use serde_json::{json, Value};

use crate::hw::{Gpu, Machine};
use crate::runs::{card_key, Speed};

/// The shortest context a model is offered at: below it the next KV format is tried, and a model none reaches it with is
/// not offered as fitting.
pub const FLOOR_CONTEXT: u64 = 32768;
/// The candidates planned: the best few by preference that the machine could hold.
const PLANNED: usize = 5;
/// Plans asked for at a time (the engine runs them one after another; the packs' stubs come in together).
const AT_ONCE: usize = 3;
/// The model Basalt prefers when nothing else tells: its first candidate.
const FIRST: &str = "Qwen4-35B-A3B";

#[derive(Debug, Serialize, Clone)]
pub struct Setup {
    pub title: String,
    pub model: String,
    pub measured: bool,
    /// Where the setup comes from: the model's guide.
    pub source: String,
    /// The model entry this setup writes, without the pack path.
    pub entry: Value,
    /// One line per key of `entry`: why it has this value, from the engine's plan.
    pub reasons: Value,
    /// How this machine takes the model: `vram` (all on the card), `ram` (experts that do not fit stay in RAM) or `no`.
    pub fit: String,
    /// The fit in plain words, with the numbers behind it.
    pub fit_note: String,
    /// The pack's size, and the card memory and RAM the setup needs, in GiB (from the plan).
    pub pack_gib: f64,
    pub vram_gib: u64,
    pub ram_gib: u64,
    /// Conservative tokens a second (the median prose decode) from the community runs for this card, rounded (to 10 below 1,000, to 50 above); None when there are no runs.
    pub speed_tps: Option<u32>,
    pub recommended: bool,
    /// For the recommended setup: what was chosen and why.
    pub why: String,
}

/// A model of the engine's list that has a pack and says how to set it up.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub id: String,
    pub name: String,
    pub guide: String,
    pub max_context: u64,
    /// The routed experts can wait in RAM; else every weight has to sit on the card.
    pub experts_in_ram: bool,
    /// The KV formats to try, in order.
    pub kv: Vec<String>,
    /// The context its guide's setups use.
    pub context: u64,
}

/// What a plan was made of: the engine's answer (fit.rs `answer`), the pack's file name and its size in bytes.
#[derive(Debug, Clone)]
pub struct Planned {
    pub plan: Value,
    pub file: String,
    pub bytes: u64,
}

/// The catalog's models that have a pack and a `recommend` block.
pub fn candidates(catalog: &Value) -> Vec<Candidate> {
    catalog["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m["pack"].is_string())
        .filter_map(|m| {
            let rec = &m["recommend"];
            Some(Candidate {
                id: m["id"].as_str()?.to_string(),
                name: m["name"].as_str().or(m["id"].as_str())?.to_string(),
                guide: m["guide"].as_str().unwrap_or_default().to_string(),
                max_context: m["maxContext"].as_u64()?,
                experts_in_ram: m["expertsInRam"].as_bool().unwrap_or(false),
                kv: rec["kv"].as_array()?.iter().filter_map(|k| k.as_str().map(str::to_string)).collect(),
                context: rec["context"].as_u64()?,
            })
        })
        .collect()
}

/// Whether any model with a pack has a `recommend` block: an engine from before them has none.
pub fn has_recommend(catalog: &Value) -> bool {
    !candidates(catalog).is_empty()
}

fn floor_pow2(n: u64) -> u64 {
    if n == 0 {
        0
    } else {
        1 << (63 - n.leading_zeros())
    }
}

/// The KV format and context to start `c` with, from a plan that names `largest_context` for each KV format: the first
/// format of `recommend.kv` the engine takes for this pack whose largest starting context, capped by the model's limit and
/// the guide's context, rounded down to a power of two, reaches the floor.
pub fn choose(c: &Candidate, plan: &Value) -> Option<(String, u64)> {
    let supported: Option<Vec<&str>> =
        plan["kv"]["supported"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect());
    c.kv.iter().find_map(|kv| {
        if supported.as_ref().is_some_and(|s| !s.contains(&kv.as_str())) {
            return None;
        }
        let starts = plan["memory"]["largest_context"][kv]["starts"].as_u64().unwrap_or(0);
        let context = floor_pow2(c.max_context.min(c.context).min(starts));
        (context >= FLOOR_CONTEXT).then(|| (kv.clone(), context))
    })
}

/// The entry a plan is asked for: the main card, the first KV format and the guide's context.
fn ask(c: &Candidate, main: &Gpu) -> Value {
    json!({"gpu": main.index.to_string(), "kv": c.kv.first().cloned().unwrap_or_default(),
           "max-context": c.max_context.min(c.context)})
}

/// The quant of a pack as the community runs name it, from its file name.
pub fn quant_of(file: &str) -> String {
    let stem = file.strip_suffix(".basalt").unwrap_or(file).to_uppercase();
    for q in ["NVFP4", "MXFP8", "MXFP4"] {
        if stem.split('-').any(|t| t == q) {
            return q.into();
        }
    }
    match stem.rsplit('-').next() {
        Some("F8") => "FP8".into(),
        Some(t) => t.into(),
        None => String::new(),
    }
}

fn gib(bytes: f64) -> f64 {
    bytes / 1073741824.0
}

pub fn short_card(name: &str) -> String {
    name.trim_start_matches("NVIDIA ").trim_start_matches("GeForce ").to_string()
}

pub fn compatible(m: &Machine) -> impl Iterator<Item = &Gpu> {
    m.gpus.iter().filter(|g| matches!(g.sm.as_str(), "12.0" | "12.1"))
}

/// The tier a plan puts a model in: the engine's own verdict.
fn tier(plan: &Value) -> &'static str {
    let host = &plan["memory"]["host"];
    // the RAM the plan names must be there
    let ram = match (host["total"].as_u64(), host["available"].as_u64()) {
        (Some(need), Some(have)) => need <= have,
        _ => true,
    };
    match (plan["memory"]["verdict"].as_str(), plan["error"].as_str().unwrap_or("")) {
        (Some("fits"), "") => "vram",
        (Some("ram"), "") if ram => "ram",
        _ => "no",
    }
}

/// The setup of `c` from the plan made at its chosen settings.
fn setup_of(c: &Candidate, main: &Gpu, kv: &str, context: u64, p: &Planned, speeds: &[Speed]) -> Setup {
    let m = &p.plan["memory"];
    let fit = tier(&p.plan);
    let card = short_card(&main.name);
    let on = &m["cards"][0];
    let used = gib(on["used"].as_f64().unwrap_or(0.));
    let total = gib(on["total"].as_f64().or(on["free"].as_f64()).unwrap_or(0.));
    let host = gib(m["host"]["total"].as_f64().unwrap_or(0.));
    let ram_free = gib(m["host"]["available"].as_f64().unwrap_or(0.));
    let per_token = on["kv"]["per_token"].as_f64().unwrap_or(0.) / 1024.0;
    let quant = quant_of(&p.file);
    let speed = speeds.iter().find(|x| {
        x.model == c.id.to_lowercase() && x.quant.eq_ignore_ascii_case(&quant) && x.card == card_key(&main.name)
    });
    let note = match fit {
        "vram" => format!("fits on the {card}: the engine's plan uses {used:.1} of {total:.1} GB of its memory"),
        "ram" => format!(
            "the experts the {card} cannot hold stay in RAM: the engine's plan uses {used:.1} of {total:.1} GB on the card and {host:.0} GB of RAM, of {ram_free:.0} GB free"
        ),
        _ => m["why"].as_str().filter(|s| !s.is_empty()).or(p.plan["reason"].as_str()).or(p.plan["error"].as_str()).filter(|s| !s.is_empty()).map(str::to_string).unwrap_or_else(|| {
            format!("the engine's plan does not start it on the {card} ({total:.0} GB) with {ram_free:.0} GB of RAM free")
        }),
    };
    let (entry, reasons) = if fit == "no" {
        (json!({}), json!({}))
    } else {
        (
            json!({"gpu": main.index.to_string(), "kv": kv, "max-context": context}),
            json!({
                "gpu": format!("the {}, the main card", main.name),
                "kv": format!("{kv}, the first format of the guide's order that starts {FLOOR_CONTEXT} tokens or more here; its cells take {per_token:.1} KiB a position"),
                "max-context": format!("the longest the engine's plan starts with {kv} KV on this card, at most the guide's {} and the model's {}, rounded down to a power of two", c.context, c.max_context),
            }),
        )
    };
    Setup {
        title: if fit == "ram" {
            format!(
                "{} on one {:.0} GB card, experts that do not fit in RAM",
                c.name,
                gib(main.vram_mib as f64 * 1048576.0)
            )
        } else {
            format!("{} on one {:.0} GB card", c.name, gib(main.vram_mib as f64 * 1048576.0))
        },
        model: c.id.clone(),
        measured: speed.is_some() && fit != "no",
        source: format!("models/{}", c.guide),
        entry,
        reasons,
        fit: fit.into(),
        fit_note: note,
        pack_gib: (gib(p.bytes as f64) * 10.).round() / 10.,
        vram_gib: used.ceil() as u64,
        ram_gib: host.ceil() as u64,
        speed_tps: speed.map(|x| x.tps),
        recommended: false,
        why: String::new(),
    }
}

/// The candidates in the order they are planned: the first model, then those with a measured speed on this card
/// (fastest first), then the engine's list order.
fn preferred(cands: Vec<Candidate>, speeds: &[Speed], main: &Gpu) -> Vec<Candidate> {
    let best: HashMap<String, u32> =
        speeds.iter().filter(|s| s.card == card_key(&main.name)).fold(HashMap::new(), |mut m, s| {
            let e = m.entry(s.model.clone()).or_default();
            *e = (*e).max(s.tps);
            m
        });
    let mut keyed: Vec<_> = cands.into_iter().enumerate().collect();
    keyed.sort_by_key(|(i, c)| {
        (c.id != FIRST, std::cmp::Reverse(best.get(&c.id.to_lowercase()).copied().unwrap_or(0)), *i)
    });
    keyed.into_iter().map(|(_, c)| c).collect()
}

/// Every setup this machine's main card could run, the recommended one first. `size` tells a candidate's pack size in
/// bytes (None when unknown): a pack larger than the card (the card and the free RAM together for a model whose
/// experts can wait in RAM) cannot be held and is not planned. `plan` asks the engine
/// for the plan of a candidate with an entry. Of the best few candidates the app plans each once on the main card (up to
/// three at a time), picks the settings from the plan, and plans again only where those differ from what it asked.
/// Ranking: those that sit on the card, then those with experts in RAM, then measured speed, then preference.
pub async fn setups<S, SF, P, PF>(m: &Machine, catalog: &Value, speeds: &[Speed], size: S, plan: P) -> Vec<Setup>
where
    S: Fn(Candidate) -> SF,
    SF: Future<Output = Option<u64>>,
    P: Fn(Candidate, Value) -> PF,
    PF: Future<Output = Result<Planned, String>>,
{
    setups_of(m, catalog, speeds, PLANNED, size, plan).await
}

/// `setups` for the best `limit` candidates.
pub(crate) async fn setups_of<S, SF, P, PF>(
    m: &Machine,
    catalog: &Value,
    speeds: &[Speed],
    limit: usize,
    size: S,
    plan: P,
) -> Vec<Setup>
where
    S: Fn(Candidate) -> SF,
    SF: Future<Output = Option<u64>>,
    P: Fn(Candidate, Value) -> PF,
    PF: Future<Output = Result<Planned, String>>,
{
    let Some(main) = compatible(m).next() else { return Vec::new() };
    let (card, room) = (main.vram_mib * 1048576, (main.vram_mib + m.ram_free_mib) * 1048576);
    let mut chosen = Vec::new();
    for c in preferred(candidates(catalog), speeds, main) {
        if chosen.len() == limit {
            break;
        }
        // the least a pack takes: the card for a model whose weights all sit on it, else the card and the RAM together
        let holds = |bytes: u64| bytes <= if c.experts_in_ram { room } else { card };
        if size(c.clone()).await.is_none_or(holds) {
            chosen.push(c);
        }
    }
    let plan = &plan;
    let planned: Vec<(usize, Option<Setup>)> = stream::iter(chosen.into_iter().enumerate())
        .map(|(i, c): (usize, Candidate)| async move {
            let first = match plan(c.clone(), ask(&c, main)).await {
                Ok(p) => p,
                Err(_) => return (i, None),
            };
            // an engine whose plan has no memory section for this model (no dry run) says nothing of the fit
            if !first.plan["memory"].is_object() {
                return (i, None);
            }
            let Some((kv, context)) = choose(&c, &first.plan) else {
                // no KV format starts the floor: not offered as fitting, with the engine's own reason
                let mut no = first.clone();
                no.plan["memory"]["verdict"] = json!("no");
                return (i, Some(setup_of(&c, main, "", 0, &no, speeds)));
            };
            let asked = ask(&c, main);
            let at = if asked["kv"] == json!(kv) && asked["max-context"] == json!(context) {
                first
            } else {
                let mut e = asked;
                e["kv"] = json!(kv);
                e["max-context"] = json!(context);
                match plan(c.clone(), e).await {
                    Ok(p) => p,
                    Err(_) => return (i, None),
                }
            };
            (i, Some(setup_of(&c, main, &kv, context, &at, speeds)))
        })
        .buffered(AT_ONCE)
        .collect()
        .await;
    let mut out: Vec<(usize, Setup)> = planned.into_iter().filter_map(|(i, s)| s.map(|s| (i, s))).collect();
    let rank = |s: &Setup| match s.fit.as_str() {
        "vram" => 0,
        "ram" => 1,
        _ => 2,
    };
    out.sort_by_key(|(i, s)| (rank(s), std::cmp::Reverse(s.speed_tps.unwrap_or(0)), *i));
    let mut out: Vec<Setup> = out.into_iter().map(|(_, s)| s).collect();
    if let Some(first) = out.first_mut().filter(|s| s.fit != "no") {
        first.recommended = true;
    }
    if out.first().is_some_and(|s| s.recommended) {
        let why = why(
            &out[0],
            &out[1..],
            &short_card(&main.name),
            gib(main.vram_mib as f64 * 1048576.0),
            m.ram_free_mib as f64 / 1024.0,
        );
        out[0].why = why;
    }
    out
}

/// What was chosen and why, in plain words, from the plan's numbers.
fn why(s: &Setup, rest: &[Setup], card: &str, vram: f64, ram: f64) -> String {
    let head = format!("The {card} has {:.0} GB and this PC has {:.0} GB of free RAM.", vram.round(), ram.round());
    let ctx = s.entry["max-context"].as_u64().unwrap_or(0);
    let kv = s.entry["kv"].as_str().unwrap_or("");
    let body = match s.fit.as_str() {
        "vram" => format!(
            "The engine's plan puts {} on the card with a {ctx}-token context and {kv} KV, using {} GB of it.",
            s.model, s.vram_gib
        ),
        _ => format!(
            "The engine's plan keeps what fits of {} on the card ({} GB) and its other experts in RAM ({} GB), with a {ctx}-token context and {kv} KV.",
            s.model, s.vram_gib, s.ram_gib
        ),
    };
    let speed = s.speed_tps.map(|t| format!(" On this card it runs up to {t} tokens a second.")).unwrap_or_default();
    let others = rest.iter().filter(|r| r.fit == "no").map(|r| r.model.as_str()).collect::<Vec<_>>();
    let skipped = if others.is_empty() { String::new() } else { format!(" Does not fit: {}.", others.join(", ")) };
    format!("{head} {body}{speed}{skipped}")
}

/// The short name a model answers to in the config: "Qwen4-35B-A3B" is "qwen4".
pub fn alias(id: &str) -> String {
    let first = id
        .to_lowercase()
        .split(['-', '.'])
        .next()
        .unwrap_or("")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>();
    if first.is_empty() {
        "model".into()
    } else {
        first
    }
}

/// A config text with this setup's entry for the pack at `model_path`, keeping the other models and blocks of
/// `current`. An entry for the same pack is replaced.
pub fn apply(current: &Value, setup: &Setup, model_path: &str, alias: &str) -> Value {
    let mut cfg = if current.is_object() { current.clone() } else { json!({"version": 2}) };
    let mut entry = json!({"model": model_path, "alias": alias});
    if let (Some(e), Some(s)) = (entry.as_object_mut(), setup.entry.as_object()) {
        e.extend(s.clone());
    }
    let models = cfg["models"].as_array().cloned().unwrap_or_default();
    let mut kept: Vec<Value> = models.into_iter().filter(|m| m["model"] != model_path).collect();
    kept.insert(0, entry);
    cfg["models"] = Value::Array(kept);
    if cfg.get("version").is_none() {
        cfg["version"] = json!(2);
    }
    cfg
}

#[cfg(test)]
mod tests;

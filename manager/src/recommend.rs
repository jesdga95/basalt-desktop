//! Recommended setups from the configurations Basalt's docs measured (docs/configuration/examples.md and the model
//! guides). A setup measured on this machine's card class is marked measured; anything else is offered as unmeasured
//! and never preselected. The app does no memory math: the engine's own checks run when the config is written.
use serde::Serialize;
use serde_json::{json, Value};

use crate::hw::Machine;
use crate::runs::{card_key, Speed};

#[derive(Debug, Serialize, Clone)]
pub struct Setup {
    pub title: String,
    pub model: String,
    pub measured: bool,
    /// Where the setup was measured: the docs page and section.
    pub source: String,
    /// The model entry this setup writes, without the pack path.
    pub entry: Value,
    /// One line per key of `entry`: why it has this value, from the configuration reference and the model guide.
    pub reasons: Value,
    /// How this machine takes the model: `vram` (all on the card), `ram` (experts that do not fit stay in RAM) or `no`.
    pub fit: String,
    /// The fit in plain words, with the numbers behind it.
    pub fit_note: String,
    /// The pack's size, and the card memory and free RAM the setup needs, in GiB (approximate, from the guides).
    pub pack_gib: f64,
    pub vram_gib: u64,
    pub ram_gib: u64,
    /// Conservative tokens a second (the median prose decode) from the community runs for this card, rounded (to 10 below 1,000, to 50 above); None when there are no runs.
    pub speed_tps: Option<u32>,
    pub recommended: bool,
    /// For the recommended setup: what was chosen and why.
    pub why: String,
}

const QWEN4: &str = "Qwen4-35B-A3B";
const KV_INT8: &str = "half of fp16's KV memory; the reference's recommendation for Qwen4-35B-A3B";

/// What a model needs, from its guide: the pack's size, the card memory with every weight on the card, the least card
/// memory it runs in with the experts in RAM (None for a dense model), and the RAM it uses beside the experts.
struct Cand {
    id: &'static str,
    pack_gib: f64,
    resident_gib: f64,
    floor_gib: Option<f64>,
    host_gib: f64,
    /// The guide lists this model for these card sizes (GB), so a setup on one of them counts as measured.
    guide_cards: &'static [u64],
    /// The quant of the pack Basalt downloads, as the community runs name it.
    quant: &'static str,
    source: &'static str,
}

/// In the order Basalt prefers them when nothing is measured: Qwen4 first, then by how little they ask of the machine.
const CANDS: &[Cand] = &[
    Cand {
        id: QWEN4,
        pack_gib: 32.0,
        resident_gib: 28.0,
        floor_gib: Some(8.0),
        host_gib: 13.0,
        guide_cards: &[16, 32],
        quant: "NVFP4",
        source: "models/qwen4-35b-a3b.md#memory-and-cards",
    },
    Cand {
        id: "Qwen3.8-27B",
        pack_gib: 19.7,
        resident_gib: 24.0,
        floor_gib: None,
        host_gib: 4.0,
        guide_cards: &[],
        quant: "NVFP4",
        source: "models/qwen38-27b.md",
    },
    Cand {
        id: "Qwen3.6-35B-A3B",
        pack_gib: 21.1,
        resident_gib: 24.0,
        floor_gib: None,
        host_gib: 4.0,
        guide_cards: &[],
        quant: "NVFP4",
        source: "models/qwen36-35b-a3b.md",
    },
    Cand {
        id: "Gemma-4-26B-A4B",
        pack_gib: 17.2,
        resident_gib: 17.0,
        floor_gib: Some(4.0),
        host_gib: 4.0,
        guide_cards: &[16, 32],
        quant: "NVFP4",
        source: "models/gemma4.md#memory-and-cards",
    },
    Cand {
        id: "Gemma-4-12B",
        pack_gib: 13.4,
        resident_gib: 14.5,
        floor_gib: None,
        host_gib: 4.0,
        guide_cards: &[16, 32],
        quant: "FP8",
        source: "models/gemma4.md#memory-and-cards",
    },
    Cand {
        id: "Gemma-4-31B",
        pack_gib: 24.3,
        resident_gib: 28.0,
        floor_gib: None,
        host_gib: 4.0,
        guide_cards: &[32],
        quant: "NVFP4",
        source: "models/gemma4.md#memory-and-cards",
    },
];

fn qwen4_entry(main: &crate::hw::Gpu) -> (&'static str, Value, Value) {
    let (title, entry, reasons) = if main.vram_mib >= 30_000 {
        (
            "One 32 GB card, every expert resident",
            json!({"gpu": main.index.to_string(), "kv": "int8", "max-context": 262144}),
            json!({
                "gpu": format!("the {}, the main card", main.name),
                "kv": KV_INT8,
                "max-context": "the context measured for one 32 GB card with the model and RAM",
            }),
        )
    } else if main.vram_mib >= 15_000 {
        (
            "One 16 GB card, experts that do not fit in RAM",
            json!({"gpu": main.index.to_string(), "kv": "int8", "max-context": 262144}),
            json!({
                "gpu": format!("the {}; the experts that do not fit stay in RAM", main.name),
                "kv": KV_INT8,
                "max-context": "the context of the guide's command; the shipped profile was learned on a 16 GB card",
            }),
        )
    } else {
        (
            "A low-VRAM card",
            json!({"gpu": main.index.to_string(), "kv": "nvfp4", "max-context": 65536, "vram-reserve-mib": 1024}),
            json!({
                "gpu": format!("the {}", main.name),
                "kv": "4-bit KV after rotation, about half of int8's memory",
                "max-context": "a short context keeps the KV cache small",
                "vram-reserve-mib": "1 GiB kept free on the card for graphs and scratch",
            }),
        )
    };
    (title, entry, reasons)
}

/// The KV format and context a model takes on a 32 GB card, with their reasons, where fp16 at 262,144 tokens does not
/// start: Qwen3.8-27B starts 186,368 tokens with fp16 and 262,144 with int8; Gemma-4-31B 124,928 with fp16 and 239,616
/// with fp8.
fn big_card_kv(id: &str) -> Option<(&'static str, u64, &'static str, &'static str)> {
    match id {
        "Qwen3.8-27B" => Some((
            "int8",
            262144,
            "half of fp16's KV memory, so the whole context starts beside the model",
            "the model's longest context, which starts with int8 KV on a 32 GB card",
        )),
        "Gemma-4-31B" => Some((
            "fp8",
            131072,
            "half of fp16's KV memory",
            "a context that starts with fp8 KV beside the model on a 32 GB card, with room to spare",
        )),
        _ => None,
    }
}

fn short_card(name: &str) -> String {
    name.trim_start_matches("NVIDIA ").trim_start_matches("GeForce ").to_string()
}

/// The size of a model's pack in GiB, from its guide.
pub fn pack_gib(id: &str) -> Option<f64> {
    CANDS.iter().find(|c| c.id == id).map(|c| c.pack_gib)
}

pub fn model_ids() -> Vec<&'static str> {
    CANDS.iter().map(|c| c.id).collect()
}

pub fn compatible(m: &Machine) -> impl Iterator<Item = &crate::hw::Gpu> {
    m.gpus.iter().filter(|g| matches!(g.sm.as_str(), "12.0" | "12.1"))
}

/// Every setup this machine's main card could run, the recommended one first, then the rest with those that fit before
/// those that do not. The recommendation is the fastest measured setup that fits; with nothing measured it is Qwen4
/// when the card and the free RAM take it, else a model that sits on the card, else one with its experts in RAM.
pub fn setups(m: &Machine, speeds: &[Speed]) -> Vec<Setup> {
    let blackwell: Vec<_> = compatible(m).collect();
    let Some(main) = blackwell.first() else { return Vec::new() };
    let second = blackwell.get(1);
    let vram = main.vram_mib as f64 / 1024.0;
    let ram = m.ram_free_mib as f64 / 1024.0;
    let card = short_card(&main.name);
    let mut out: Vec<Setup> = Vec::new();
    for c in CANDS {
        let (kind, vram_need, ram_need, note) = if vram >= c.resident_gib {
            ("vram", c.resident_gib, c.host_gib, format!("fits on the {card}"))
        } else if let Some(floor) = c.floor_gib.filter(|f| vram >= *f) {
            let need = c.host_gib + (c.resident_gib - vram);
            if ram >= need {
                ("ram", floor, need, format!("the experts the {card} cannot hold stay in RAM; needs about {need:.0} GB of free RAM, this PC has {ram:.0}"))
            } else {
                ("no", floor, need, format!("needs about {need:.0} GB of free RAM for the experts the {card} cannot hold; this PC has {ram:.0}"))
            }
        } else {
            let need = c.floor_gib.unwrap_or(c.resident_gib);
            (
                "no",
                need,
                c.host_gib,
                format!("needs a card of about {:.0} GB; the {card} has {:.0}", need.ceil(), vram.round()),
            )
        };
        let speed = speeds.iter().find(|x| {
            x.model == c.id.to_lowercase() && x.quant.eq_ignore_ascii_case(c.quant) && x.card == card_key(&main.name)
        });
        let class = if vram >= 30.0 {
            32
        } else if vram >= 15.0 {
            16
        } else {
            0
        };
        let guide = c.guide_cards.contains(&class);
        let (title, entry, reasons, measured) = if c.id == QWEN4 {
            let (t, e, r) = qwen4_entry(main);
            (t.to_string(), e, r, true)
        } else {
            let ctx = if vram >= 30.0 { 262144 } else { 65536 };
            let mut entry = json!({"gpu": main.index.to_string(), "max-context": ctx});
            let mut reasons = json!({
                "gpu": format!("the {}, the main card", main.name),
                "max-context": if kind == "ram" { "a modest context leaves the card's memory to the experts" } else { "the context the guide lists for this card size" },
            });
            // on a 32 GB card fp16 KV at 262,144 tokens does not start beside these models (the engine's --gpu-plan)
            if let Some((kv, ctx, why_kv, why_ctx)) = big_card_kv(c.id).filter(|_| vram >= 30.0) {
                entry["kv"] = json!(kv);
                entry["max-context"] = json!(ctx);
                reasons["kv"] = json!(why_kv);
                reasons["max-context"] = json!(why_ctx);
            }
            (format!("{} on one {} GB card", c.id, vram.round()), entry, reasons, guide)
        };
        out.push(Setup {
            title,
            model: c.id.into(),
            measured: measured && kind != "no",
            source: c.source.into(),
            entry: if kind == "no" { json!({}) } else { entry },
            reasons: if kind == "no" { json!({}) } else { reasons },
            fit: kind.into(),
            fit_note: note,
            pack_gib: c.pack_gib,
            vram_gib: vram_need.ceil() as u64,
            ram_gib: ram_need.ceil() as u64,
            speed_tps: speed.map(|x| x.tps),
            recommended: false,
            why: String::new(),
        });
        if c.id == QWEN4 && kind == "vram" {
            if let Some(peer) = second.filter(|_| main.vram_mib >= 30_000) {
                out.push(Setup {
                    title: format!("{} with {} as the peer expert tier", main.name, peer.name),
                    model: QWEN4.into(),
                    measured: false,
                    source: "configuration/examples.md#a-gpu-and-a-smaller-second-card-peer-expert-tier".into(),
                    entry: json!({"gpu": format!("{},{}", main.index, peer.index), "gpu-mode": "peer", "kv": "int8",
                                  "max-context": 262144, "vision": 1}),
                    reasons: json!({
                        "gpu": format!("the {} as the main card and the {} beside it", main.name, peer.name),
                        "gpu-mode": "peer: the second card holds experts the first has no room for",
                        "kv": KV_INT8,
                        "max-context": "as on one 32 GB card",
                        "vision": format!("the image encoder runs on GPU {}", peer.index),
                    }),
                    fit: "vram".into(),
                    fit_note: format!("the {} holds the experts the {card} has no room for", short_card(&peer.name)),
                    pack_gib: c.pack_gib,
                    vram_gib: vram_need.ceil() as u64,
                    ram_gib: ram_need.ceil() as u64,
                    speed_tps: None,
                    recommended: false,
                    why: String::new(),
                });
            }
        }
    }
    let rank = |s: &Setup| match s.fit.as_str() {
        "vram" => 0,
        "ram" => 1,
        _ => 2,
    };
    out.sort_by_key(rank); // stable: the table's order within a tier
                           // the pick: the fastest measured setup that fits, else the first in order that fits and was listed for this card
    let fits = |s: &Setup| s.fit != "no" && !s.title.contains("peer expert tier");
    let pick = out
        .iter()
        .enumerate()
        .filter(|(_, s)| fits(s) && s.speed_tps.is_some())
        .max_by_key(|(_, s)| s.speed_tps)
        .map(|(i, _)| i)
        .or_else(|| {
            // Qwen4 is the pick when it fits, in RAM too; otherwise the first that fits (those on the card come first)
            out.iter().position(|s| fits(s) && s.model == QWEN4).or_else(|| out.iter().position(fits))
        });
    if let Some(i) = pick {
        let mut s = out.remove(i);
        s.recommended = true;
        s.why = why(&s, &out, &card, vram, ram);
        out.insert(0, s);
    }
    out
}

/// What was chosen and why, in plain words.
fn why(s: &Setup, rest: &[Setup], card: &str, vram: f64, ram: f64) -> String {
    let head = format!("The {card} has {:.0} GB and this PC has {:.0} GB of free RAM.", vram.round(), ram.round());
    if let Some(t) = s.speed_tps {
        return format!(
            "{head} Of the models that fit, this one is the fastest on this card: up to {t} tokens a second."
        );
    }
    let qwen4_no = rest.iter().find(|r| r.model == QWEN4 && r.fit == "no");
    match (s.model.as_str() == QWEN4, s.fit.as_str()) {
        (true, "vram") => format!("{head} Qwen4 fits on the card, so it is the pick."),
        (true, _) => format!("{head} Qwen4 is too big for the card alone, so its experts that do not fit stay in RAM, and this PC has the RAM for that. Its guide measured it on a 16 GB card."),
        (false, "vram") => format!("{head} {} fits entirely on the card{}.", s.model, qwen4_no.map(|q| format!(", and Qwen4 does not: {}", q.fit_note)).unwrap_or_default()),
        _ => format!("{head} {} keeps what fits on the card and the rest in RAM{}.", s.model, qwen4_no.map(|q| format!(", and Qwen4 does not: {}", q.fit_note)).unwrap_or_default()),
    }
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
mod tests {
    use super::*;
    use crate::hw::Gpu;

    fn machine_ram(gpus: &[(u64, &str)], ram_free_gib: u64) -> Machine {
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

    fn machine(gpus: &[(u64, &str)]) -> Machine {
        machine_ram(gpus, 100)
    }

    #[test]
    fn planning_uses_only_compatible_device_numbers() {
        let m = machine(&[(16384, "12.0"), (24576, "8.9"), (16384, "12.1")]);
        assert_eq!(compatible(&m).map(|g| g.index).collect::<Vec<_>>(), [0, 2]);
    }

    #[test]
    fn measured_setups_by_card_class() {
        let s = setups(&machine(&[(32607, "12.0"), (16311, "12.0")]), &[]);
        assert!(s[0].measured && s[0].entry["max-context"] == 262144 && s[0].recommended && s[0].fit == "vram");
        assert!(!s[1].measured, "the peer pair is offered, not preselected");
        assert_eq!(s[1].entry["gpu"], "0,1");
        assert_eq!(setups(&machine(&[(16311, "12.0")]), &[])[0].entry["max-context"], 262144);
        assert_eq!(setups(&machine(&[(12000, "12.0")]), &[])[0].entry["kv"], "nvfp4");
        for setup in &s {
            let keys: Vec<_> = setup.entry.as_object().unwrap().keys().collect();
            assert_eq!(keys, setup.reasons.as_object().unwrap().keys().collect::<Vec<_>>(), "a reason for every key");
        }
        assert!(setups(&machine(&[(24000, "8.9")]), &[]).is_empty());
        // what the engine's plan starts on a 32 GB card, never fp16 at 262,144 tokens for these two
        let of = |id: &str| s.iter().find(|x| x.model == id).unwrap().entry.clone();
        assert_eq!(of("Qwen3.8-27B"), json!({"gpu": "0", "kv": "int8", "max-context": 262144}));
        assert_eq!(of("Gemma-4-31B"), json!({"gpu": "0", "kv": "fp8", "max-context": 131072}));
        assert_eq!(of("Gemma-4-12B"), json!({"gpu": "0", "max-context": 262144}));
    }

    #[test]
    fn a_16_gb_card_picks_by_the_ram_it_has() {
        // plenty of RAM: Qwen4 with its experts in RAM, as its guide measured on a 16 GB card
        let s = setups(&machine_ram(&[(16311, "12.0")], 96), &[]);
        assert_eq!((s[0].model.as_str(), s[0].fit.as_str()), (QWEN4, "ram"));
        assert!(s[0].why.contains("stay in RAM") && s[0].why.contains("16 GB"), "{}", s[0].why);
        // little RAM: Qwen4 does not fit, a model that sits on the card does, and the note says why
        let s = setups(&machine_ram(&[(16311, "12.0")], 24), &[]);
        assert_eq!(
            (s[0].model.as_str(), s[0].fit.as_str()),
            ("Gemma-4-12B", "vram"),
            "{:?}",
            s.iter().map(|x| (&x.model, &x.fit)).collect::<Vec<_>>()
        );
        assert!(s[0].why.contains("does not: ") && s[0].why.contains("GB of free RAM"), "{}", s[0].why);
        let q = s.iter().find(|x| x.model == QWEN4).unwrap();
        assert_eq!(q.fit, "no");
        assert!(q.entry.as_object().unwrap().is_empty());
        // the fitting ones come before those that do not
        let tiers: Vec<_> = s.iter().map(|x| x.fit.as_str()).collect();
        assert!(tiers.windows(2).all(|w| w[0] <= w[1] || w[0] == "ram" && w[1] == "no" || w[0] == "vram"), "{tiers:?}");
        // a 5090 holds Qwen4 whatever the RAM says
        assert_eq!(setups(&machine_ram(&[(32607, "12.0")], 24), &[])[0].model, QWEN4);
    }

    #[test]
    fn a_measured_speed_beats_the_default_order_and_shows_only_when_measured() {
        let m = machine_ram(&[(16311, "12.0")], 96); // the card is named "g0" by this helper
        let speed = |model: &str, quant: &str, tps: u32, runs: usize| Speed {
            model: model.to_lowercase(),
            quant: quant.into(),
            card: card_key("g0"),
            tps,
            runs,
        };
        assert!(setups(&m, &[]).iter().all(|s| s.speed_tps.is_none()), "no runs, no number");
        let table = [speed("Gemma-4-12B", "FP8", 153, 3), speed(QWEN4, "NVFP4", 88, 12)];
        let s = setups(&m, &table);
        assert_eq!((s[0].model.as_str(), s[0].speed_tps), ("Gemma-4-12B", Some(153)));
        assert!(s[0].why.contains("up to 153 tokens a second") && !s[0].why.contains("people"), "{}", s[0].why);
        assert_eq!(s.iter().find(|x| x.model == QWEN4).unwrap().speed_tps, Some(88));
        // a speed for another card, or for a quant Basalt does not download, is not used
        let other = [
            Speed { card: card_key("RTX 5090"), ..speed("Gemma-4-12B", "FP8", 259, 5) },
            speed("Gemma-4-12B", "NVFP4", 400, 5),
        ];
        let s = setups(&m, &other);
        assert_eq!(s[0].model, QWEN4);
        assert!(s.iter().all(|x| x.speed_tps.is_none()));
        // a model that does not fit is not recommended for its speed
        let thin = machine_ram(&[(16311, "12.0")], 24);
        assert_eq!(setups(&thin, &[speed(QWEN4, "NVFP4", 999, 9)])[0].model, "Gemma-4-12B");
    }

    #[test]
    fn aliases_are_the_first_word_of_the_id() {
        assert_eq!(alias("Qwen4-35B-A3B"), "qwen4");
        assert_eq!(alias("Qwen3.8-Flash-Next"), "qwen3");
        assert_eq!(alias("-"), "model");
    }

    #[test]
    fn setups_use_keys_and_kv_values_basalt_accepts() {
        let flags = include_str!("testdata/flags.toml");
        let kv_doc = flags.lines().find(|l| l.starts_with("kv.doc")).unwrap();
        // the formats the reference lists for a model, by the name it gives it
        let accepted = |name: &str| -> Vec<&str> {
            let list = kv_doc.split(&format!("{name}: ")).nth(1).unwrap().split(';').next().unwrap();
            list.split('`').skip(1).step_by(2).collect()
        };
        assert!(accepted("Qwen4-35B-A3B").contains(&"int8") && !accepted("Qwen4-35B-A3B").contains(&"q4_0"));
        for gpus in [&[(32607, "12.0"), (16311, "12.0")][..], &[(16311, "12.0")], &[(12000, "12.0")]] {
            for setup in setups(&machine(gpus), &[]).iter().filter(|s| s.fit != "no") {
                for (key, value) in setup.entry.as_object().unwrap() {
                    assert!(
                        flags.lines().any(|l| l.starts_with(&format!("{key}.flag "))),
                        "{key} is not a Basalt flag"
                    );
                    if key == "kv" {
                        let name = if setup.model.starts_with("Gemma-4") { "Gemma 4" } else { setup.model.as_str() };
                        assert!(accepted(name).contains(&value.as_str().unwrap()), "kv {value} in {}", setup.title);
                    }
                }
            }
        }
    }

    #[test]
    fn apply_replaces_the_same_pack_and_keeps_the_rest() {
        let s = &setups(&machine(&[(32607, "12.0")]), &[])[0];
        let cur = json!({"version": 2, "engine": {"idle-sleep": 300}, "models": [{"model": "/m/a.basalt"}, {"model": "/m/q.basalt", "kv": "fp16"}]});
        let out = apply(&cur, s, "/m/q.basalt", "qwen4");
        assert_eq!(out["models"].as_array().unwrap().len(), 2);
        assert_eq!(out["models"][0]["kv"], "int8");
        assert_eq!(out["models"][0]["alias"], "qwen4");
        assert_eq!(out["engine"]["idle-sleep"], 300);
    }
}

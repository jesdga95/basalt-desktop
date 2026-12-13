//! Recommended setups from the configurations Basalt's docs measured (docs/configuration/examples.md and the model
//! guides). A setup measured on this machine's card class is marked measured; anything else is offered as unmeasured
//! and never preselected. The app does no memory math: the engine's own checks run when the config is written.
use serde::Serialize;
use serde_json::{json, Value};

use crate::hw::Machine;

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
}

const QWEN4: &str = "Qwen4-35B-A3B";
const KV_INT8: &str = "half of fp16's KV memory; the reference's recommendation for Qwen4-35B-A3B";

pub fn setups(m: &Machine) -> Vec<Setup> {
    let blackwell: Vec<_> = m.gpus.iter().filter(|g| g.sm == "12.0" || g.sm == "12.1").collect();
    let Some(main) = blackwell.first() else { return Vec::new() };
    let second = blackwell.get(1);
    let mut out = Vec::new();
    if main.vram_mib >= 30_000 {
        out.push(Setup {
            title: "One 32 GB card, every expert resident".into(),
            model: QWEN4.into(),
            measured: true,
            source: "configuration/examples.md#one-gpu-32-gb-and-ram".into(),
            entry: json!({"gpu": main.index.to_string(), "kv": "int8", "max-context": 262144}),
            reasons: json!({
                "gpu": format!("the {}, the main card{}", main.name,
                               second.map(|p| format!("; GPU {} can join later as a peer", p.index)).unwrap_or_default()),
                "kv": KV_INT8,
                "max-context": "the context measured for one 32 GB card with the model and RAM",
            }),
        });
        if let Some(peer) = second {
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
            });
        }
    } else if main.vram_mib >= 15_000 {
        out.push(Setup {
            title: "One 16 GB card, experts that do not fit in RAM".into(),
            model: QWEN4.into(),
            measured: true,
            source: "models/qwen4-35b-a3b.md#memory-and-cards".into(),
            entry: json!({"gpu": main.index.to_string(), "kv": "int8", "max-context": 262144}),
            reasons: json!({
                "gpu": format!("the {}; the experts that do not fit stay in RAM", main.name),
                "kv": KV_INT8,
                "max-context": "the context of the guide's command; the shipped profile was learned on a 16 GB card",
            }),
        });
    } else {
        out.push(Setup {
            title: "A low-VRAM card".into(),
            model: QWEN4.into(),
            measured: true,
            source: "configuration/examples.md#a-low-vram-card".into(),
            entry: json!({"gpu": main.index.to_string(), "kv": "nvfp4", "max-context": 65536, "vram-reserve-mib": 1024}),
            reasons: json!({
                "gpu": format!("the {}", main.name),
                "kv": "4-bit KV after rotation, about half of int8's memory",
                "max-context": "a short context keeps the KV cache small",
                "vram-reserve-mib": "1 GiB kept free on the card for graphs and scratch",
            }),
        });
    }
    out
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

    fn machine(gpus: &[(u64, &str)]) -> Machine {
        Machine {
            os: "linux".into(),
            os_name: String::new(),
            arch: "x64".into(),
            glibc: None,
            cpu: String::new(),
            cores: 1,
            ram_mib: 0,
            ram_free_mib: 0,
            disks: vec![],
            gpus: gpus
                .iter()
                .enumerate()
                .map(|(i, (v, sm))| Gpu {
                    index: i as u32,
                    name: format!("g{i}"),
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

    #[test]
    fn measured_setups_by_card_class() {
        let s = setups(&machine(&[(32607, "12.0"), (16311, "12.0")]));
        assert!(s[0].measured && s[0].entry["max-context"] == 262144);
        assert!(!s[1].measured, "the peer pair is offered, not preselected");
        assert_eq!(s[1].entry["gpu"], "0,1");
        assert_eq!(setups(&machine(&[(16311, "12.0")]))[0].entry["max-context"], 262144);
        assert_eq!(setups(&machine(&[(12000, "12.0")]))[0].entry["kv"], "nvfp4");
        for setup in &s {
            let keys: Vec<_> = setup.entry.as_object().unwrap().keys().collect();
            assert_eq!(keys, setup.reasons.as_object().unwrap().keys().collect::<Vec<_>>(), "a reason for every key");
        }
        assert!(setups(&machine(&[(24000, "8.9")])).is_empty());
    }

    /// Every key a setup writes is a flag Basalt declares, and every kv value is one Qwen4-35B-A3B accepts, as
    /// Basalt's data/flags.toml on main says (testdata/flags.toml holds its rows).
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
        let qwen4 = kv_doc.split("Qwen4-35B-A3B: ").nth(1).unwrap().split(';').next().unwrap();
        let accepted: Vec<&str> = qwen4.split('`').skip(1).step_by(2).collect();
        assert!(accepted.contains(&"int8") && !accepted.contains(&"q4_0"), "{accepted:?}");
        for gpus in [&[(32607, "12.0"), (16311, "12.0")][..], &[(16311, "12.0")], &[(12000, "12.0")]] {
            for setup in setups(&machine(gpus)) {
                for (key, value) in setup.entry.as_object().unwrap() {
                    assert!(
                        flags.lines().any(|l| l.starts_with(&format!("{key}.flag "))),
                        "{key} is not a Basalt flag"
                    );
                    if key == "kv" {
                        assert!(accepted.contains(&value.as_str().unwrap()), "kv {value} in {}", setup.title);
                    }
                }
            }
        }
    }

    #[test]
    fn apply_replaces_the_same_pack_and_keeps_the_rest() {
        let s = &setups(&machine(&[(32607, "12.0")]))[0];
        let cur = json!({"version": 2, "engine": {"idle-sleep": 300}, "models": [{"model": "/m/a.basalt"}, {"model": "/m/q.basalt", "kv": "fp16"}]});
        let out = apply(&cur, s, "/m/q.basalt", "qwen4");
        assert_eq!(out["models"].as_array().unwrap().len(), 2);
        assert_eq!(out["models"][0]["kv"], "int8");
        assert_eq!(out["models"][0]["alias"], "qwen4");
        assert_eq!(out["engine"]["idle-sleep"], 300);
    }
}

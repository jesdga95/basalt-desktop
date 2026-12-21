//! Repository paths stay intact for downloads. The local inventory and transfer IDs use only the file name.
//!
//! A catalog model's versions are the pack files its `packs` names (the engine's docs/models/models.json). A catalog
//! from before `packs` (an older engine's) names only the repository: its model has one version, the pack `pick`
//! chooses there. `versions` and `model_of` are the one place that difference is read.
use serde_json::Value;

/// A pack's local name, independent of the host's path separator.
pub fn local_name(path: &str) -> Option<&str> {
    let name = path.rsplit('/').next()?;
    (name.ends_with(".basalt") && !name.starts_with('.') && !name.contains(['\\', ':'])).then_some(name)
}

/// Prefer the requested model, then NVFP4, then repository order. Single-model repositories
/// sometimes use a different naming convention, so keep their first preferred pack as a fallback.
pub fn pick<'a, T>(files: &'a [T], model: &str, path: impl Fn(&T) -> &str) -> Option<&'a T> {
    let model = model.to_ascii_lowercase();
    files
        .iter()
        .filter_map(|file| {
            let name = local_name(path(file))?.to_ascii_lowercase();
            Some((file, (!name.starts_with(&model), !name.contains("nvfp4"))))
        })
        .min_by_key(|(_, rank)| *rank)
        .map(|(file, _)| file)
}

/// The file names a catalog entry's `packs` lists; None for an entry from before `packs`.
pub fn names(model: &Value) -> Option<Vec<&str>> {
    Some(model.get("packs")?.as_array()?.iter().filter_map(Value::as_str).collect())
}

/// The catalog entry a pack file belongs to: the model whose `packs` names it. A model without `packs` (an older
/// engine's catalog) claims the files whose name starts with its id, the longest id first.
pub fn model_of<'a>(file: &str, catalog: &'a Value) -> Option<&'a Value> {
    let name = local_name(file).unwrap_or(file);
    let models = catalog["models"].as_array()?;
    if let Some(m) = models.iter().find(|m| names(m).is_some_and(|l| l.contains(&name))) {
        return Some(m);
    }
    let lower = name.to_ascii_lowercase();
    models
        .iter()
        .filter(|m| names(m).is_none())
        .filter_map(|m| Some((m, m["id"].as_str().filter(|id| !id.is_empty())?)))
        .filter(|(_, id)| lower.starts_with(&id.to_ascii_lowercase()))
        .max_by_key(|(_, id)| id.len())
        .map(|(m, _)| m)
}

/// A catalog model's versions among a repository's files, in the catalog's order. A model without `packs` has one: the
/// file `pick` chooses.
pub fn versions<'a, T>(model: &Value, files: &'a [T], path: impl Fn(&T) -> &str) -> Vec<&'a T> {
    match names(model) {
        Some(names) => {
            names.into_iter().filter_map(|n| files.iter().find(|f| local_name(path(f)) == Some(n))).collect()
        }
        None => pick(files, model["id"].as_str().unwrap_or_default(), path).into_iter().collect(),
    }
}

/// A format Blackwell runs natively on its tensor cores, by the pack's file name: NVFP4, MXFP8, MXFP4 or FP8.
pub fn native(file: &str) -> bool {
    let name = local_name(file).unwrap_or(file);
    let stem = name.strip_suffix(".basalt").unwrap_or(name).to_ascii_uppercase();
    stem.split('-').any(|t| matches!(t, "NVFP4" | "MXFP8" | "MXFP4" | "FP8" | "F8"))
}

/// How many versions a catalog model has: its `packs`, or one.
pub fn count(model: &Value) -> usize {
    names(model).map_or(1, |n| n.len().max(1))
}

/// The quant of a pack as the community runs name it, from its file name: NVFP4, MXFP8, MXFP4, FP8, else its last part.
pub fn quant_of(file: &str) -> String {
    let name = local_name(file).unwrap_or(file);
    let stem = name.strip_suffix(".basalt").unwrap_or(name).to_uppercase();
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

/// Where the engine's plan of a version puts it, best first: every weight on the cards (one or across several), the
/// routed experts they do not hold in RAM, or some of those read from the SSD.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    Cards,
    Ram,
    Ssd,
}

/// A version's fit from the engine's plan: its tier and the bytes of routed experts it keeps off the cards.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fit {
    pub tier: Tier,
    pub off_cards: u64,
}

/// The bytes of routed experts a plan leaves off the cards, each the size of the pack's mean expert.
fn off_cards(plan: &Value) -> u64 {
    let (host, experts) = (&plan["memory"]["host"], &plan["memory"]["experts"]);
    let (off, all) = (host["experts"].as_f64().unwrap_or(0.), experts["total"].as_f64().unwrap_or(0.));
    let bytes = experts["bytes"].as_f64().unwrap_or(0.);
    if all > 0. {
        (off.min(all) * bytes / all).round() as u64
    } else {
        0
    }
}

/// The RAM a plan's experts take. The engine can count a copy of every expert (`host.expert_bytes`); where RAM has no
/// room for that, only the ones no card holds have to be there.
pub fn ram_experts(plan: &Value) -> u64 {
    let host = &plan["memory"]["host"];
    let counted = host["expert_bytes"].as_u64().unwrap_or(0);
    match (host["total"].as_u64(), host["available"].as_u64(), off_cards(plan)) {
        (Some(total), Some(free), off) if total > free && off > 0 => counted.min(off),
        _ => counted,
    }
}

/// The RAM a plan needs: its total, with the experts `ram_experts` counts.
pub fn ram_need(plan: &Value) -> u64 {
    let host = &plan["memory"]["host"];
    let total = host["total"].as_u64().unwrap_or(0);
    total - host["expert_bytes"].as_u64().unwrap_or(0).min(total) + ram_experts(plan).min(total)
}

/// The fit a plan (`POST /m/v1/models/fit`, or the engine's `--gpu-plan` answer) gives; None when it does not start: the
/// engine's verdict is "no", it reports an error, or a plan that names no experts needs more RAM than is free. The plan
/// has no word for the SSD: experts are read from it when those off the cards are more than the RAM that holds them, or
/// than the RAM that is free.
pub fn fit(plan: &Value) -> Option<Fit> {
    if !plan["error"].as_str().unwrap_or("").is_empty() {
        return None;
    }
    let host = &plan["memory"]["host"];
    match plan["memory"]["verdict"].as_str()? {
        "fits" => Some(Fit { tier: Tier::Cards, off_cards: 0 }),
        "ram" => {
            let off = off_cards(plan);
            let short = host["available"].as_u64().is_some_and(|free| ram_need(plan) > free);
            if short && off == 0 {
                return None;
            }
            // 1%: experts differ a little in size between layers
            let held = host["expert_bytes"].as_u64().unwrap_or(off);
            let spills = (held as f64) < off as f64 * 0.99;
            Some(Fit { tier: if short || spills { Tier::Ssd } else { Tier::Ram }, off_cards: off })
        }
        _ => None,
    }
}

/// One version of a model as the pick sees it.
#[derive(Debug, Clone, Copy)]
pub struct Version<'a> {
    pub file: &'a str,
    pub size: u64,
    /// None when the version does not start here.
    pub fit: Option<Fit>,
}

/// The version to recommend. The best tier any version reaches comes first. Inside it a native format goes before the
/// others: on the cards the largest native one, in RAM the native one that keeps the least there; with no native one, the
/// largest that stays in the tier. When the best tier reads from the SSD, the smallest, native or not. None when no
/// version starts.
pub fn recommend(versions: &[Version]) -> Option<usize> {
    let tier = versions.iter().filter_map(|v| v.fit).map(|f| f.tier).min()?;
    versions
        .iter()
        .enumerate()
        .filter_map(|(i, v)| v.fit.filter(|f| f.tier == tier).map(|f| (i, f, v)))
        .min_by_key(|(_, f, v)| {
            let largest = u64::MAX - v.size;
            match (tier, native(v.file)) {
                (Tier::Ssd, _) => (false, v.size, 0),
                (Tier::Ram, true) => (false, f.off_cards, largest),
                (_, native) => (!native, largest, 0),
            }
        })
        .map(|(i, _, _)| i)
}

/// The version a model shows before any is planned: its smallest.
pub fn smallest(versions: &[Version]) -> Option<usize> {
    versions.iter().enumerate().min_by_key(|(_, v)| v.size).map(|(i, _)| i)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn directory_names_never_affect_pack_selection() {
        let files = ["q/nvfp4/other.basalt", "nvfp4/q-F8.basalt", "v/Q-NVFP4.basalt", "v/q-nvfp4-2.basalt"];
        assert_eq!(pick(&files, "q", |p| p), Some(&files[2]));
        assert_eq!(pick(&files[..2], "q", |p| p), Some(&files[1]));
        assert_eq!(pick(&files, "unknown", |p| p), Some(&files[2]));
        assert_eq!(local_name(files[2]), Some("Q-NVFP4.basalt"));
        assert!(pick(&[".hidden.basalt", "notes.txt", "folder/"], "q", |p| p).is_none());
    }

    fn catalog() -> Value {
        json!({"models": [
            {"id": "Qwen3.8-Flash-Next", "packs": ["Qwen3.8-FN-UD-IQ1_S.basalt", "Qwen3.8-FN-NVFP4-DQ6_K.basalt"]},
            {"id": "Qwen3.8-27B", "packs": ["Qwen3.8-27B-QUASAR-NVFP4.basalt"]},
            {"id": "Gemma-4-26B-A4B", "packs": ["Gemma-4-26B-A4B-it-NVFP4-F8.basalt"]},
            {"id": "GLM-5.3-Flash", "pack": null}
        ]})
    }

    #[test]
    fn files_belong_to_the_model_that_lists_them() {
        let cat = catalog();
        let id = |f: &str| model_of(f, &cat).map(|m| m["id"].as_str().unwrap().to_owned());
        // the Flash-Next packs do not start with the model's id
        assert_eq!(id("Qwen3.8-FN-UD-IQ1_S.basalt").as_deref(), Some("Qwen3.8-Flash-Next"));
        assert_eq!(id("sub/Qwen3.8-FN-NVFP4-DQ6_K.basalt").as_deref(), Some("Qwen3.8-Flash-Next"));
        assert_eq!(id("Qwen3.8-27B-QUASAR-NVFP4.basalt").as_deref(), Some("Qwen3.8-27B"));
        // a model that lists its packs claims no other file by its name
        assert_eq!(id("Qwen3.8-27B-custom.basalt"), None);
        assert_eq!(id("Qwen3.8-FN-Q3.basalt"), None);
        // a model without a list still claims files by its id
        assert_eq!(id("GLM-5.3-Flash-UD-IQ1_S.basalt").as_deref(), Some("GLM-5.3-Flash"));
    }

    #[test]
    fn an_older_catalog_matches_by_id_and_has_one_version() {
        let cat = json!({"models": [{"id": "Qwen4-35B-A3B"}, {"id": "Qwen3.8-Flash-Next"}, {"id": "Qwen3.8"}]});
        let id = |f: &str| model_of(f, &cat).map(|m| m["id"].as_str().unwrap().to_owned());
        assert_eq!(id("Qwen4-35B-A3B-MXFP8.basalt").as_deref(), Some("Qwen4-35B-A3B"));
        assert_eq!(id("qwen3.8-flash-next-x.basalt").as_deref(), Some("Qwen3.8-Flash-Next"), "the longest id wins");
        let files = ["Qwen4-35B-A3B-MXFP8.basalt", "Qwen4-35B-A3B-NVFP4.basalt"];
        assert_eq!(versions(&cat["models"][0], &files, |f| f), vec![&files[1]]);
    }

    #[test]
    fn versions_follow_the_catalog_order() {
        let cat = catalog();
        let files =
            ["Qwen3.8-FN-Q8_0.basalt", "Qwen3.8-FN-NVFP4-DQ6_K.basalt", "x/Qwen3.8-FN-UD-IQ1_S.basalt", "README.md"];
        assert_eq!(versions(&cat["models"][0], &files, |f| f), vec![&files[2], &files[1]]);
        assert!(versions(&cat["models"][1], &files, |f| f).is_empty());
        let gemma =
            ["Gemma-4-12B-it-F8.basalt", "Gemma-4-26B-A4B-it-NVFP4-F8.basalt", "Gemma-4-31B-it-NVFP4-F8.basalt"];
        assert_eq!(versions(&cat["models"][2], &gemma, |f| f), vec![&gemma[1]]);
    }

    #[test]
    fn native_formats_by_name() {
        for n in ["Q-NVFP4.basalt", "Q-NVFP4-DQ8.basalt", "Q-MXFP8.basalt", "M-Preview-MXFP4.basalt", "G-it-F8.basalt"]
        {
            assert!(native(n), "{n}");
        }
        for n in ["Q-UD-IQ1_S.basalt", "Q-Q8_0.basalt", "Q-UD-Q4_K_XL.basalt", "nvfp4/Q-Q8_0.basalt"] {
            assert!(!native(n), "{n}");
        }
    }

    /// An engine plan of a mixture-of-experts version: `experts` routed experts of `each` bytes, `off` of them off the
    /// cards, of which `ram` fit in RAM.
    fn plan(verdict: &str, experts: u64, each: u64, off: u64, ram: u64) -> Value {
        json!({"error": "", "memory": {"verdict": verdict, "experts": {"total": experts, "bytes": experts * each},
               "host": {"experts": off, "expert_bytes": ram * each, "total": ram * each, "available": 1u64 << 40}}})
    }

    #[test]
    fn fits_from_the_engine_plan() {
        assert_eq!(fit(&plan("fits", 10, 5, 0, 0)), Some(Fit { tier: Tier::Cards, off_cards: 0 }));
        assert_eq!(fit(&plan("ram", 10, 5, 4, 4)), Some(Fit { tier: Tier::Ram, off_cards: 20 }));
        // experts past what RAM holds are read from the SSD: they count off the cards too
        assert_eq!(fit(&plan("ram", 10, 5, 8, 3)), Some(Fit { tier: Tier::Ssd, off_cards: 40 }));
        // a plan that counts a copy of every expert, as Flash-Next's does: only the 20 bytes off the cards need the RAM
        let copy = |free: u64| {
            let mut p = plan("ram", 10, 5, 4, 10);
            p["memory"]["host"]["total"] = json!(53);
            p["memory"]["host"]["available"] = json!(free);
            p
        };
        let on = |tier| Some(Fit { tier, off_cards: 20 });
        assert_eq!((fit(&copy(53)), ram_experts(&copy(53)), ram_need(&copy(53))), (on(Tier::Ram), 50, 53));
        assert_eq!((fit(&copy(52)), ram_experts(&copy(52)), ram_need(&copy(52))), (on(Tier::Ram), 20, 23));
        assert_eq!(fit(&copy(22)), on(Tier::Ssd));
        assert_eq!(fit(&plan("no", 10, 5, 0, 0)), None);
        let mut short = plan("ram", 0, 0, 0, 0);
        short["memory"]["host"]["total"] = json!(2);
        short["memory"]["host"]["available"] = json!(1);
        assert_eq!(fit(&short), None, "a plan that needs more RAM than is free does not start");
        let mut failed = plan("fits", 10, 5, 0, 0);
        failed["error"] = json!("no CUDA device");
        assert_eq!(fit(&failed), None);
        assert_eq!(fit(&json!({"update": "Update the engine to see the fit"})), None);
    }

    /// The prototype's machines (~/agent/brand/prototypes/proto-quantpicker): the cards' GB and the RAM's GB.
    const MACHINES: [(&str, &[f64], f64); 4] = [
        ("RTX 5090 · 64 GB RAM", &[32.], 64.),
        ("RTX 5060 Ti · 32 GB RAM", &[16.], 32.),
        ("RTX 5090 + RTX 5060 Ti · 128 GB RAM", &[32., 16.], 128.),
        ("2x RTX PRO 6000 · 384 GB RAM", &[96., 96.], 384.),
    ];
    /// The prototype's models with several versions: the pack files and their sizes in GB (the Hugging Face listing),
    /// the cards a model takes and the card memory it needs before any expert.
    /// A pack file's quant and its size in GB.
    type Packs = &'static [(&'static str, f64)];
    const MODELS: [(&str, usize, f64, Packs); 3] = [
        (
            "Qwen3.8-FN-",
            8,
            10.,
            &[
                ("UD-IQ1_S", 70.41),
                ("UD-IQ1_M", 72.03),
                ("UD-IQ2_XS", 79.86),
                ("UD-IQ3_XXS", 87.60),
                ("UD-IQ4_XS", 97.65),
                ("UD-Q4_K_XL", 115.31),
                ("NVFP4-DQ6_K", 131.68),
                ("NVFP4-DQ8", 132.37),
                ("UD-Q5_K_XL", 162.26),
                ("UD-Q6_K_XL", 173.14),
                ("Q8_0", 192.20),
            ],
        ),
        ("Qwen4-35B-A3B-", 8, 6., &[("NVFP4", 34.38), ("MXFP8", 61.87)]),
        ("DeepSeek-V4.1-Flash-1017-", 5, 20., &[("UD-IQ1_M", 259.97), ("UD-IQ2_XXS", 285.47), ("NVFP4", 428.42)]),
    ];

    /// The prototype's stand-in for the engine's plan (its `fitOf`): 1.5 GB a card for the engine and KV, 8 GB of RAM
    /// for the system, the experts that do not fit on the cards in RAM and then on the SSD; in 0.01 GB experts.
    fn estimate(gb: f64, gpus: usize, floor: f64, cards: &[f64], ram: f64) -> Value {
        let used: Vec<f64> = cards.iter().take(gpus.max(1)).map(|c| c - 1.5).collect();
        let vram: f64 = used.iter().sum();
        let unit = |x: f64| (x * 100.).round() as u64;
        let experts = unit(gb);
        if gb <= vram {
            return plan("fits", experts, 1, 0, 0);
        }
        if floor > used[0] {
            return plan("no", experts, 1, 0, 0);
        }
        let off = unit(gb - vram);
        plan("ram", experts, 1, off, off.min(unit(ram - 8.)))
    }

    #[test]
    fn the_pick_on_the_prototypes_machines() {
        // Jay's rule, 2026-12-21
        let expected = [
            ["UD-IQ2_XS", "UD-IQ1_S", "NVFP4-DQ6_K", "NVFP4-DQ8"],
            ["NVFP4", "NVFP4", "NVFP4", "MXFP8"],
            ["UD-IQ1_M", "", "UD-IQ1_M", "NVFP4"],
        ];
        for ((prefix, gpus, floor, packs), want) in MODELS.iter().zip(expected) {
            for ((machine, cards, ram), want) in MACHINES.iter().zip(want) {
                let files: Vec<String> = packs.iter().map(|(q, _)| format!("{prefix}{q}.basalt")).collect();
                let plans: Vec<Value> = packs.iter().map(|(_, gb)| estimate(*gb, *gpus, *floor, cards, *ram)).collect();
                let list: Vec<Version> = files
                    .iter()
                    .zip(packs.iter())
                    .zip(&plans)
                    .map(|((file, (_, gb)), p)| Version { file, size: (gb * 1e9) as u64, fit: fit(p) })
                    .collect();
                let got = recommend(&list).map_or("", |i| packs[i].0);
                assert_eq!(got, want, "{prefix} on {machine}");
            }
        }
    }

    #[test]
    fn the_rule_inside_each_tier() {
        let at = |tier, off_cards| Some(Fit { tier, off_cards });
        let v = |file, size, fit| Version { file, size, fit };
        let picked = |list: &[Version]| recommend(list).map(|i| list[i].file.to_owned());
        let (cards, ram, ssd) = (at(Tier::Cards, 0), |n| at(Tier::Ram, n), |n| at(Tier::Ssd, n));
        let is = |list: &[Version], file: &str| assert_eq!(picked(list).as_deref(), Some(file));
        // on the cards: the largest native one, before a larger other one
        is(&[v("m-Q8_0", 30, cards), v("m-NVFP4", 10, cards), v("m-MXFP8", 20, cards)], "m-MXFP8");
        is(&[v("m-UD-IQ1_S", 5, cards), v("m-Q8_0", 30, cards)], "m-Q8_0");
        // in RAM: the native one that keeps the least there; with none, the largest
        is(&[v("m-MXFP8", 20, ram(9)), v("m-UD-IQ1_S", 5, ram(1)), v("m-NVFP4", 10, ram(5))], "m-NVFP4");
        is(&[v("m-UD-IQ1_S", 5, ram(1)), v("m-UD-IQ2_XS", 8, ram(4)), v("m-Q8_0", 30, ssd(20))], "m-UD-IQ2_XS");
        // a better tier beats a native format in a worse one
        is(&[v("m-NVFP4", 10, ram(5)), v("m-UD-IQ1_S", 5, cards)], "m-UD-IQ1_S");
        // from the SSD: the smallest, native or not
        is(&[v("m-NVFP4", 10, ssd(5)), v("m-UD-IQ1_S", 5, ssd(3)), v("m-Q8_0", 30, None)], "m-UD-IQ1_S");
        assert_eq!(picked(&[v("m-NVFP4", 10, None)]), None);
        assert_eq!(smallest(&[v("m-NVFP4", 10, None), v("m-UD-IQ1_S", 8, cards)]), Some(1));
    }
}

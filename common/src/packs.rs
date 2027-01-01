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

/// A named version may come from another Hugging Face repository.
pub fn source<'a>(model: &'a Value, file: &str, primary: &'a str) -> &'a str {
    local_name(file).and_then(|n| model["packSources"][n].as_str()).unwrap_or(primary)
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

/// The format tag in a pack's file name: from its first weight format on, with the "UD" before it (UD-IQ1_M, NVFP4-DQ8).
/// None when the name holds no format.
pub fn format_tag(file: &str) -> Option<&str> {
    let name = local_name(file).unwrap_or(file);
    let stem = name.strip_suffix(".basalt").unwrap_or(name);
    let (mut at, mut before) = (0, None);
    for part in stem.split('-') {
        if format_name(part).is_some() {
            return Some(&stem[before.unwrap_or(at)..]);
        }
        before = part.eq_ignore_ascii_case("UD").then_some(at);
        at += part.len() + 1;
    }
    None
}

/// The plain name of a weight format: its bits, and NVIDIA for the format that is NVIDIA's own.
fn format_name(part: &str) -> Option<String> {
    let part = part.to_ascii_uppercase();
    match part.as_str() {
        "NVFP4" => return Some("NVIDIA 4-bit".into()),
        "MXFP4" => return Some("4-bit".into()),
        "MXFP8" | "FP8" | "F8" => return Some("8-bit".into()),
        _ => {}
    }
    let rest = part.strip_prefix("IQ").or(part.strip_prefix('Q'))?;
    let bits = &rest[..rest.bytes().take_while(u8::is_ascii_digit).count()];
    // "Q8_0" and "Q4", not a word that starts with a Q and a digit
    let ends = rest[bits.len()..].is_empty() || rest[bits.len()..].starts_with('_');
    (!bits.is_empty() && ends).then(|| format!("{bits}-bit"))
}

/// A format tag's plain name, by its first weight format; a tag with none is its own name.
pub fn tag_name(tag: &str) -> String {
    tag.split('-').find_map(format_name).unwrap_or_else(|| tag.to_owned())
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

/// Where the engine's plan of a version puts it, best first: whole on one card, whole across several, the routed experts
/// they do not hold in RAM, or some of those read from the SSD.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    Card,
    Across,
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

/// Where a plan's routed experts are when no card holds them, in bytes. Only experts count: an n-gram table read from the
/// SSD as it is used (`ple_mode` "direct") is there by design, and one in RAM is part of `host.total`, not of these.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Placement {
    /// Held in RAM.
    pub held: u64,
    /// Held nowhere: read from the SSD.
    pub spill: u64,
}

pub fn placement(plan: &Value) -> Placement {
    let host = &plan["memory"]["host"];
    let off = off_cards(plan);
    let copy = host["expert_bytes"].as_u64().unwrap_or(off);
    let mut held = copy.min(off);
    if let (Some(total), Some(free)) = (host["total"].as_u64(), host["available"].as_u64()) {
        if copy > off && total > free {
            // the plan counts a copy of every expert, more than RAM has room for: the ones no card holds take what is
            // free beside the start's other buffers
            held = off.min(free.saturating_sub(total.saturating_sub(copy)));
        }
    }
    Placement { held, spill: off - held }
}

/// The RAM a plan takes: its total, or, where that counts a copy of the experts RAM has no room for, what it holds.
pub fn ram_need(plan: &Value) -> u64 {
    let host = &plan["memory"]["host"];
    let total = host["total"].as_u64().unwrap_or(0);
    let copy = host["expert_bytes"].as_u64().unwrap_or(0);
    let off = off_cards(plan);
    if off > 0 && copy > off && host["available"].as_u64().is_some_and(|free| total > free) {
        total.saturating_sub(copy) + placement(plan).held
    } else {
        total
    }
}

/// What other programs have to hold on a card before a plan is said to miss because of them: a desktop alone takes less.
const IN_USE: u64 = 2 << 30;
/// More experts than a token of any model reads: with room for these a card can start.
const SOME_EXPERTS: u64 = 1024;

/// The bytes other programs hold on the cards of a plan that has no room for the model, when the model would start on
/// those cards empty. None when it is too large for them anyway, or when RAM is what is missing.
pub fn in_use(plan: &Value) -> Option<u64> {
    let memory = &plan["memory"];
    let n = |v: &Value| v.as_u64().unwrap_or(0);
    let ram_missing = memory["host"]["available"].as_u64().is_some_and(|free| n(&memory["host"]["total"]) > free);
    if memory["verdict"] != "no" || ram_missing {
        return None;
    }
    // `used` leaves out the experts a token needs in VRAM when the card has no room for them
    let (count, bytes) = (n(&memory["experts"]["total"]), n(&memory["experts"]["bytes"]));
    let some = bytes.checked_div(count).unwrap_or(0) * SOME_EXPERTS;
    let mut held = 0;
    for card in memory["cards"].as_array()? {
        let bare = some > 0 && card["role"] != "peer" && n(&card["experts"]["count"]) == 0;
        let need = n(&card["used"]) + n(&card["reserve"]) + if bare { some } else { 0 };
        let (free, total) = (n(&card["free"]), n(&card["total"]));
        if need > total {
            return None;
        }
        if bare || need > free {
            held += total.saturating_sub(free);
        }
    }
    (held >= IN_USE).then_some(held)
}

/// A plan that fits needs more than one card: another card runs layers, or holds experts the main one does not. A peer
/// that only holds copies of what the main card has is not needed.
fn across(plan: &Value) -> bool {
    let memory = &plan["memory"];
    let cards = memory["cards"].as_array().map(Vec::as_slice).unwrap_or_default();
    let n = |v: &Value| v.as_u64().unwrap_or(0);
    let main = cards.iter().position(|c| c["role"] == "main").unwrap_or(0);
    let holds_all = cards.get(main).is_some_and(|c| {
        let kept = c["experts"]["full"].as_u64().unwrap_or(n(&c["experts"]["count"]));
        n(&memory["experts"]["total"]) > 0 && kept >= n(&memory["experts"]["total"])
    });
    cards.iter().enumerate().filter(|(i, _)| *i != main).any(|(_, c)| {
        if c["role"] == "peer" {
            !holds_all && n(&c["experts"]["count"]) > 0
        } else {
            n(&c["used"]) > 0
        }
    })
}

/// The fit a plan (`POST /m/v1/models/fit`, or the engine's `--gpu-plan` answer) gives; None when it does not start: the
/// engine's verdict is "no", it reports an error, or a plan that leaves no expert off the cards needs more RAM than is
/// free. A version reads from the SSD when more than 1% of its experts off the cards spill.
pub fn fit(plan: &Value) -> Option<Fit> {
    if !plan["error"].as_str().unwrap_or("").is_empty() {
        return None;
    }
    match plan["memory"]["verdict"].as_str()? {
        "fits" => Some(Fit { tier: if across(plan) { Tier::Across } else { Tier::Card }, off_cards: 0 }),
        "ram" => {
            let off_cards = off_cards(plan);
            let host = &plan["memory"]["host"];
            if off_cards == 0 && host["available"].as_u64().is_some_and(|free| ram_need(plan) > free) {
                return None;
            }
            let spills = placement(plan).spill as f64 > off_cards as f64 * 0.01;
            Some(Fit { tier: if spills { Tier::Ssd } else { Tier::Ram }, off_cards })
        }
        _ => None,
    }
}

/// Some of the plan's experts are read from the SSD.
pub fn reads_ssd(plan: &Value) -> bool {
    fit(plan).is_some_and(|f| f.tier == Tier::Ssd)
}

/// One version of a model as the pick sees it.
#[derive(Debug, Clone, Copy)]
pub struct Version<'a> {
    pub file: &'a str,
    pub size: u64,
    /// None when the version does not start here.
    pub fit: Option<Fit>,
}

/// The version to recommend. When a native format starts without reading experts from the SSD, only the native ones that
/// do are weighed, else every version that starts. The best placement among them comes first (`Tier`). Inside it: on the
/// cards the largest; in RAM the native one that keeps the least there, or with no native one the largest; from the SSD
/// the smallest. None when no version starts.
pub fn recommend(versions: &[Version]) -> Option<usize> {
    let starts = || versions.iter().enumerate().filter_map(|(i, v)| Some((i, v.fit?, v)));
    let good = |f: Fit, v: &Version| native(v.file) && f.tier < Tier::Ssd;
    let only_native = starts().any(|(_, f, v)| good(f, v));
    starts()
        .filter(|(_, f, v)| !only_native || good(*f, v))
        .min_by_key(|(_, f, v)| {
            let largest = u64::MAX - v.size;
            let inside = match f.tier {
                Tier::Ssd => (v.size, 0),
                Tier::Ram if only_native => (f.off_cards, largest),
                _ => (largest, 0),
            };
            (f.tier, inside)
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
    fn a_model_that_misses_because_of_other_programs_is_not_too_large() {
        const GIB: u64 = 1 << 30;
        let plan = |used: u64, free: u64| {
            json!({"memory":{"verdict":"no","host":{"total":0,"available":8 * GIB},
                "cards":[{"used":used * GIB,"reserve":GIB / 2,"free":free * GIB,"total":32 * GIB}]}})
        };
        assert_eq!(in_use(&plan(6, 4)), Some(28 * GIB));
        assert_eq!(in_use(&plan(40, 4)), None, "too large for the empty card");
        assert_eq!(in_use(&plan(31, 31)), None, "a desktop's own share is not a program to close");
        let mut ram = plan(6, 4);
        ram["memory"]["host"]["total"] = json!(9 * GIB);
        assert_eq!(in_use(&ram), None, "RAM is missing too");
        let mut fits = plan(6, 30);
        fits["memory"]["verdict"] = json!("fits");
        assert_eq!(in_use(&fits), None);
        // a mixture of experts: the engine counts no room for the experts it could not place
        let mut moe = plan(3, 4);
        moe["memory"]["experts"] = json!({"total":10240,"bytes":30 * GIB});
        assert_eq!(in_use(&moe), Some(28 * GIB));
        moe["memory"]["experts"]["bytes"] = json!(300 * GIB);
        assert_eq!(in_use(&moe), None, "the experts of one token are too large for the empty card");
        // the second card is the one in use
        let mut two = plan(6, 31);
        let busy = json!({"used":10 * GIB,"reserve":0,"free":2 * GIB,"total":16 * GIB});
        two["memory"]["cards"].as_array_mut().unwrap().push(busy);
        assert_eq!(in_use(&two), Some(14 * GIB));
    }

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
    fn a_pack_source_overrides_only_the_named_version() {
        let m = json!({"packs":["a.basalt","b.basalt"],"packSources":{"a.basalt":"owner/other"}});
        assert_eq!(source(&m, "folder/a.basalt", "owner/main"), "owner/other");
        assert_eq!(source(&m, "b.basalt", "owner/main"), "owner/main");
        assert_eq!(source(&json!({}), "a.basalt", "owner/main"), "owner/main");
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

    /// Every pack of the engine's docs/models/models.json (basalt 65d4735031), by model: its tag and its name.
    #[test]
    fn every_published_version_has_its_own_name_and_tag() {
        let models: [&[(&str, &str, &str)]; 13] = [
            &[
                ("Qwen3.8-FN-UD-IQ1_S", "UD-IQ1_S", "1-bit"),
                ("Qwen3.8-FN-UD-IQ1_M", "UD-IQ1_M", "1-bit"),
                ("Qwen3.8-FN-UD-IQ2_XS", "UD-IQ2_XS", "2-bit"),
                ("Qwen3.8-FN-UD-IQ3_XXS", "UD-IQ3_XXS", "3-bit"),
                ("Qwen3.8-FN-UD-IQ4_XS", "UD-IQ4_XS", "4-bit"),
                ("Qwen3.8-FN-UD-Q4_K_XL", "UD-Q4_K_XL", "4-bit"),
                ("Qwen3.8-FN-NVFP4-DQ6_K", "NVFP4-DQ6_K", "NVIDIA 4-bit"),
                ("Qwen3.8-FN-NVFP4-DQ8", "NVFP4-DQ8", "NVIDIA 4-bit"),
                ("Qwen3.8-FN-UD-Q5_K_XL", "UD-Q5_K_XL", "5-bit"),
                ("Qwen3.8-FN-UD-Q6_K_XL", "UD-Q6_K_XL", "6-bit"),
                ("Qwen3.8-FN-Q8_0", "Q8_0", "8-bit"),
            ],
            &[
                ("DeepSeek-V4.1-Flash-1017-UD-IQ1_M", "UD-IQ1_M", "1-bit"),
                ("DeepSeek-V4.1-Flash-1017-UD-IQ2_XXS", "UD-IQ2_XXS", "2-bit"),
                ("DeepSeek-V4.1-Flash-1017-NVFP4", "NVFP4", "NVIDIA 4-bit"),
            ],
            &[("Qwen3.8-27B-QUASAR-NVFP4", "NVFP4", "NVIDIA 4-bit")],
            &[("Qwen4-35B-A3B-NVFP4", "NVFP4", "NVIDIA 4-bit"), ("Qwen4-35B-A3B-MXFP8", "MXFP8", "8-bit")],
            &[("Qwen3.6-35B-A3B-NVFP4", "NVFP4", "NVIDIA 4-bit")],
            &[("Hy4-flash-NVFP4", "NVFP4", "NVIDIA 4-bit")],
            &[("Inkling-2-Mini-NVFP4-MX8", "NVFP4-MX8", "NVIDIA 4-bit")],
            &[("ERNIE-5.5-Flash-Preview-MXFP4", "MXFP4", "4-bit")],
            &[("Gemma-4-26B-A4B-it-NVFP4-F8", "NVFP4-F8", "NVIDIA 4-bit")],
            &[("Gemma-4-31B-it-NVFP4-F8", "NVFP4-F8", "NVIDIA 4-bit")],
            &[("Gemma-4-12B-it-F8", "F8", "8-bit")],
            &[("Mistral-5-Nano-Preview-MXFP4", "MXFP4", "4-bit")],
            &[("Muse-Glimmer-1.5-30B-NVFP4", "NVFP4", "NVIDIA 4-bit")],
        ];
        for versions in models {
            let mut seen = std::collections::HashSet::new();
            for (stem, tag, name) in versions {
                let file = format!("sub/{stem}.basalt");
                let got = format_tag(&file).expect(stem).to_owned();
                assert_eq!((got.as_str(), tag_name(&got).as_str()), (*tag, *name), "{stem}");
                assert!(seen.insert((tag_name(&got), got)), "{stem}: two versions look the same");
            }
        }
        assert_eq!(format_tag("Model-custom.basalt"), None);
        assert_eq!(tag_name("STQ-3.250bpw"), "STQ-3.250bpw", "a format the rule does not know is its own name");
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
        assert_eq!(fit(&plan("fits", 10, 5, 0, 0)), Some(Fit { tier: Tier::Card, off_cards: 0 }));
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
        assert_eq!(
            (fit(&copy(53)), placement(&copy(53)), ram_need(&copy(53))),
            (on(Tier::Ram), Placement { held: 20, spill: 0 }, 53)
        );
        assert_eq!(
            (fit(&copy(52)), placement(&copy(52)), ram_need(&copy(52))),
            (on(Tier::Ram), Placement { held: 20, spill: 0 }, 23)
        );
        assert_eq!((fit(&copy(22)), placement(&copy(22))), (on(Tier::Ssd), Placement { held: 19, spill: 1 }));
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

    const GB: u64 = 1_000_000_000;
    /// A plan of `bytes` of routed experts, `off` of them on no card, whose start counts `copy` bytes of them in RAM
    /// beside 2 GB of other buffers, with `free` RAM. `table` is an n-gram table: how it is read, and its bytes.
    fn start(bytes: u64, off: u64, copy: u64, free: u64, table: (&str, u64)) -> Value {
        // direct: the engine counts none of the table's bytes
        let ple = if table.0 == "ram" { table.1 } else { 0 };
        json!({"error": "", "memory": {"verdict": "ram", "experts": {"total": bytes / 1_000_000, "bytes": bytes},
            "host": {"experts": off / 1_000_000, "expert_bytes": copy, "ple_mode": table.0, "ple": ple,
                     "pinned": 2 * GB, "total": copy + ple + 2 * GB, "available": free}}})
    }

    /// DeepSeek V4.1 Flash on an RTX 5090, an RTX 5060 Ti and 128 GB of RAM: the experts are the packs' own (their
    /// section tables), about 28 GB of them on the cards, and RAM has room for 106 GB.
    #[test]
    fn only_experts_that_nothing_holds_are_read_from_the_ssd() {
        let engram = ("direct", 110 * GB);
        let small = start(132 * GB, 104 * GB, 104 * GB, 108 * GB, engram);
        assert_eq!((fit(&small).unwrap().tier, placement(&small)), (Tier::Ram, Placement { held: 104 * GB, spill: 0 }));
        // the engine says it starts and every expert is held: a total a little over what is free changes nothing
        let tight = start(132 * GB, 104 * GB, 104 * GB, 105 * GB, engram);
        assert_eq!((fit(&tight).unwrap().tier, placement(&tight).spill), (Tier::Ram, 0));
        let two_bit = start(157 * GB, 129 * GB, 106 * GB, 110 * GB, engram);
        assert_eq!((fit(&two_bit).unwrap().tier, placement(&two_bit).spill), (Tier::Ssd, 23 * GB));
        let large = start(306 * GB, 278 * GB, 106 * GB, 110 * GB, engram);
        assert_eq!(
            (fit(&large).unwrap().tier, placement(&large)),
            (Tier::Ssd, Placement { held: 106 * GB, spill: 172 * GB })
        );
        let list = [("D-UD-IQ1_M", 260, &small), ("D-UD-IQ2_XXS", 285, &two_bit), ("D-NVFP4", 428, &large)]
            .map(|(file, gb, p)| Version { file, size: gb * GB, fit: fit(p) });
        assert_eq!(recommend(&list), Some(0), "the one that stays in RAM");
        // under 1% is none
        let edge = |held: u64| fit(&start(200 * GB, 100 * GB, held, 110 * GB, engram)).unwrap().tier;
        assert_eq!((edge(99 * GB), edge(98 * GB)), (Tier::Ram, Tier::Ssd));
    }

    /// Jay's box runs the largest Flash-Next with no expert on the SSD: the engine counts a copy of all 128 GB of them,
    /// more than the RAM that is free, and only the 93 GB no card holds have to be there.
    #[test]
    fn flash_next_q8_stays_in_ram_on_two_cards_and_128_gb() {
        let q8 = start(128 * GB, 93 * GB, 128 * GB, 120 * GB, ("direct", 50 * GB));
        assert_eq!((fit(&q8).unwrap().tier, placement(&q8)), (Tier::Ram, Placement { held: 93 * GB, spill: 0 }));
        assert_eq!(ram_need(&q8), 95 * GB);
        // and so does every smaller one in the prototype's estimate
        let (machine, cards, ram) = MACHINES[2];
        for (quant, _, experts, base) in MODELS[0].2 {
            let tier = fit(&estimate(*experts, *base, MODELS[0].1, cards, ram)).unwrap().tier;
            assert!(tier <= Tier::Ram, "{quant} on {machine}: {tier:?}");
        }
    }

    /// Flash-Next's 11 versions on Jay's box: the engine counts a copy of every expert in RAM, 128 GB for the largest,
    /// and the cards hold `on_cards` GB of them. Its file, its experts in GB, and what it leaves off the cards.
    fn flash_next_on_two_cards(on_cards: f64) -> Vec<(&'static str, Value)> {
        let of = |(quant, experts, more): (&'static str, f64, f64)| {
            let (all, off) = ((experts * 1e9) as u64, ((experts - on_cards + more).max(0.) * 1e9) as u64);
            let plan = json!({"error": "", "memory": {"verdict": if off == 0 { "fits" } else { "ram" },
                "experts": {"total": all / 1_000_000, "bytes": all},
                "host": {"experts": off / 1_000_000, "expert_bytes": all, "ple_mode": "direct", "ple": 0,
                         "total": all + 2_000_000_000, "available": 120_000_000_000u64}}});
            (quant, plan)
        };
        // NVFP4-DQ8 has 0.68 GB more of dense weights on the card than DQ6_K, so as much less room for experts
        [
            ("UD-IQ1_S", 33.40, 0.),
            ("UD-IQ1_M", 34.81, 0.),
            ("UD-IQ2_XS", 42.28, 0.),
            ("UD-IQ3_XXS", 50.29, 0.),
            ("UD-IQ4_XS", 60.38, 0.),
            ("UD-Q4_K_XL", 77.02, 0.),
            ("NVFP4-DQ6_K", 67.95, 0.),
            ("NVFP4-DQ8", 67.95, 0.68),
            ("UD-Q5_K_XL", 98.37, 0.),
            ("UD-Q6_K_XL", 109.25, 0.),
            ("Q8_0", 128.35, 0.),
        ]
        .map(of)
        .into()
    }
    fn picked(plans: &[(&'static str, Value)]) -> &'static str {
        let list: Vec<Version> =
            plans.iter().zip(1..).map(|((q, p), size)| Version { file: q, size, fit: fit(p) }).collect();
        recommend(&list).map_or("", |i| plans[i].0)
    }

    #[test]
    fn a_ram_copy_of_every_expert_never_moves_flash_next_to_the_ssd() {
        let plans = flash_next_on_two_cards(32.);
        for (quant, plan) in &plans {
            assert_eq!(fit(plan).unwrap().tier, Tier::Ram, "{quant}");
        }
        assert_eq!(picked(&plans), "NVFP4-DQ6_K");
    }

    /// Jay's box: a 1-bit version whole on the two cards does not go before NVIDIA's in RAM.
    #[test]
    fn flash_next_is_an_nvidia_version_however_much_the_cards_hold() {
        for on_cards in [28., 33.5, 35., 45.] {
            assert_eq!(picked(&flash_next_on_two_cards(on_cards)), "NVFP4-DQ6_K", "{on_cards} GB on the cards");
        }
    }

    #[test]
    fn one_card_or_several_comes_from_the_plan() {
        let tier = |cards: Value| {
            let plan = json!({"error": "", "memory": {"verdict": "fits", "experts": {"total": 100}, "cards": cards}});
            fit(&plan).unwrap().tier
        };
        let card = |role: &str, experts: u64, used: u64| json!({"role": role, "used": used, "experts": {"count": experts, "full": experts}});
        assert_eq!(tier(json!([card("main", 100, 9)])), Tier::Card);
        assert_eq!(tier(json!([card("main", 60, 9), card("peer", 40, 9)])), Tier::Across);
        assert_eq!(tier(json!([card("main", 100, 9), card("peer", 30, 9)])), Tier::Card, "the peer holds copies only");
        assert_eq!(tier(json!([card("main", 50, 9), card("split", 50, 9)])), Tier::Across);
        assert_eq!(tier(json!([card("main", 100, 9), card("split", 0, 0)])), Tier::Card, "an unused card");
        // experts the context pushes off the main card once it is full are the peer's
        let grown = json!({"role": "main", "used": 9, "experts": {"count": 100, "full": 80}});
        assert_eq!(tier(json!([grown, card("peer", 30, 9)])), Tier::Across);
    }

    /// The two ways the engine counts experts in RAM: a copy of all of them (qwen4exp), or only the ones RAM holds
    /// (deepseek41, hy4flash). Each has an n-gram table, read from the drive or held in RAM.
    #[test]
    fn an_n_gram_table_is_never_spill_and_never_counted_with_the_experts() {
        // (experts, off the cards, counted in RAM, free RAM, table), in GB
        let starts = [
            ("Flash-Next NVFP4, 5090 and 64 GB", 68, 48, 68, 56, 50),
            ("Qwen4 NVFP4, 5060 Ti and 32 GB", 18, 10, 18, 24, 11),
            ("DeepSeek UD-IQ1_M, two cards and 128 GB", 132, 104, 104, 110, 110),
            ("Hy4 NVFP4, two cards and 128 GB", 84, 47, 47, 110, 63),
        ];
        for (name, experts, off, copy, free, table) in starts {
            let of = |mode, free: u64| start(experts * GB, off * GB, copy * GB, free * GB, (mode, table * GB));
            let all = Placement { held: off * GB, spill: 0 };
            let direct = of("direct", free);
            assert_eq!((fit(&direct).unwrap().tier, placement(&direct)), (Tier::Ram, all), "{name}");
            // in RAM, with room for it: the start needs more, the experts are the same
            let ram = of("ram", free + table);
            assert_eq!((fit(&ram).unwrap().tier, placement(&ram)), (Tier::Ram, all), "{name}");
            assert_eq!(ram_need(&ram), ram_need(&direct) + table * GB, "{name}");
        }
        // a copy of every expert beside a table in RAM: the table takes the room, and the experts it displaces spill
        let squeezed = start(68 * GB, 48 * GB, 68 * GB, 80 * GB, ("ram", 50 * GB));
        assert_eq!(placement(&squeezed), Placement { held: 28 * GB, spill: 20 * GB });
        assert_eq!(fit(&squeezed).unwrap().tier, Tier::Ssd);
    }

    /// The prototype's machines (~/agent/brand/prototypes/proto-quantpicker): the cards' GB and the RAM's GB.
    const MACHINES: [(&str, &[f64], f64); 4] = [
        ("RTX 5090 · 64 GB RAM", &[32.], 64.),
        ("RTX 5060 Ti · 32 GB RAM", &[16.], 32.),
        ("RTX 5090 + RTX 5060 Ti · 128 GB RAM", &[32., 16.], 128.),
        ("2x RTX PRO 6000 · 384 GB RAM", &[96., 96.], 384.),
    ];
    /// A pack's quant, its file and its routed experts in GB (the Hugging Face listing, its section table), and the card
    /// memory it needs before any expert.
    type Packs = &'static [(&'static str, f64, f64, f64)];
    /// The prototype's models with several versions, and the cards each takes.
    const MODELS: [(&str, usize, Packs); 3] = [
        (
            "Qwen3.8-FN-",
            8,
            &[
                ("UD-IQ1_S", 70.41, 33.40, 10.),
                ("UD-IQ1_M", 72.03, 34.81, 10.),
                ("UD-IQ2_XS", 79.86, 42.28, 10.),
                ("UD-IQ3_XXS", 87.60, 50.29, 10.),
                ("UD-IQ4_XS", 97.65, 60.38, 10.),
                ("UD-Q4_K_XL", 115.31, 77.02, 10.),
                ("NVFP4-DQ6_K", 131.68, 67.95, 10.),
                ("NVFP4-DQ8", 132.37, 67.95, 10.68),
                ("UD-Q5_K_XL", 162.26, 98.37, 10.),
                ("UD-Q6_K_XL", 173.14, 109.25, 10.),
                ("Q8_0", 192.20, 128.35, 10.),
            ],
        ),
        ("Qwen4-35B-A3B-", 8, &[("NVFP4", 34.38, 18.12, 6.), ("MXFP8", 61.87, 33.22, 6.)]),
        (
            "DeepSeek-V4.1-Flash-1017-",
            5,
            &[("UD-IQ1_M", 259.97, 132.21, 20.), ("UD-IQ2_XXS", 285.47, 156.88, 20.), ("NVFP4", 428.42, 305.77, 20.)],
        ),
    ];

    /// The prototype's stand-in for the engine's plan (its `fitOf`): 1.5 GB a card for the engine and KV, 8 GB of RAM
    /// for the system, the experts that do not fit on the cards in RAM and then on the SSD; in 0.01 GB experts.
    fn estimate(experts: f64, base: f64, gpus: usize, cards: &[f64], ram: f64) -> Value {
        let used: Vec<f64> = cards.iter().take(gpus.max(1)).map(|c| c - 1.5).collect();
        let unit = |x: f64| (x * 100.).round() as u64;
        let all = unit(experts);
        let off = all.saturating_sub(unit(used.iter().sum::<f64>() - base));
        let verdict = if base > used[0] {
            "no"
        } else if off == 0 {
            "fits"
        } else {
            "ram"
        };
        let mut plan = plan(verdict, all, 1, off, off.min(unit(ram - 8.)));
        let main = all.min(unit((used[0] - base).max(0.)));
        let card = |role: &str, n: u64| json!({"role": role, "used": 1, "experts": {"count": n, "full": n}});
        plan["memory"]["cards"] = json!([card("main", main), card("peer", all - off - main)]);
        plan
    }

    #[test]
    fn the_pick_on_the_prototypes_machines() {
        // Jay's rule, 2026-12-21
        let expected = [
            ["NVFP4-DQ6_K", "UD-IQ1_S", "NVFP4-DQ6_K", "NVFP4-DQ8"],
            ["NVFP4", "NVFP4", "NVFP4", "MXFP8"],
            ["UD-IQ1_M", "", "UD-IQ1_M", "NVFP4"],
        ];
        for ((prefix, gpus, packs), want) in MODELS.iter().zip(expected) {
            for ((machine, cards, ram), want) in MACHINES.iter().zip(want) {
                let files: Vec<String> = packs.iter().map(|(q, ..)| format!("{prefix}{q}.basalt")).collect();
                let list: Vec<Version> = files
                    .iter()
                    .zip(packs.iter())
                    .map(|(file, (_, gb, experts, base))| Version {
                        file,
                        size: (gb * 1e9) as u64,
                        fit: fit(&estimate(*experts, *base, *gpus, cards, *ram)),
                    })
                    .collect();
                let got = recommend(&list).map_or("", |i| packs[i].0);
                assert_eq!(got, want, "{prefix} on {machine}");
            }
        }
    }

    #[test]
    fn the_rule_inside_each_placement() {
        let at = |tier, off_cards| Some(Fit { tier, off_cards });
        let v = |file, size, fit| Version { file, size, fit };
        let picked = |list: &[Version]| recommend(list).map(|i| list[i].file.to_owned());
        let (card, across) = (at(Tier::Card, 0), at(Tier::Across, 0));
        let (ram, ssd) = (|n| at(Tier::Ram, n), |n| at(Tier::Ssd, n));
        let is = |list: &[Version], file: &str| assert_eq!(picked(list).as_deref(), Some(file));
        // on one card: the largest native one, before a larger other one
        is(&[v("m-Q8_0", 30, card), v("m-NVFP4", 10, card), v("m-MXFP8", 20, card)], "m-MXFP8");
        // one card before several, and several before RAM
        is(&[v("m-NVFP4", 10, card), v("m-MXFP8", 20, across)], "m-NVFP4");
        is(&[v("m-NVFP4", 10, ram(2)), v("m-MXFP8", 20, across)], "m-MXFP8");
        // in RAM: the native one that keeps the least there
        is(&[v("m-MXFP8", 20, ram(9)), v("m-UD-IQ1_S", 5, ram(1)), v("m-NVFP4", 10, ram(5))], "m-NVFP4");
        // a native one that reads nothing from the SSD goes before any other, wherever that one is
        is(&[v("m-NVFP4", 10, ram(5)), v("m-UD-IQ1_S", 5, card)], "m-NVFP4");
        // with none, every version is weighed: the largest on the cards or in RAM
        is(&[v("m-UD-IQ1_S", 5, card), v("m-Q8_0", 30, card), v("m-NVFP4", 10, ssd(5))], "m-Q8_0");
        is(&[v("m-UD-IQ1_S", 5, ram(1)), v("m-UD-IQ2_XS", 8, ram(4)), v("m-Q8_0", 30, ssd(20))], "m-UD-IQ2_XS");
        // from the SSD: the smallest, native or not
        is(&[v("m-NVFP4", 10, ssd(5)), v("m-UD-IQ1_S", 5, ssd(3)), v("m-Q8_0", 30, None)], "m-UD-IQ1_S");
        assert_eq!(picked(&[v("m-NVFP4", 10, None)]), None);
        assert_eq!(smallest(&[v("m-NVFP4", 10, None), v("m-UD-IQ1_S", 8, card)]), Some(1));
    }
}

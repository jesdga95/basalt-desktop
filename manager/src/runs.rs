//! How fast each model runs on each card, from Basalt's community runs: `docs/community/runs/<model>/*.json`, one file
//! per run, shipped in every engine release's docs. The installed engine's docs are read when there is an engine;
//! before one is installed the newest release's run files are fetched as plain data (only the runs of the models the
//! onboarding offers, at one pinned commit, within size caps) and kept under the data folder. This is the only place
//! a speed comes from: the recommendation, the welcome and Other models all read it through `/m/v1/speeds`.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use futures_util::{stream, StreamExt};
use serde::Serialize;
use serde_json::Value;

use crate::api::App;

pub const GITHUB_API: &str = "https://api.github.com";
pub const GITHUB_RAW: &str = "https://raw.githubusercontent.com";
const MAX_RUN_FILE: u64 = 64 << 10;
const MAX_FILES: usize = 800;
/// Fewer runs than this are not a speed. One run is: a measured number, even from one machine, says more about a card
/// than an estimate does.
const MIN_RUNS: usize = 1;

/// One community run, reduced to what a speed needs.
#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    pub model: String,
    pub quant: String,
    pub card: String,
    pub date: String,
    /// Decode tokens a second on prose, the lowest of the three decode measures: the conservative speed.
    pub prose_tps: f64,
}

/// The speed of one model and quant on one card, with how many runs it stands on.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Speed {
    pub model: String,
    pub quant: String,
    pub card: String,
    pub tps: u32,
    pub runs: usize,
}

/// A card name as runs and `nvidia-smi` write it, compared the same way: "NVIDIA GeForce RTX 5060 Ti" is "rtx 5060 ti".
/// Lower case, runs of spaces collapsed, and the vendor words (NVIDIA, GeForce, AMD Radeon) dropped from the front.
pub fn card_key(name: &str) -> String {
    let mut n = name.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    for v in ["nvidia ", "geforce ", "amd ", "radeon "] {
        n = n.strip_prefix(v).map(str::to_string).unwrap_or(n);
    }
    n
}

/// A run file as a `Run`, under its main card (the first of `gpus`, also on a multi-card run); None unless it measured a
/// prose decode speed.
pub fn parse(text: &str) -> Option<Run> {
    let v: Value = serde_json::from_str(text).ok()?;
    let gpus = v["gpus"].as_array()?;
    let conv = v["decode_prose_tps"].as_f64().filter(|t| *t > 0.0 && t.is_finite())?;
    Some(Run {
        model: v["model"].as_str()?.to_string(),
        quant: v["quant"].as_str()?.to_string(),
        card: card_key(gpus[0]["name"].as_str()?),
        date: v["date"].as_str().unwrap_or("").to_string(),
        prose_tps: conv,
    })
}

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let n = v.len();
    if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2.0
    }
}

/// One speed per (model, quant, main card): the median prose decode speed of its runs, rounded down. A group with fewer
/// than `MIN_RUNS` runs has no speed.
pub fn aggregate(runs: &[Run]) -> Vec<Speed> {
    let mut groups: BTreeMap<(String, &str, &str), Vec<f64>> = BTreeMap::new();
    for r in runs {
        groups.entry((r.model.to_lowercase(), &r.quant, &r.card)).or_default().push(r.prose_tps);
    }
    let mut out = Vec::new();
    for ((model, quant, card), mut tps) in groups {
        if tps.len() < MIN_RUNS {
            continue;
        }
        let runs = tps.len();
        out.push(Speed { model, quant: quant.into(), card: card.into(), tps: median(&mut tps).floor() as u32, runs });
    }
    out
}

/// Every run file under `dir/<model>/*.json`.
pub fn read_dir(dir: &Path) -> Vec<Run> {
    let mut out = Vec::new();
    for m in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        for f in std::fs::read_dir(m.path()).into_iter().flatten().flatten() {
            let p = f.path();
            if p.extension().is_some_and(|e| e == "json") && f.metadata().is_ok_and(|m| m.len() <= MAX_RUN_FILE) {
                if let Some(r) = std::fs::read_to_string(&p).ok().as_deref().and_then(parse) {
                    out.push(r);
                }
            }
        }
    }
    out
}

/// The run files of `slugs` (lower-case model ids) from release `tag`, kept under `root/<sha>/<slug>/`; the tag is
/// resolved to its commit once and every file is read at that commit. Returns that folder.
pub async fn fetch(
    http: &reqwest::Client,
    api: &str,
    raw: &str,
    repo: &str,
    tag: &str,
    root: &Path,
    slugs: &[String],
) -> Result<PathBuf, String> {
    if tag.is_empty() || !tag.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)) {
        return Err(format!("not a release tag: {tag}"));
    }
    let pin = root.join(format!("{tag}.sha"));
    if let Ok(sha) = std::fs::read_to_string(&pin) {
        let dir = root.join(sha.trim());
        if dir.join(".done").is_file() {
            return Ok(dir);
        }
    }
    let get = |url: String, cap: u64| async move {
        let r = http.get(&url).timeout(std::time::Duration::from_secs(60)).send().await.map_err(|e| e.to_string())?;
        if !r.status().is_success() {
            return Err(format!("{url}: HTTP {}", r.status()));
        }
        let b = r.bytes().await.map_err(|e| e.to_string())?;
        if b.len() as u64 > cap {
            return Err(format!("{url} is larger than {cap} bytes"));
        }
        Ok::<_, String>(b)
    };
    let commit: Value = serde_json::from_slice(&get(format!("{api}/repos/{repo}/commits/{tag}"), 4 << 20).await?)
        .map_err(|e| e.to_string())?;
    let sha = commit["sha"]
        .as_str()
        .filter(|s| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or("the release has no commit")?
        .to_string();
    let tree: Value =
        serde_json::from_slice(&get(format!("{api}/repos/{repo}/git/trees/{sha}?recursive=1"), 64 << 20).await?)
            .map_err(|e| e.to_string())?;
    if tree["truncated"].as_bool() == Some(true) {
        return Err("the release's file list was cut short".into());
    }
    let files = run_files(&tree, slugs);
    if files.len() > MAX_FILES {
        return Err(format!("the release has more than {MAX_FILES} run files"));
    }
    let dir = root.join(&sha);
    let results: Vec<Result<(), String>> = stream::iter(files)
        .map(|(slug, name)| {
            let (dir, get) = (dir.clone(), &get);
            let url = format!("{raw}/{repo}/{sha}/docs/community/runs/{slug}/{name}");
            async move {
                let dest = dir.join(&slug).join(&name);
                if dest.is_file() {
                    return Ok(());
                }
                let body = get(url, MAX_RUN_FILE).await?;
                std::fs::create_dir_all(dest.parent().unwrap()).map_err(|e| e.to_string())?;
                std::fs::write(&dest, &body).map_err(|e| e.to_string())
            }
        })
        .buffer_unordered(8)
        .collect()
        .await;
    if let Some(e) = results.into_iter().find_map(Result::err) {
        return Err(e);
    }
    std::fs::write(dir.join(".done"), "").map_err(|e| e.to_string())?;
    std::fs::write(&pin, &sha).map_err(|e| e.to_string())?;
    Ok(dir)
}

/// `fetch` from the engine's repository into this Manager's data folder, given up when Basalt is removed.
pub async fn fetch_kept(app: &App, api: &str, raw: &str, tag: &str, slugs: &[String]) -> Result<PathBuf, String> {
    let repo = app.settings.read().unwrap().engine_repo.clone();
    let root = app.paths.root.join("community-runs");
    app.removal.unless_removing(fetch(&app.http, api, raw, &repo, tag, &root, slugs)).await
}

/// (slug, file name) of every run file of the wanted models in a git tree listing, plain names only.
pub fn run_files(tree: &Value, slugs: &[String]) -> Vec<(String, String)> {
    let plain = |s: &str| {
        !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)) && !s.starts_with('.')
    };
    tree["tree"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|e| e["type"] == "blob" && e["size"].as_u64().unwrap_or(0) <= MAX_RUN_FILE)
        .filter_map(|e| {
            let rest = e["path"].as_str()?.strip_prefix("docs/community/runs/")?;
            let (slug, name) = rest.split_once('/')?;
            (slugs.iter().any(|s| s == slug) && plain(slug) && plain(name) && name.ends_with(".json"))
                .then(|| (slug.to_string(), name.to_string()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::Path as P;
    use axum::routing::get as route;
    use serde_json::json;

    fn run(model: &str, quant: &str, card: &str, date: &str, tps: f64) -> Run {
        Run { model: model.into(), quant: quant.into(), card: card_key(card), date: date.into(), prose_tps: tps }
    }

    fn file(card: &str, date: &str, conv: Value) -> String {
        json!({"model": "Qwen4-35B-A3B", "quant": "NVFP4", "date": date, "gpus": [{"name": card, "vram_gib": 16}],
               "decode_prose_tps": conv})
        .to_string()
    }

    #[test]
    fn a_run_file_is_one_card_with_a_chat_speed() {
        let r = parse(&file("RTX 5060 Ti", "2026-11-29", json!(158.5))).unwrap();
        assert_eq!((r.card.as_str(), r.prose_tps, r.quant.as_str()), ("rtx 5060 ti", 158.5, "NVFP4"));
        assert!(parse(&file("RTX 5060 Ti", "2026-11-29", json!(null))).is_none());
        assert!(parse(&file("RTX 5060 Ti", "2026-11-29", json!(0))).is_none());
        let two = json!({"model": "m", "quant": "q", "gpus": [{"name": "RTX 5090"}, {"name": "RTX 5060 Ti"}], "decode_prose_tps": 9});
        assert_eq!(parse(&two.to_string()).unwrap().card, "rtx 5090", "a two-card run counts for its main card");
        let conv_only = json!({"model": "m", "quant": "q", "gpus": [{"name": "a"}], "decode_conv_tps": 150});
        assert!(parse(&conv_only.to_string()).is_none(), "the speed is the prose decode, not the chat one");
        assert!(parse("not json").is_none());
        assert_eq!(card_key("NVIDIA GeForce RTX 5060 Ti"), card_key("RTX 5060 Ti"));
        assert_eq!(card_key("NVIDIA GeForce RTX 5090"), "rtx 5090");
        assert_eq!(card_key("  nvidia  geforce   RTX  5090 "), card_key("RTX 5090"));
        assert_eq!(card_key("AMD Radeon RX 9070 XT"), "rx 9070 xt");
        assert_ne!(card_key("RTX 5090"), card_key("RTX 5090 Laptop GPU"));
    }

    #[test]
    fn the_median_of_whatever_runs_exist_rounded_down() {
        let q = "Qwen4-35B-A3B";
        let mut runs = vec![
            run(q, "NVFP4", "RTX 5060 Ti", "2026-11-20", 150.0),
            run(q, "NVFP4", "RTX 5060 Ti", "2026-11-25", 160.9),
            run(q, "NVFP4", "RTX 5060 Ti", "2026-11-28", 170.0),
            run(q, "NVFP4", "RTX 5090", "2026-11-29", 450.0),
            run(q, "NVFP4", "RTX 5090", "2026-11-29", 460.0),
            run(q, "MXFP8", "RTX 5060 Ti", "2026-11-29", 80.0),
        ];
        let s = aggregate(&runs);
        let one = |model: &str, quant: &str, card: &str| {
            s.iter().find(|x| x.model == model.to_lowercase() && x.quant == quant && x.card == card_key(card))
        };
        let ti = one(q, "NVFP4", "RTX 5060 Ti").unwrap();
        assert_eq!((ti.tps, ti.runs), (160, 3));
        let two = one(q, "NVFP4", "RTX 5090").unwrap();
        assert_eq!((two.tps, two.runs), (455, 2), "two runs are a speed");
        let other = one(q, "MXFP8", "RTX 5060 Ti").unwrap();
        assert_eq!((other.tps, other.runs), (80, 1), "a quant is its own group, and one run is a speed");
        assert!(one(q, "NVFP4", "RTX 5080").is_none(), "no runs for a card: no number");
        runs.clear();
        assert!(aggregate(&runs).is_empty());
    }

    /// The community's own run files for a box whose main card is an RTX 5090.
    #[test]
    fn real_runs_on_a_5090_box() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/testdata/runs");
        let s = aggregate(&read_dir(&dir));
        let on = |m: &str| {
            s.iter().find(|x| x.model == m && x.quant == "NVFP4" && x.card == card_key("NVIDIA GeForce RTX 5090"))
        };
        let flash = on("qwen3.8-flash-next").expect("Qwen3.8-Flash-Next has runs on an RTX 5090");
        assert!(flash.runs >= 10, "multi-card runs count for their main card: {}", flash.runs);
        for m in ["qwen3.8-27b", "inkling-2-mini", "hy4-flash"] {
            assert!(on(m).is_some_and(|x| x.runs >= 1 && x.tps > 0), "{m} on an RTX 5090: {:?}", on(m));
        }
        assert!(on("gemma-4-12b").is_none() || on("gemma-4-12b").unwrap().runs >= 1);
    }

    #[test]
    fn reads_the_runs_of_an_installed_engine() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("qwen4-35b-a3b")).unwrap();
        std::fs::write(d.path().join("qwen4-35b-a3b/a.json"), file("RTX 5070 Ti", "2026-11-01", json!(120))).unwrap();
        std::fs::write(d.path().join("qwen4-35b-a3b/b.json"), "{").unwrap();
        std::fs::write(d.path().join("qwen4-35b-a3b/c.txt"), "x").unwrap();
        assert_eq!(read_dir(d.path()).len(), 1);
        assert!(read_dir(&d.path().join("missing")).is_empty());
    }

    const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

    #[test]
    fn only_wanted_models_and_plain_names_are_fetched() {
        let tree = json!({"tree": [
            {"path": "docs/community/runs/qwen4-35b-a3b/a.json", "type": "blob", "size": 900},
            {"path": "docs/community/runs/qwen4-35b-a3b/big.json", "type": "blob", "size": MAX_RUN_FILE + 1},
            {"path": "docs/community/runs/hy4-flash/a.json", "type": "blob", "size": 900},
            {"path": "docs/community/runs/qwen4-35b-a3b/../x.json", "type": "blob", "size": 9},
            {"path": "docs/community/runs/qwen4-35b-a3b/a.md", "type": "blob", "size": 9},
            {"path": "docs/models/models.json", "type": "blob", "size": 9},
        ]});
        assert_eq!(
            run_files(&tree, &["qwen4-35b-a3b".to_string()]),
            [("qwen4-35b-a3b".to_string(), "a.json".to_string())]
        );
    }

    #[tokio::test]
    async fn fetches_the_runs_once_at_a_pinned_commit() {
        let app = axum::Router::new()
            .route("/repos/o/r/commits/{tag}", route(|| async { axum::Json(json!({"sha": SHA})) }))
            .route(
                "/repos/o/r/git/trees/{sha}",
                route(|| async {
                    axum::Json(json!({"tree": [
                        {"path": "docs/community/runs/qwen4-35b-a3b/a.json", "type": "blob", "size": 300},
                        {"path": "docs/community/runs/qwen4-35b-a3b/b.json", "type": "blob", "size": 300},
                        {"path": "docs/community/runs/hy4-flash/a.json", "type": "blob", "size": 300},
                    ]}))
                }),
            )
            .route(
                "/o/r/{sha}/{*rest}",
                route(|P((sha, rest)): P<(String, String)>| async move {
                    assert_eq!(sha, SHA);
                    assert!(rest.starts_with("docs/community/runs/qwen4-35b-a3b/"), "only the wanted model: {rest}");
                    file("RTX 5060 Ti", "2026-11-29", json!(150))
                }),
            );
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        let root = tempfile::tempdir().unwrap();
        let http = basalt_common::fetch::client();
        let slugs = vec!["qwen4-35b-a3b".to_string()];
        let dir = fetch(&http, &url, &url, "o/r", "v1.0.0", root.path(), &slugs).await.unwrap();
        assert_eq!(dir, root.path().join(SHA));
        assert_eq!(read_dir(&dir).len(), 2);
        // the second time nothing is asked of the network
        let again = fetch(&http, "http://127.0.0.1:9", "", "o/r", "v1.0.0", root.path(), &slugs).await.unwrap();
        assert_eq!(again, dir);
        assert!(fetch(&http, &url, &url, "o/r", "../x", root.path(), &slugs).await.is_err());
    }
}

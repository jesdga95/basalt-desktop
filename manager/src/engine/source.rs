//! The one place the Manager reads what the Basalt engine publishes about itself: its releases, its doctor, its model
//! list and its config schema. Today these are the GitHub releases API (with GitHub's sha256 digest per asset),
//! `bin/basalt doctor` text, docs/models/models.json and docs/configuration/basalt_config.schema.json. When Basalt ships
//! a signed release.json, `doctor --json` and a config check, the bodies here change and nothing else does.
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::Value;

use crate::hw::Machine;

#[derive(Debug, Serialize, Clone, PartialEq)]
pub struct Asset {
    pub name: String,
    pub os: String,
    pub arch: String,
    pub size: u64,
    pub sha256: String,
    pub url: String,
}

#[derive(Debug, Serialize, Clone)]
pub struct Release {
    pub tag: String,
    pub date: String,
    pub assets: Vec<Asset>,
    /// The asset for this machine, if one fits.
    pub pick: Option<Asset>,
    /// Why this machine cannot run this release, each with its fix.
    pub problems: Vec<String>,
    /// What the release is about, in one line from its notes.
    pub notes: String,
}

/// One line from release notes: the first sentence of the opening paragraph that is not the date or build boilerplate,
/// with Markdown links reduced to their text.
pub fn note_line(body: &str) -> String {
    let para = body.split("\n\n").map(str::trim).find(|p| !p.is_empty() && !p.starts_with('#')).unwrap_or("");
    let mut text = String::new();
    let mut rest = para;
    while let Some(i) = rest.find('[') {
        text.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match (after.find("]("), after.find(')')) {
            (Some(j), Some(k)) if j < k => {
                text.push_str(&after[..j]);
                rest = &after[k + 1..];
            }
            _ => {
                text.push('[');
                rest = after;
            }
        }
    }
    text.push_str(rest);
    let boiler = |s: &str| {
        s.is_empty()
            || s.chars().next().is_some_and(|c| c.is_ascii_digit())
            || s.starts_with("Taken from")
            || s.starts_with("Build from source")
    };
    let line = text.split(". ").map(str::trim).find(|s| !boiler(s)).unwrap_or("").replace('`', "");
    let line = line.trim_end_matches('.');
    if line.chars().count() > 180 {
        format!("{}...", line.chars().take(177).collect::<String>().trim_end())
    } else if line.is_empty() {
        String::new()
    } else {
        format!("{line}.")
    }
}

/// An engine archive name, `basalt-v0.7.3-linux-x64.tar.gz`, as (os, arch).
pub fn archive_platform(name: &str) -> Option<(String, String)> {
    let stem = name.strip_suffix(".tar.gz").or_else(|| name.strip_suffix(".zip"))?;
    let mut parts = stem.rsplitn(3, '-');
    let arch = parts.next()?;
    let os = parts.next()?;
    let rest = parts.next()?;
    (rest.starts_with("basalt-v") && matches!(os, "linux" | "windows") && matches!(arch, "x64" | "arm64"))
        .then(|| (os.to_string(), arch.to_string()))
}

/// The releases from the GitHub API answer. Assets without a sha256 digest are left out: they cannot be verified.
pub fn parse_releases(api: &Value) -> Vec<(String, String, Vec<Asset>)> {
    api.as_array()
        .into_iter()
        .flatten()
        .filter(|r| !r["draft"].as_bool().unwrap_or(false) && !r["prerelease"].as_bool().unwrap_or(false))
        .map(|r| {
            let assets = r["assets"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|a| {
                    let name = a["name"].as_str()?.to_string();
                    let (os, arch) = archive_platform(&name)?;
                    let sha256 = a["digest"].as_str()?.strip_prefix("sha256:")?.to_string();
                    Some(Asset {
                        os,
                        arch,
                        size: a["size"].as_u64().unwrap_or(0),
                        sha256,
                        url: a["browser_download_url"].as_str()?.to_string(),
                        name,
                    })
                })
                .collect();
            (
                r["tag_name"].as_str().unwrap_or("").to_string(),
                r["published_at"].as_str().unwrap_or("").to_string(),
                assets,
            )
        })
        .collect()
}

fn version_tuple(v: &str) -> Vec<u64> {
    v.split(['.', '-']).map(|p| p.parse().unwrap_or(0)).collect()
}

/// The platform rules of docs/platforms.md, as problems with their fixes. Empty when the machine fits.
pub fn platform_problems(m: &Machine) -> Vec<String> {
    let mut p = Vec::new();
    let want_sm = if m.arch == "arm64" { "12.1" } else { "12.0" };
    if m.os == "macos" {
        p.push("The engine does not run on macOS: pair a Linux or Windows GPU machine instead".to_string());
        return p;
    }
    match m.gpus.first() {
        None => p.push("No NVIDIA GPU found: Basalt needs a Blackwell card (compute capability 12.0)".into()),
        Some(g) if g.sm != want_sm => p.push(format!(
            "GPU 0 is {} (compute capability {}): the main card must be Blackwell, compute capability {want_sm}",
            g.name, g.sm
        )),
        _ => {}
    }
    if let Some(d) = &m.driver {
        let v = version_tuple(d);
        let (min, branch) = match (m.os.as_str(), m.arch.as_str()) {
            ("linux", _) => (vec![580, 95, 5], "R580"),
            ("windows", "arm64") => (vec![616], "R616"),
            _ => (vec![580], "R580"),
        };
        if v < min {
            p.push(format!(
                "Driver {d} is too old: install the {branch} branch or newer from NVIDIA or your distribution"
            ));
        }
        if m.os == "linux" && v.first() == Some(&615) && v < vec![615, 71, 9] {
            p.push(format!("Driver {d} loops on every reply: install 615.71.09 or newer"));
        }
    }
    if let Some(g) = &m.glibc {
        if version_tuple(g) < vec![2, 38] {
            p.push(format!("glibc {g} is older than 2.38: the prebuilt archives need Ubuntu 24.04 or newer, or the container image"));
        }
    }
    p
}

pub fn choose(m: &Machine, tag: String, date: String, assets: Vec<Asset>) -> Release {
    let mut problems = platform_problems(m);
    let pick = assets.iter().find(|a| a.os == m.os && a.arch == m.arch).cloned();
    if pick.is_none() && m.os != "macos" {
        problems.push(format!("{tag} has no archive for {}-{}", m.os, m.arch));
    }
    Release { tag, date, assets, pick: if problems.is_empty() { pick } else { None }, problems, notes: String::new() }
}

pub async fn releases(http: &reqwest::Client, repo: &str, m: &Machine) -> Result<Vec<Release>, String> {
    // every published release, newest first: GitHub pages them a hundred at a time
    let mut out = Vec::new();
    for page in 1..=5 {
        let url = format!("https://api.github.com/repos/{repo}/releases?per_page=100&page={page}");
        let resp = http
            .get(&url)
            .header("Accept", "application/vnd.github+json")
            .send()
            .await
            .map_err(|e| format!("{url}: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("{url}: HTTP {}", resp.status()));
        }
        let api: Value = resp.json().await.map_err(|e| format!("{url}: {e}"))?;
        let n = api.as_array().map_or(0, Vec::len);
        let notes: std::collections::HashMap<&str, String> = api
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| Some((r["tag_name"].as_str()?, note_line(r["body"].as_str().unwrap_or("")))))
            .collect();
        out.extend(parse_releases(&api).into_iter().map(|(t, d, a)| {
            let note = notes.get(t.as_str()).cloned().unwrap_or_default();
            Release { notes: note, ..choose(m, t, d, a) }
        }));
        if n < 100 {
            break;
        }
    }
    out.sort_by(|a, b| b.date.cmp(&a.date));
    Ok(out)
}

#[derive(Debug, Serialize, Clone, PartialEq)]
pub struct DoctorLine {
    /// "ok" or "error".
    pub level: String,
    pub what: String,
    pub fix: String,
    pub text: String,
    /// The row as the app lays it out: a sentence-case label, its value, and a detail line (a path) under the label.
    pub label: String,
    pub value: String,
    pub detail: String,
}

/// The first letter in upper case.
pub fn sentence(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// A check's words as a row: "GPU 0: RTX 5090" is the label GPU 0 and the value RTX 5090; anything else is the label.
fn row(what: &str) -> (String, String) {
    match what.split_once(": ") {
        Some((l, v)) if l.len() <= 40 => (sentence(l), v.to_string()),
        _ => (sentence(what), String::new()),
    }
}

/// `basalt doctor` prints `TAG: error: <what>: <fix>` for a problem and `TAG: <what>` for a passed check.
pub fn parse_doctor(text: &str) -> Vec<DoctorLine> {
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let body = l.split_once(": ").map(|(_, b)| b).unwrap_or(l);
            match body.strip_prefix("error: ") {
                Some(rest) => {
                    let (what, fix) = rest.split_once(": ").unwrap_or((rest, ""));
                    let (label, value) = row(what);
                    DoctorLine {
                        level: "error".into(),
                        what: what.into(),
                        fix: sentence(fix),
                        text: l.into(),
                        label,
                        value,
                        detail: String::new(),
                    }
                }
                None => {
                    let (label, value) = row(body);
                    DoctorLine {
                        level: "ok".into(),
                        what: body.into(),
                        fix: String::new(),
                        text: l.into(),
                        label,
                        value,
                        detail: String::new(),
                    }
                }
            }
        })
        .collect()
}

pub fn engine_binary(dir: &Path) -> PathBuf {
    dir.join("bin").join(if cfg!(windows) { "basalt.exe" } else { "basalt" })
}

pub fn python(dir: &Path) -> PathBuf {
    if cfg!(windows) {
        dir.join(".venv").join("Scripts").join("python.exe")
    } else {
        dir.join(".venv").join("bin").join("python")
    }
}

#[derive(Debug, Serialize)]
pub struct Doctor {
    /// "engine" when `basalt doctor` answered, "manager" when this engine has no doctor and the Manager's own checks
    /// of the same pieces stand in.
    pub source: String,
    pub ok: bool,
    pub lines: Vec<DoctorLine>,
    pub raw: String,
}

/// `basalt doctor` of the engine in `dir`; an engine without the command gets the Manager's checks instead, labelled.
pub async fn doctor(dir: &Path, config: Option<&Path>, m: &Machine, libs: Option<&Path>) -> Result<Doctor, String> {
    let bin = engine_binary(dir);
    let mut cmd = tokio::process::Command::new(&bin);
    cmd.arg("doctor").current_dir(dir);
    if let Some(l) = libs {
        let (var, value) = crate::engine::cuda::env(l);
        cmd.env(var, value);
    }
    if let Some(c) = config {
        cmd.arg("--config").arg(c);
    }
    let out = cmd.output().await.map_err(|e| format!("{}: {e}", bin.display()))?;
    let raw = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    if raw.contains("unknown argument: doctor") {
        let lines = manager_checks(m, python(dir).exists(), libs);
        let ok = lines.iter().all(|l| l.level == "ok");
        let raw = lines.iter().map(|l| l.text.clone()).collect::<Vec<_>>().join("\n");
        return Ok(Doctor { source: "manager".into(), ok, lines, raw });
    }
    let mut lines = parse_doctor(&raw);
    // a doctor that ends badly without a line of its own format (a crash): one error line with its last words
    if !out.status.success() && !lines.iter().any(|l| l.level == "error") {
        let last = raw.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("no output").trim().to_string();
        let why = out.status.to_string().replace(": ", " ");
        lines = vec![shaped(
            "error",
            format!("basalt doctor failed ({why})"),
            &last,
            "Basalt doctor",
            &format!("Failed ({why})"),
            "",
        )];
    }
    Ok(Doctor { source: "engine".into(), ok: out.status.success(), lines, raw })
}

fn line(level: &str, what: String, fix: &str) -> DoctorLine {
    let (label, value) = row(&what);
    shaped(level, what, fix, &label, &value, "")
}

/// A check with its row given: label, value and detail.
fn shaped(level: &str, what: String, fix: &str, label: &str, value: &str, detail: &str) -> DoctorLine {
    let text = if fix.is_empty() { format!("manager: {what}") } else { format!("manager: {level}: {what}: {fix}") };
    DoctorLine {
        level: level.into(),
        what,
        fix: sentence(fix),
        text,
        label: label.into(),
        value: value.into(),
        detail: detail.into(),
    }
}

/// The pieces `basalt doctor` checks, as the Manager sees them: GPU, driver, glibc, cuBLAS and the Python environment.
pub fn manager_checks(m: &Machine, python_env: bool, libs: Option<&Path>) -> Vec<DoctorLine> {
    let mut v: Vec<DoctorLine> = platform_problems(m)
        .into_iter()
        .map(|p| match p.split_once(": ") {
            Some((what, fix)) => line("error", what.into(), fix),
            None => line("error", p, ""),
        })
        .collect();
    for g in &m.gpus {
        let value = format!("{} (compute capability {}, {} MiB)", g.name, g.sm, g.vram_mib);
        v.push(shaped("ok", format!("GPU {}: {value}", g.index), "", &format!("GPU {}", g.index), &value, ""));
    }
    if let Some(d) = &m.driver {
        v.push(shaped("ok", format!("Driver {d}"), "", "Driver", d, ""));
    }
    let cublas = crate::engine::cuda::VERSION;
    match libs {
        Some(p) => v.push(shaped(
            "ok",
            format!("cuBLAS {cublas} at {}", p.display()),
            "",
            "cuBLAS",
            cublas,
            &p.display().to_string(),
        )),
        None => v.push(shaped(
            "error",
            "cuBLAS is not fetched yet".into(),
            "start the engine once: the Manager fetches it from NVIDIA",
            "cuBLAS",
            "Not fetched yet",
            "",
        )),
    }
    if python_env {
        v.push(shaped("ok", "Python environment is there".into(), "", "Python environment", "Ready", ""));
    } else {
        v.push(shaped(
            "error",
            "Python environment is missing".into(),
            "install the engine again from the Engine page",
            "Python environment",
            "Missing",
            "",
        ));
    }
    v
}

/// The engine's model list as shipped with the installed engine.
pub fn models_json(dir: &Path) -> Result<Value, String> {
    let p = dir.join("docs").join("models").join("models.json");
    let text = std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", p.display()))
}

/// The catalog: the installed engine's models.json, or the repository's current one before any engine is installed.
pub async fn catalog(http: &reqwest::Client, repo: &str, engine: Option<&Path>) -> Result<Value, String> {
    if let Some(dir) = engine {
        return models_json(dir);
    }
    let url = format!("https://raw.githubusercontent.com/{repo}/main/docs/models/models.json");
    let resp = http.get(&url).send().await.map_err(|e| format!("{url}: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("{url}: HTTP {}", resp.status()));
    }
    resp.json().await.map_err(|e| format!("{url}: {e}"))
}

pub fn config_schema(dir: &Path) -> Option<Value> {
    let p = dir.join("docs").join("configuration").join("basalt_config.schema.json");
    serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hw::Gpu;

    fn machine() -> Machine {
        Machine {
            os: "linux".into(),
            os_name: "Ubuntu 26.04".into(),
            arch: "x64".into(),
            glibc: Some("2.42".into()),
            cpu: String::new(),
            cores: 16,
            ram_mib: 1 << 17,
            ram_free_mib: 1 << 16,
            disks: vec![],
            gpus: vec![Gpu { index: 0, name: "RTX 5090".into(), sm: "12.0".into(), vram_mib: 32607, used_mib: 0 }],
            driver: Some("580.95.05".into()),
            cuda: Some("13.0".into()),
            problems: vec![],
        }
    }

    fn api() -> Value {
        serde_json::json!([
            {"tag_name": "v0.7.4-rc1", "prerelease": true, "assets": []},
            {"tag_name": "v0.7.3", "published_at": "2026-12-11", "assets": [
                {"name": "basalt-v0.7.3-linux-x64.tar.gz", "size": 84640150, "digest": "sha256:800395a6", "browser_download_url": "https://x/l"},
                {"name": "basalt-v0.7.3-windows-x64.zip", "size": 81687865, "digest": "sha256:7da2e73c", "browser_download_url": "https://x/w"},
                {"name": "basalt-v0.7.3-linux-arm64.tar.gz", "size": 1, "browser_download_url": "https://x/a"}
            ]}
        ])
    }

    #[test]
    fn picks_the_archive_for_this_machine() {
        let rel = parse_releases(&api());
        assert_eq!(rel.len(), 1, "prereleases are skipped");
        assert_eq!(rel[0].2.len(), 2, "assets without a digest are skipped");
        let (t, d, a) = rel.into_iter().next().unwrap();
        let r = choose(&machine(), t.clone(), d.clone(), a.clone());
        assert_eq!(r.pick.unwrap().url, "https://x/l");
        let mut win = machine();
        win.os = "windows".into();
        win.glibc = None;
        assert_eq!(choose(&win, t, d, a).pick.unwrap().sha256, "7da2e73c");
    }

    #[test]
    fn refuses_machines_the_engine_cannot_run_on() {
        let (t, d, a) = parse_releases(&api()).into_iter().next().unwrap();
        let mut old = machine();
        old.driver = Some("575.51.03".into());
        old.glibc = Some("2.35".into());
        old.gpus[0].sm = "8.9".into();
        let r = choose(&old, t.clone(), d.clone(), a.clone());
        assert!(r.pick.is_none());
        assert_eq!(r.problems.len(), 3);
        let mut looping = machine();
        looping.driver = Some("615.40.01".into());
        assert!(choose(&looping, t.clone(), d.clone(), a.clone()).problems[0].contains("loops"));
        let mut arm = machine();
        arm.arch = "arm64".into();
        arm.gpus[0].sm = "12.1".into();
        assert!(choose(&arm, t.clone(), d.clone(), a.clone())
            .problems
            .iter()
            .any(|p| p.contains("no archive for linux-arm64")));
        let mut spark = arm.clone();
        spark.os = "windows".into();
        spark.glibc = None;
        spark.driver = Some("610.10".into());
        assert!(choose(&spark, t, d, a).problems.iter().any(|p| p.contains("R616")));
    }

    #[test]
    fn archive_names() {
        assert_eq!(archive_platform("basalt-v0.7.3-linux-x64.tar.gz"), Some(("linux".into(), "x64".into())));
        assert_eq!(archive_platform("basalt-v0.7.3-windows-arm64.zip"), Some(("windows".into(), "arm64".into())));
        assert_eq!(archive_platform("notes.txt"), None);
    }

    #[test]
    fn manager_checks_name_each_piece() {
        let m = machine();
        let l = manager_checks(&m, true, None);
        assert!(l.iter().any(|x| x.level == "error" && x.what.contains("cuBLAS")));
        assert!(l.iter().any(|x| x.level == "ok" && x.what.starts_with("GPU 0: RTX 5090")));
        let libs = Path::new("/d/cuda/13.1.0.3");
        assert!(manager_checks(&m, true, Some(libs)).iter().all(|x| x.level == "ok"));
        assert!(manager_checks(&m, false, Some(libs)).iter().any(|x| x.level == "error"));
    }

    #[test]
    fn parses_doctor_lines() {
        let l = parse_doctor("basalt: GPU 0: RTX 5090 (12.0)\nbasalt: error: cuBLAS 13 is not on the loader path: install the CUDA 13 toolkit\n");
        assert_eq!(l[0].level, "ok");
        assert_eq!(l[1].what, "cuBLAS 13 is not on the loader path");
        assert_eq!(l[1].fix, "Install the CUDA 13 toolkit");
        assert_eq!((l[0].label.as_str(), l[0].value.as_str()), ("GPU 0", "RTX 5090 (12.0)"));
    }

    #[test]
    fn release_notes_in_one_line() {
        let body = "# 0.7.3\n\n2026-12-10. Taken from `main`. Build from source: [building](https://x/b.md), or take a release archive ([platforms](https://x/p.md)). A patch release for Qwen4: a peer card holds copies. More text.\n\n## Highlights\n";
        assert_eq!(note_line(body), "A patch release for Qwen4: a peer card holds copies.");
        assert_eq!(note_line(""), "");
        assert!(note_line(&format!("{}. x", "word ".repeat(80))).ends_with("..."));
    }
}

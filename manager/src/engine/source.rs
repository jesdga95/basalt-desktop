//! The one place the Manager reads what the Basalt engine publishes about itself: its releases, its doctor, its model
//! list and its config schema. Today these are the GitHub releases API (with GitHub's sha256 digest per asset),
//! `bin/basalt doctor` text, docs/models/models.json and docs/configuration/basalt_config.schema.json. When Basalt ships
//! new catalog formats, the bodies here change. Signed archive verification lives in manifest.rs.
use std::path::{Path, PathBuf};
use std::time::Duration;

use basalt_common::util::GITHUB_LIMIT;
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
    pub unverified: bool,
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
    Release {
        unverified: super::manifest::legacy(&tag),
        tag,
        date,
        assets,
        pick: if problems.is_empty() { pick } else { None },
        problems,
        notes: String::new(),
    }
}

/// What the app shows when the release list cannot be read: a plain sentence. The URL and the cause go to the log.
fn plain(url: &str, cause: impl std::fmt::Display, sentence: &str) -> String {
    eprintln!("basalt-manager: {url}: {cause}");
    sentence.to_string()
}

const OFFLINE: &str =
    "Basalt could not reach GitHub to find the engine. Check that this computer is online, then try again.";
const ANSWER: &str = "GitHub did not give the list of engine versions. Try again in a few minutes.";

const OFFLINE_MODELS: &str =
    "Basalt could not reach GitHub to find the models. Check that this computer is online, then try again.";
const ANSWER_MODELS: &str = "GitHub did not give the list of models. Try again in a few minutes.";

/// Why the release list could not be read.
#[derive(Debug, Clone, PartialEq)]
pub enum Unread {
    /// GitHub takes no more requests from this network for this long.
    Limited(Duration),
    Failed(String),
}
impl From<String> for Unread {
    fn from(reason: String) -> Self {
        Self::Failed(reason)
    }
}
impl std::fmt::Display for Unread {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Limited(wait) => {
                let minutes = wait.as_secs().div_ceil(60).max(1);
                write!(f, "{GITHUB_LIMIT} Try again in {minutes} minute{}.", if minutes == 1 { "" } else { "s" })
            }
            Self::Failed(reason) => f.write_str(reason),
        }
    }
}

/// How long GitHub's answer says to wait, when it refused because of its request limit.
fn limited(resp: &reqwest::Response) -> Option<Duration> {
    if !matches!(resp.status().as_u16(), 403 | 429) {
        return None;
    }
    let number = |name: &str| resp.headers().get(name)?.to_str().ok()?.parse::<u64>().ok();
    let wait = match number("retry-after") {
        Some(seconds) => seconds,
        None if number("x-ratelimit-remaining") == Some(0) => {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            number("x-ratelimit-reset").map_or(3600, |at| at.saturating_sub(now))
        }
        None => return None,
    };
    // GitHub counts by the hour, and this computer's clock may be wrong
    Some(Duration::from_secs(wait.clamp(60, 3600)))
}

pub async fn releases(http: &reqwest::Client, api: &str, repo: &str, m: &Machine) -> Result<Vec<Release>, Unread> {
    // every published release, newest first: GitHub pages them a hundred at a time
    let mut out = Vec::new();
    for page in 1..=5 {
        let url = format!("{api}/repos/{repo}/releases?per_page=100&page={page}");
        let resp = http
            .get(&url)
            .header("Accept", "application/vnd.github+json")
            .send()
            .await
            .map_err(|e| plain(&url, e, OFFLINE))?;
        if let Some(wait) = limited(&resp) {
            eprintln!("basalt-manager: {url}: HTTP {}, the request limit", resp.status());
            return Err(Unread::Limited(wait));
        }
        if !resp.status().is_success() {
            return Err(plain(&url, format!("HTTP {}", resp.status()), ANSWER).into());
        }
        let list: Value = resp.json().await.map_err(|e| plain(&url, e, ANSWER))?;
        let n = list.as_array().ok_or_else(|| plain(&url, "expected a release list", ANSWER))?.len();
        let notes: std::collections::HashMap<&str, String> = list
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| Some((r["tag_name"].as_str()?, note_line(r["body"].as_str().unwrap_or("")))))
            .collect();
        out.extend(parse_releases(&list).into_iter().map(|(t, d, a)| {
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

#[derive(Debug, Default, Serialize, Clone, PartialEq)]
pub struct DoctorLine {
    /// "ok", "warn" or "error".
    pub level: String,
    /// A warning about something the engine does well without.
    pub optional: bool,
    pub what: String,
    pub fix: String,
    pub text: String,
    /// The row as the app lays it out: a sentence-case label, its value, and a detail line (a path) under the label.
    pub label: String,
    pub value: String,
    pub detail: String,
}

/// The first letter in upper case; an abbreviation the doctor writes in lower case ("ram") in capitals.
pub fn sentence(s: &str) -> String {
    if s == "ram" {
        return "RAM".into();
    }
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

/// The closing line of `basalt doctor`'s text ("no problems found", "a problem above stops `basalt serve`"): a verdict on
/// the checks, not a check.
fn is_summary(line: &str) -> bool {
    let body = line.split_once(": ").map(|(_, b)| b).unwrap_or(line);
    body == "no problems found" || body.starts_with("a problem above stops")
}

/// The short facts of the checks that carry a path or a long sentence, taken from `basalt doctor --json`: the label, the
/// value shown, and the full path (kept as the row's tooltip, never printed).
fn json_row(report: &Value, check: &Value) -> Option<(String, String, String)> {
    let message = check["message"].as_str().unwrap_or("");
    let ok = check["status"] != "fail";
    match check["id"].as_str()? {
        "python" if ok => {
            let p = &report["python"];
            Some((
                "Python".into(),
                format!("{}, packages as uv.lock pins", p["version"].as_str()?),
                p["executable"].as_str()?.into(),
            ))
        }
        "cublas" if ok && report["cuda"]["cublas"]["found"] == true => {
            let c = &report["cuda"]["cublas"];
            Some(("cuBLAS".into(), c["version"].as_str()?.into(), c["path"].as_str().unwrap_or("").into()))
        }
        "model" if ok => {
            let path = message.strip_prefix("model: ")?;
            Some(("Model".into(), file_name(path), path.into()))
        }
        "disk" if ok => {
            let d = &report["disk"];
            // decimal GB, as the Models page and the footer count the same folder's space
            let gb = d["free_bytes"].as_u64()? as f64 / 1e9;
            let free = if gb >= 100. { format!("{gb:.0} GB free") } else { format!("{gb:.1} GB free") };
            Some(("Disk for models".into(), free, d["path"].as_str().unwrap_or("").into()))
        }
        // the reason names every library file that was tried
        "video" if check["status"] == "warn" => {
            Some(("Video input".into(), "Off".into(), message.split_once(": ").map_or(message, |(w, _)| w).into()))
        }
        _ => None,
    }
}

/// The last component of a path written with either separator.
fn file_name(path: &str) -> String {
    path.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or(path).to_string()
}

/// The rows of a `basalt doctor --json` report: ok, warn or error, with the short facts of `json_row` where there are some.
pub fn parse_doctor_json(report: &Value) -> Vec<DoctorLine> {
    report["checks"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| {
            let message = c["message"].as_str().unwrap_or("").to_string();
            let level = match c["status"].as_str() {
                Some("fail") => "error",
                Some("warn") => "warn",
                _ => "ok",
            };
            let (what, fix) = match (level, message.split_once(": ")) {
                ("ok", _) => (message.clone(), String::new()),
                // a warning's long first words name a folder: only its advice is shown
                ("warn", Some((w, f))) => {
                    (w.to_string(), sentence(f.rsplit_once(": ").map_or(f, |(_, advice)| advice)))
                }
                (_, Some((w, f))) => (w.to_string(), sentence(f)),
                _ => (message.clone(), String::new()),
            };
            let (label, value, detail) = json_row(report, c).unwrap_or_else(|| {
                let (l, v) = row(&what);
                (l, v, String::new())
            });
            // without FFmpeg only video is missing
            let optional = level == "warn" && c["id"] == "video";
            DoctorLine { level: level.into(), optional, what, fix, text: message, label, value, detail }
        })
        .collect()
}

/// `basalt doctor` prints `TAG: error: <what>: <fix>` for a problem and `TAG: <what>` for a passed check.
pub fn parse_doctor(text: &str) -> Vec<DoctorLine> {
    text.lines()
        .filter(|l| !l.trim().is_empty() && !is_summary(l))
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
                        ..Default::default()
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
                        ..Default::default()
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

fn doctor_args(json: bool, config: Option<&Path>, binding: &crate::share::Binding) -> Vec<std::ffi::OsString> {
    let mut args: Vec<std::ffi::OsString> = vec!["doctor".into()];
    if json {
        args.push("--json".into());
    }
    args.extend(["--host".into(), binding.host.clone().into(), "--port".into(), binding.port.to_string().into()]);
    if let Some(c) = config {
        args.push("--config".into());
        args.push(c.as_os_str().to_owned());
    }
    args
}

/// Replace `basalt doctor`'s CLI `--port N` advice when the engine's port is busy with the Manager setting that owns it.
fn adapt_port_lines(lines: &mut [DoctorLine], binding: &crate::share::Binding) {
    let prefix = format!("port {} ", binding.port);
    for l in lines {
        if l.level != "error"
            || !l.what.starts_with(&prefix)
            || !l.what.contains("is not free")
            || l.what.contains("--web-port")
            || l.fix.contains("--web-port")
        {
            continue;
        }
        if binding.setting == "share_port" {
            if l.detail.is_empty() {
                l.detail = l.what.clone();
            }
            l.what = format!("Sharing needs port {} (in use on {})", binding.port, binding.host);
            l.label = format!("Sharing needs port {}", binding.port);
            l.value = "In use".into();
            l.fix = "Stop what holds it, or change the port in Settings > API".into();
        } else {
            l.fix = format!("Stop what holds it, or change {} in manager.json", binding.setting);
        }
    }
}

/// `basalt doctor` of the engine in `dir`, on the host and port the engine will serve (`binding`); an engine without
/// the command gets the Manager's checks instead, labelled.
pub async fn doctor(
    dir: &Path,
    config: Option<&Path>,
    m: &Machine,
    libs: Option<&Path>,
    binding: &crate::share::Binding,
) -> Result<Doctor, String> {
    let bin = engine_binary(dir);
    // `--json` first; an engine whose doctor predates it says "unknown argument: --json" and is asked again for its text
    let ask = |json: bool| {
        let mut cmd = crate::engine::command(&bin);
        cmd.args(doctor_args(json, config, binding)).current_dir(dir);
        if let Some(l) = libs {
            let (var, value) = crate::engine::cuda::env(l);
            cmd.env(var, value);
        }
        let shown = bin.display().to_string();
        async move { cmd.output().await.map_err(|e| format!("{shown}: {e}")) }
    };
    let mut out = ask(true).await?;
    if String::from_utf8_lossy(&out.stderr).contains("unknown argument: --json") {
        out = ask(false).await?;
    }
    let raw = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    if raw.contains("unknown argument: doctor") {
        let lines = manager_checks(m, python(dir).exists(), libs);
        let ok = lines.iter().all(|l| l.level == "ok");
        let raw = lines.iter().map(|l| l.text.clone()).collect::<Vec<_>>().join("\n");
        return Ok(Doctor { source: "manager".into(), ok, lines, raw });
    }
    // an engine whose doctor has --json answers with the report; one without it answers with its lines of text
    if let Some(report) = serde_json::from_slice::<Value>(&out.stdout).ok().filter(|v| v["schema"].is_number()) {
        let mut lines = parse_doctor_json(&report);
        adapt_port_lines(&mut lines, binding);
        return Ok(Doctor { source: "engine".into(), ok: report["ok"] == true, lines, raw });
    }
    let mut lines = parse_doctor(&raw);
    adapt_port_lines(&mut lines, binding);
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
        ..Default::default()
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
    let resp = http.get(&url).send().await.map_err(|e| plain(&url, e, OFFLINE_MODELS))?;
    if !resp.status().is_success() {
        return Err(plain(&url, format!("HTTP {}", resp.status()), ANSWER_MODELS));
    }
    resp.json().await.map_err(|e| plain(&url, e, ANSWER_MODELS))
}

pub fn config_schema(dir: &Path) -> Option<Value> {
    let p = dir.join("docs").join("configuration").join("basalt_config.schema.json");
    serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_unreadable_release_list_is_a_plain_sentence_without_the_url() {
        let url = "https://api.github.com/repos/x/y/releases?per_page=100&page=1";
        let shown = super::plain(url, "error sending request", super::OFFLINE);
        assert!(shown.contains("online") && !shown.contains("http") && !shown.contains("error sending"), "{shown}");
    }
    use super::*;
    use crate::hw::Gpu;

    /// GitHub's refusal as it came on 2026-12-25, with another reset time.
    #[tokio::test]
    async fn githubs_limit_is_told_apart_from_other_failures() {
        use axum::{http::StatusCode, routing::get};
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        let refused = [
            ("x-ratelimit-limit", "60".to_owned()),
            ("x-ratelimit-remaining", "0".to_owned()),
            ("x-ratelimit-reset", (now + 840).to_string()),
        ];
        let body = r#"{"message":"API rate limit exceeded"}"#;
        let app = axum::Router::new()
            .route("/repos/o/limit/releases", get(move || async move { (StatusCode::FORBIDDEN, refused, body) }))
            .route(
                "/repos/o/later/releases",
                get(|| async { (StatusCode::TOO_MANY_REQUESTS, [("retry-after", "90")]) }),
            )
            .route(
                "/repos/o/private/releases",
                get(|| async { (StatusCode::FORBIDDEN, [("x-ratelimit-remaining", "41")]) }),
            )
            .route("/repos/o/down/releases", get(|| async { StatusCode::BAD_GATEWAY }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        let http = basalt_common::fetch::client();
        let ask = async |repo: &str| releases(&http, &api, repo, &machine()).await.unwrap_err();
        let limit = ask("o/limit").await;
        assert!(matches!(limit, Unread::Limited(wait) if (835..=840).contains(&wait.as_secs())), "{limit:?}");
        assert_eq!(limit.to_string(), format!("{GITHUB_LIMIT} Try again in 14 minutes."));
        assert_eq!(ask("o/later").await, Unread::Limited(Duration::from_secs(90)));
        for repo in ["o/private", "o/down"] {
            assert_eq!(ask(repo).await, Unread::Failed(ANSWER.into()), "{repo}");
        }
    }

    #[test]
    fn the_ram_label_is_in_capitals() {
        assert_eq!(sentence("ram"), "RAM");
        assert_eq!(sentence("disk"), "Disk");
    }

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

    fn report() -> Value {
        serde_json::json!({
            "schema": 1, "ok": false,
            "python": {"version": "3.12.14", "executable": "/home/u/engines/v1/.venv/bin/python"},
            "cuda": {"cublas": {"found": true, "path": "/home/u/data/cuda/13.1.0.3/libcublas.so.13", "version": "13.1.0"}},
            "disk": {"path": "/data/models", "free_bytes": 37580963840u64, "total_bytes": 1u64 << 40},
            "checks": [
                {"id": "cublas", "status": "ok", "message": "cuBLAS 13.1.0 (/home/u/data/cuda/13.1.0.3/libcublas.so.13)"},
                {"id": "python", "status": "ok", "message": "Python 3.12.14 (/home/u/engines/v1/.venv/bin/python) with the packages uv.lock pins"},
                {"id": "model", "status": "ok", "message": "model: /data/models/qwen4-35b-a3b.basalt"},
                {"id": "port", "status": "ok", "message": "port 8080 on 0.0.0.0: this server"},
                {"id": "disk", "status": "warn", "message": "disk: 5.0 GiB free for /data/models: a model pack is tens of GiB, so free space or choose another folder"},
                {"id": "video", "status": "warn", "message": "video input is off (no FFmpeg libraries found (tried avformat-63.dll)): install FFmpeg 6, 7, 8 or 9 to read video (docs/platforms.md#ffmpeg-for-video); images and text work without it"},
                {"id": "web_port", "status": "fail", "message": "port 9 is in use (--web-port N)"}
            ]
        })
    }

    #[test]
    fn doctor_json_rows_are_short_with_the_path_in_the_detail() {
        let l = parse_doctor_json(&report());
        let at = |label: &str| l.iter().find(|x| x.label == label).unwrap();
        assert_eq!(
            (at("cuBLAS").value.as_str(), at("cuBLAS").detail.as_str()),
            ("13.1.0", "/home/u/data/cuda/13.1.0.3/libcublas.so.13")
        );
        assert_eq!(at("Python").value, "3.12.14, packages as uv.lock pins");
        assert_eq!(at("Python").detail, "/home/u/engines/v1/.venv/bin/python");
        assert_eq!(
            (at("Model").value.as_str(), at("Model").detail.as_str()),
            ("qwen4-35b-a3b.basalt", "/data/models/qwen4-35b-a3b.basalt")
        );
        assert_eq!(at("Port 8080 on 0.0.0.0").value, "this server");
        assert_eq!(at("Port 8080 on 0.0.0.0").level, "ok");
        assert!(l.iter().filter(|x| x.level != "error").all(|x| !x.label.contains('/') && !x.value.contains('/')));
    }

    #[test]
    fn doctor_json_levels_and_no_summary_row() {
        let l = parse_doctor_json(&report());
        assert_eq!(l.len(), 7, "one row per check, no verdict row");
        let video = l.iter().find(|x| x.optional).unwrap();
        assert_eq!((video.label.as_str(), video.value.as_str(), video.level.as_str()), ("Video input", "Off", "warn"));
        assert!(video.fix.starts_with("Install FFmpeg") && video.detail.contains("avformat-63.dll"));
        let disk = l.iter().find(|x| x.what.starts_with("disk")).unwrap();
        assert_eq!((disk.level.as_str(), disk.value.as_str()), ("warn", "37.6 GB free"));
        assert_eq!(disk.label, "Disk for models");
        assert_eq!(disk.fix, "A model pack is tens of GiB, so free space or choose another folder");
        assert_eq!(l.last().unwrap().level, "error");
        assert_eq!(l.last().unwrap().fix, "");
    }

    #[test]
    fn doctor_text_drops_the_summary_line() {
        let l = parse_doctor(
            "basalt doctor: GPU 0: RTX 5090 (12.0)\nbasalt doctor: a problem above stops `basalt serve`\n",
        );
        assert_eq!(l.len(), 1);
        assert!(parse_doctor("basalt doctor: no problems found\n").is_empty());
    }

    #[test]
    fn release_notes_in_one_line() {
        let body = "# 0.7.3\n\n2026-12-10. Taken from `main`. Build from source: [building](https://x/b.md), or take a release archive ([platforms](https://x/p.md)). A patch release for Qwen4: a peer card holds copies. More text.\n\n## Highlights\n";
        assert_eq!(note_line(body), "A patch release for Qwen4: a peer card holds copies.");
        assert_eq!(note_line(""), "");
        assert!(note_line(&format!("{}. x", "word ".repeat(80))).ends_with("..."));
    }

    fn test_binding(host: &str, port: u16, setting: &'static str) -> crate::share::Binding {
        crate::share::Binding { host: host.into(), port, setting, key_file: None }
    }

    #[test]
    fn doctor_args_follow_the_engine_binding() {
        let engine_binding = test_binding("127.0.0.1", 18080, "engine_port");
        assert_eq!(
            doctor_args(true, Some(Path::new("/d/basalt_config.json")), &engine_binding),
            vec![
                std::ffi::OsString::from("doctor"),
                "--json".into(),
                "--host".into(),
                "127.0.0.1".into(),
                "--port".into(),
                "18080".into(),
                "--config".into(),
                "/d/basalt_config.json".into(),
            ]
        );
        let share_binding = test_binding("0.0.0.0", 8080, "share_port");
        assert_eq!(
            doctor_args(false, None, &share_binding),
            vec![std::ffi::OsString::from("doctor"), "--host".into(), "0.0.0.0".into(), "--port".into(), "8080".into(),]
        );
    }

    #[test]
    fn busy_port_message_points_at_sharing_or_manager_setting() {
        let share_binding = test_binding("0.0.0.0", 8080, "share_port");
        let share_json = serde_json::json!({
            "schema": 1,
            "ok": false,
            "checks": [
                {"id": "port", "status": "fail", "message": "port 8080 on 0.0.0.0 is not free (Address already in use): stop what holds it, or give another with --port N"},
                {"id": "web_port", "status": "fail", "message": "port 8080 is in use (--web-port N)"}
            ]
        });
        let mut lines = parse_doctor_json(&share_json);
        adapt_port_lines(&mut lines, &share_binding);
        assert_eq!(lines[0].label, "Sharing needs port 8080");
        assert_eq!(lines[0].value, "In use");
        assert!(lines[0].fix.contains("Settings > API"), "{}", lines[0].fix);
        assert!(!lines[0].fix.contains("--port"), "{}", lines[0].fix);
        assert!(lines[0].detail.contains("Address already in use"), "{}", lines[0].detail);
        assert_eq!(lines[1].what, "port 8080 is in use (--web-port N)");

        let mut text_lines = parse_doctor(
            "basalt doctor: error: port 8080 on 0.0.0.0 is not free (Address already in use): stop what holds it, or give another with --port N\n",
        );
        adapt_port_lines(&mut text_lines, &share_binding);
        assert_eq!(text_lines[0].label, "Sharing needs port 8080");
        assert_eq!(text_lines[0].value, "In use");
        assert!(text_lines[0].fix.contains("Settings > API"), "{}", text_lines[0].fix);

        let engine_binding = test_binding("127.0.0.1", 18080, "engine_port");
        let engine_json = serde_json::json!({
            "schema": 1,
            "ok": false,
            "checks": [
                {"id": "port", "status": "fail", "message": "port 18080 on 127.0.0.1 is not free (Address already in use): stop what holds it, or give another with --port N"}
            ]
        });
        let mut engine_lines = parse_doctor_json(&engine_json);
        adapt_port_lines(&mut engine_lines, &engine_binding);
        assert!(engine_lines[0].label.contains("18080"), "{}", engine_lines[0].label);
        assert!(engine_lines[0].label.contains("Address already in use"), "{}", engine_lines[0].label);
        assert!(engine_lines[0].fix.contains("engine_port"), "{}", engine_lines[0].fix);
        assert!(engine_lines[0].fix.contains("manager.json"), "{}", engine_lines[0].fix);
        assert!(!engine_lines[0].fix.contains("--port"), "{}", engine_lines[0].fix);

        let ok_json = serde_json::json!({
            "schema": 1,
            "ok": true,
            "checks": [
                {"id": "port", "status": "ok", "message": "port 8080 on 0.0.0.0: this server"}
            ]
        });
        let before = parse_doctor_json(&ok_json);
        let mut after = before.clone();
        adapt_port_lines(&mut after, &share_binding);
        assert_eq!(after, before);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn doctor_passes_binding_and_adapts_busy_share_port() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let bin_dir = dir.path().join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        let args_log = dir.path().join("args.txt");
        let cfg = dir.path().join("basalt_config.json");
        std::fs::write(&cfg, "{}").unwrap();
        let script = format!(
            r#"#!/bin/sh
printf '%s\n' "$@" > "{}"
port=""
prev=""
for a in "$@"; do
  if [ "$prev" = "--port" ]; then
    port="$a"
  fi
  prev="$a"
done
if [ "$port" = "8080" ]; then
  printf '%s\n' '{{"schema":1,"ok":false,"checks":[{{"id":"port","status":"fail","message":"port 8080 on 0.0.0.0 is not free (Address already in use): stop what holds it, or give another with --port N"}}]}}'
  exit 1
fi
printf '%s\n' '{{"schema":1,"ok":true,"checks":[{{"id":"port","status":"ok","message":"port 18080 on 127.0.0.1 is free"}}]}}'
"#,
            args_log.display()
        );
        let bin = engine_binary(dir.path());
        std::fs::write(&bin, script).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();

        let m = machine();
        let share_binding = test_binding("0.0.0.0", 8080, "share_port");
        let d = doctor(dir.path(), Some(&cfg), &m, None, &share_binding).await.unwrap();
        let recorded: Vec<String> = std::fs::read_to_string(&args_log).unwrap().lines().map(str::to_owned).collect();
        assert_eq!(
            recorded,
            vec!["doctor", "--json", "--host", "0.0.0.0", "--port", "8080", "--config", &cfg.display().to_string()]
        );
        assert!(!d.ok);
        assert_eq!(d.lines[0].label, "Sharing needs port 8080");
        assert!(d.lines[0].fix.contains("Settings > API"), "{}", d.lines[0].fix);

        let engine_binding = test_binding("127.0.0.1", 18080, "engine_port");
        let d = doctor(dir.path(), None, &m, None, &engine_binding).await.unwrap();
        let recorded: Vec<String> = std::fs::read_to_string(&args_log).unwrap().lines().map(str::to_owned).collect();
        assert_eq!(recorded, vec!["doctor", "--json", "--host", "127.0.0.1", "--port", "18080"]);
        assert!(d.ok);
        assert_eq!(d.lines[0].label, "Port 18080 on 127.0.0.1 is free");
    }
}

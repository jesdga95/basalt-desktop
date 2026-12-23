//! Removing Basalt from this machine under /m/v1/remove. The plan says what goes and what it takes on disk; the
//! removal stops the engine, deletes the data folder (and the models Basalt downloaded, when asked) part by part,
//! takes the autostart away and ends the Manager. The app reads the progress from `GET /m/v1/remove`.
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use basalt_common::remove::{self, Roots};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use crate::api::{ApiError, App};
use crate::settings::{ModelDir, Paths};

type S = State<Arc<App>>;

/// The parts of a removal, in order. Each is one step of the app's progress.
pub const PARTS: [&str; 4] = ["engine", "caches", "models", "manager"];

/// The part a top-level entry of the data folder belongs to.
fn part_of(name: &str) -> &'static str {
    match name {
        "engines" | "cuda" | "tools" => "engine",
        "cache" | "community-runs" => "caches",
        "models" => "models",
        _ => "manager",
    }
}

pub struct Part {
    pub name: &'static str,
    pub paths: Vec<PathBuf>,
    pub bytes: u64,
}

pub struct Plan {
    pub parts: Vec<Part>,
    pub roots: Roots,
}

impl Plan {
    pub fn bytes(&self, part: &str) -> u64 {
        self.parts.iter().find(|p| p.name == part).map_or(0, |p| p.bytes)
    }
    pub fn total(&self) -> u64 {
        self.parts.iter().map(|p| p.bytes).sum()
    }
}

fn entries(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> =
        std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect::<Vec<_>>();
    v.sort();
    v
}

fn is_file(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.is_file())
}

/// The packs Basalt downloaded into folders the person picked, with their partial files, and the partial downloads
/// left there: the only things "remove models" deletes outside the data folder.
fn downloaded_elsewhere(paths: &Paths, dirs: &[ModelDir]) -> Vec<PathBuf> {
    let own = paths.default_models();
    let mut out: Vec<PathBuf> = Vec::new();
    for pack in crate::models::recorded(&paths.downloaded()).into_iter().filter(|p| !p.starts_with(&paths.root)) {
        let partial = basalt_common::fetch::part_path(&pack);
        let ranges = partial.with_file_name(format!("{}.ranges", partial.file_name().unwrap().to_string_lossy()));
        out.extend([pack, partial, ranges].into_iter().filter(|p| is_file(p)));
    }
    for d in dirs.iter().filter(|d| d.writable && d.path != own) {
        for p in entries(&d.path) {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if (name.ends_with(".basalt.part") || name.ends_with(".basalt.part.ranges"))
                && is_file(&p)
                && !out.contains(&p)
            {
                out.push(p);
            }
        }
    }
    out
}

/// What a removal deletes here, part by part, with the bytes each takes on disk. `models` adds the Manager's own
/// models folder and the packs it downloaded elsewhere; without it the models folder stays. Folders the person picked
/// stay with everything Basalt did not download, and so does `exe` (a running program Windows will not delete).
pub fn plan(paths: &Paths, dirs: &[ModelDir], models: bool, exe: Option<&Path>) -> Plan {
    let own = paths.default_models();
    let mut parts: Vec<Part> = PARTS.iter().map(|&name| Part { name, paths: Vec::new(), bytes: 0 }).collect();
    let mut add = |part: &str, p: PathBuf| {
        let i = PARTS.iter().position(|n| *n == part).unwrap_or(3);
        parts[i].bytes += remove::disk_use(&p);
        parts[i].paths.push(p);
    };
    for p in entries(&paths.root) {
        let part = part_of(&p.file_name().unwrap_or_default().to_string_lossy());
        if part != "models" || models {
            add(part, p);
        }
    }
    let mut roots = Roots::default().root(&paths.root);
    if models {
        for p in downloaded_elsewhere(paths, dirs) {
            roots = roots.file(&p);
            add("models", p);
        }
    } else {
        roots = roots.keep(&own);
    }
    for d in dirs.iter().filter(|d| d.path != own) {
        roots = roots.keep(&d.path);
    }
    if let Some(exe) = exe {
        roots = roots.keep(exe);
    }
    Plan { parts, roots }
}

/// A file that stayed, as the app shows it: its part, why, and what holds it open.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Left {
    pub part: &'static str,
    pub path: PathBuf,
    pub bytes: u64,
    pub error: String,
    pub in_use: bool,
    /// Programs running from the data folder: `[name, pid]`.
    pub programs: Vec<(String, u32)>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Status {
    /// idle, running or done.
    pub state: &'static str,
    /// stop, then the parts in order.
    pub part: &'static str,
    pub freed: u64,
    pub total: u64,
    pub left: Vec<Left>,
}

impl Default for Status {
    fn default() -> Self {
        Status { state: "idle", part: "", freed: 0, total: 0, left: Vec::new() }
    }
}

#[derive(Default)]
pub struct Removal {
    status: Arc<Mutex<Status>>,
    /// The app has read a clean finish: the Manager may end.
    reported: Arc<AtomicBool>,
    /// A removal has started: background work that writes the data folder gives up.
    begun: CancellationToken,
    /// Held by that work while it runs, so a removal deletes nothing before it has ended.
    writing: tokio::sync::RwLock<()>,
    /// Running as the service: take the autostart away and end the process after a clean removal.
    pub service: bool,
}

impl Removal {
    pub fn service() -> Self {
        Removal { service: true, ..Default::default() }
    }
    /// Whether a removal has started: the Manager then answers only the removal routes.
    pub fn started(&self) -> bool {
        self.status.lock().unwrap().state != "idle"
    }
    pub fn status(&self) -> Status {
        self.status.lock().unwrap().clone()
    }
    /// Run `work`, which writes the data folder, unless a removal has started; one that starts meanwhile drops it.
    /// `work` must write only between awaits, so that nothing lands once it is dropped.
    pub async fn unless_removing<T>(&self, work: impl Future<Output = Result<T, String>>) -> Result<T, String> {
        let _writing = self.writing.read().await;
        tokio::select! {
            biased;
            _ = self.begun.cancelled() => Err("Basalt is being removed from this machine".into()),
            r = work => r,
        }
    }
}

pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/m/v1/remove", get(status).post(start)).route("/m/v1/remove/plan", get(preview))
}

/// The Manager's own executable when it lies in the data folder and the OS keeps a running program's file.
fn locked_exe(root: &Path) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    (cfg!(windows) && exe.starts_with(root.canonicalize().ok()?)).then_some(exe)
}

/// `GET /m/v1/remove/plan`: what removing Basalt here frees, part by part, and where the models are.
async fn preview(State(app): S) -> Result<Json<Value>, ApiError> {
    let dirs = app.settings.read().unwrap().model_dirs.clone();
    let paths = app.paths.clone();
    let v = tokio::task::spawn_blocking(move || {
        let p = plan(&paths, &dirs, true, None);
        let own = paths.default_models();
        let recorded = crate::models::recorded(&paths.downloaded());
        let folders: Vec<Value> = dirs
            .iter()
            .filter(|d| d.path.is_dir())
            .map(|d| {
                // packs here that Basalt did not download stay even when models are removed
                let others = d.path != own
                    && entries(&d.path)
                        .iter()
                        .any(|f| f.extension().is_some_and(|e| e == "basalt") && !recorded.contains(f) && is_file(f));
                json!({"path": d.path, "own": d.path == own, "others": others})
            })
            .collect();
        json!({
            "os": crate::hw::os(), "root": paths.root,
            "parts": PARTS.iter().map(|n| (n.to_string(), json!(p.bytes(n)))).collect::<serde_json::Map<_, _>>(),
            "model_dirs": folders,
        })
    })
    .await
    .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(v))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Start {
    models: bool,
}

/// `POST /m/v1/remove {models}`: start removing Basalt here. Again after a removal that left files, it tries those.
async fn start(State(app): S, Json(b): Json<Start>) -> Result<Json<Status>, ApiError> {
    {
        let mut st = app.removal.status.lock().unwrap();
        if st.state == "running" {
            return Err(ApiError(StatusCode::CONFLICT, "Basalt is already being removed here".into()));
        }
        if app.switching.load(Ordering::SeqCst) {
            return Err(ApiError(StatusCode::CONFLICT, "an engine switch is running: try again when it ends".into()));
        }
        *st = Status { state: "running", part: "stop", ..Status::default() };
    }
    app.removal.begun.cancel();
    app.hub.log("manager", "removing Basalt from this machine");
    tokio::spawn(run(app.clone(), b.models));
    Ok(Json(app.removal.status()))
}

/// `GET /m/v1/remove`: the progress. Once the app has read a clean finish, the Manager ends.
async fn status(State(app): S) -> Json<Status> {
    let st = app.removal.status();
    if st.state == "done" && st.left.is_empty() {
        app.removal.reported.store(true, Ordering::SeqCst);
    }
    Json(st)
}

/// Stop what writes into the data folder: background fetches, downloads and the engine.
async fn stop_work(app: &App) {
    drop(app.removal.writing.write().await);
    for id in app.downloads.running() {
        app.downloads.pause(&id);
    }
    for _ in 0..50 {
        if app.downloads.running().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    use crate::server::State as Run;
    loop {
        match app.sup.status().state {
            Run::Starting | Run::Running => {
                if let Err(e) = app.sup.stop().await {
                    app.hub.log("manager", &format!("stopping the engine: {e}"));
                }
            }
            Run::Stopping => tokio::time::sleep(Duration::from_millis(200)).await,
            _ => break,
        }
    }
}

async fn run(app: Arc<App>, models: bool) {
    stop_work(&app).await;
    let unit = app.removal.service.then(|| crate::autostart::find(&app.paths.root)).flatten();
    let dirs = app.settings.read().unwrap().model_dirs.clone();
    let paths = app.paths.clone();
    let status = app.removal.status.clone();
    let left = tokio::task::spawn_blocking(move || {
        let exe = locked_exe(&paths.root);
        let plan = plan(&paths, &dirs, models, exe.as_deref());
        status.lock().unwrap().total = plan.total();
        let mut left = Vec::new();
        for part in &plan.parts {
            status.lock().unwrap().part = part.name;
            for p in &part.paths {
                let out = remove::delete(&plan.roots, p, &mut |b| status.lock().unwrap().freed += b);
                left.extend(out.left.into_iter().map(|l| (part.name, l)));
            }
        }
        let out = remove::delete(&plan.roots, &paths.root, &mut |b| status.lock().unwrap().freed += b);
        left.extend(out.left.into_iter().map(|l| ("manager", l)));
        let programs = if left.iter().any(|(_, l)| l.in_use) { remove::programs_in(&paths.root) } else { Vec::new() };
        left.into_iter()
            .map(|(part, l)| Left {
                part,
                programs: if l.in_use { programs.clone() } else { Vec::new() },
                path: l.path,
                bytes: l.bytes,
                error: l.error,
                in_use: l.in_use,
            })
            .collect::<Vec<_>>()
    })
    .await
    .unwrap_or_else(|e| {
        let error = format!("the removal stopped: {e}");
        vec![Left { part: "manager", path: app.paths.root.clone(), bytes: 0, error, in_use: false, programs: vec![] }]
    });
    let clean = left.is_empty();
    if clean {
        if let Some(a) = unit {
            if let Err(e) = crate::autostart::remove(&a, &crate::autostart::systemctl) {
                app.hub.log("manager", &format!("taking the autostart away: {e}"));
            }
        }
    }
    {
        let mut st = app.removal.status.lock().unwrap();
        st.state = "done";
        st.left = left;
    }
    if clean && app.removal.service {
        tokio::spawn(end(app.clone()));
    }
}

/// End the Manager once the app has read the finish (or after a while), so it is not left asking a closed port.
async fn end(app: Arc<App>) {
    for _ in 0..150 {
        if app.removal.reported.load(Ordering::SeqCst) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    if let Some(exe) = locked_exe(&app.paths.root) {
        crate::autostart::delete_after_exit(&exe, &app.paths.root);
    }
    std::process::exit(0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// A data folder like a used one, with a picked models folder beside it.
    fn data(base: &Path) -> (Paths, Vec<ModelDir>) {
        let root = base.join("basalt-manager");
        for d in ["engines/v1/bin", "cuda/13", "cache/fit", "cache/conversations", "community-runs", "tls", "models"] {
            fs::create_dir_all(root.join(d)).unwrap();
        }
        let w = |p: &str, n: usize| fs::write(root.join(p), vec![7u8; n]).unwrap();
        w("engines/v1/bin/basalt", 40_000);
        w("cuda/13/libcublas.so", 80_000);
        w("cache/conversations/a.bin", 20_000);
        w("community-runs/r.json", 100);
        w("tls/cert.der", 100);
        w("manager.json", 100);
        fs::write(root.join("devices.json"), "[]").unwrap();
        w("models/own.basalt", 50_000);
        // the fit cache is sparse: a big file that takes almost nothing
        crate::fit::write_sparse(&root.join("cache/fit/abc"), 1 << 32, &[]).unwrap();
        let picked = base.join("mnt-models");
        fs::create_dir_all(&picked).unwrap();
        fs::write(picked.join("theirs.basalt"), vec![1u8; 30_000]).unwrap();
        fs::write(picked.join("got.basalt"), vec![1u8; 60_000]).unwrap();
        fs::write(picked.join("next.basalt.part"), vec![1u8; 9_000]).unwrap();
        fs::write(picked.join("notes.txt"), b"mine").unwrap();
        let paths = Paths::new(root);
        crate::models::record(&paths.downloaded(), &picked.join("got.basalt")).unwrap();
        let dirs = vec![ModelDir { path: picked, writable: true }];
        (paths, dirs)
    }

    #[test]
    fn the_plan_sorts_the_data_folder_into_parts_and_counts_real_disk_use() {
        let t = tempfile::tempdir().unwrap();
        let (paths, dirs) = data(t.path());
        let off = plan(&paths, &dirs, false, None);
        let names = |p: &Plan, part: &str| -> Vec<String> {
            let part = p.parts.iter().find(|x| x.name == part).unwrap();
            part.paths.iter().map(|x| x.file_name().unwrap().to_string_lossy().into_owned()).collect()
        };
        assert_eq!(names(&off, "engine"), ["cuda", "engines"]);
        assert_eq!(names(&off, "caches"), ["cache", "community-runs"]);
        assert!(names(&off, "models").is_empty());
        assert_eq!(names(&off, "manager"), ["devices.json", "downloads.json", "manager.json", "tls"]);
        assert!(off.bytes("engine") >= 120_000 && off.bytes("engine") < 200_000);
        // the 4 GiB sparse file counts what it uses, not its length
        assert!(off.bytes("caches") < 1 << 20, "{}", off.bytes("caches"));
        let on = plan(&paths, &dirs, true, None);
        assert_eq!(names(&on, "models"), ["models", "got.basalt", "next.basalt.part"]);
        assert!(on.bytes("models") >= 119_000);
        assert_eq!(on.bytes("engine"), off.bytes("engine"));
    }

    #[test]
    fn without_models_the_models_stay_and_everything_else_goes() {
        let t = tempfile::tempdir().unwrap();
        let (paths, dirs) = data(t.path());
        let p = plan(&paths, &dirs, false, None);
        let mut freed = 0;
        for part in &p.parts {
            for path in &part.paths {
                assert!(remove::delete(&p.roots, path, &mut |b| freed += b).left.is_empty());
            }
        }
        assert!(remove::delete(&p.roots, &paths.root, &mut |_| {}).left.is_empty());
        assert_eq!(freed, p.total());
        assert_eq!(entries(&paths.root), [paths.default_models()]);
        assert!(paths.default_models().join("own.basalt").exists());
        let picked = &dirs[0].path;
        for f in ["theirs.basalt", "got.basalt", "next.basalt.part", "notes.txt"] {
            assert!(picked.join(f).exists(), "{f}");
        }
    }

    #[test]
    fn with_models_only_what_basalt_downloaded_goes_from_a_picked_folder() {
        let t = tempfile::tempdir().unwrap();
        let (paths, dirs) = data(t.path());
        let p = plan(&paths, &dirs, true, None);
        for part in &p.parts {
            for path in &part.paths {
                assert!(remove::delete(&p.roots, path, &mut |_| {}).left.is_empty());
            }
        }
        assert!(remove::delete(&p.roots, &paths.root, &mut |_| {}).left.is_empty());
        assert!(!paths.root.exists());
        let picked = &dirs[0].path;
        assert!(!picked.join("got.basalt").exists() && !picked.join("next.basalt.part").exists());
        assert!(picked.join("theirs.basalt").exists() && picked.join("notes.txt").exists());
        // the picked folder itself is never deleted, even when asked directly
        assert_eq!(remove::delete(&p.roots, picked, &mut |_| {}).freed, 0);
        assert!(picked.exists());
    }

    #[test]
    fn a_ledger_entry_pointing_into_a_kept_folder_by_a_link_is_not_followed() {
        let t = tempfile::tempdir().unwrap();
        let (paths, dirs) = data(t.path());
        // a recorded path that is now a folder (or anything not a plain file) is not deleted
        let odd = dirs[0].path.join("odd.basalt");
        fs::create_dir_all(odd.join("inside")).unwrap();
        crate::models::record(&paths.downloaded(), &odd).unwrap();
        let p = plan(&paths, &dirs, true, None);
        assert!(!p.parts[2].paths.contains(&odd));
        assert!(remove::delete(&p.roots, &odd, &mut |_| {}).freed == 0 && odd.join("inside").exists());
    }

    #[tokio::test]
    async fn the_api_needs_a_paired_device_runs_the_parts_and_then_answers_nothing_else() {
        let t = tempfile::tempdir().unwrap();
        let (paths, _) = data(t.path());
        let (url, _, device) = crate::api::tests::serve_for_test(&paths.root).await;
        let c = basalt_common::fetch::client();
        let r = c.post(format!("{url}/m/v1/remove")).json(&json!({"models": false})).send().await.unwrap();
        assert_eq!(r.status(), 401);
        let r = c.post(format!("{url}/m/v1/remove")).bearer_auth("guess").json(&json!({"models": false}));
        assert_eq!(r.send().await.unwrap().status(), 401);
        let plan: Value =
            c.get(format!("{url}/m/v1/remove/plan")).bearer_auth(&device).send().await.unwrap().json().await.unwrap();
        assert_eq!(plan["root"], json!(paths.root));
        let parts: Vec<&String> = plan["parts"].as_object().unwrap().keys().collect();
        assert_eq!(parts.len(), 4);
        assert!(plan["parts"]["models"].as_u64().unwrap() >= 50_000);
        let r = c.post(format!("{url}/m/v1/remove")).bearer_auth(&device).json(&json!({"models": false}));
        let started: Value = r.send().await.unwrap().json().await.unwrap();
        assert_eq!(started["state"], "running");
        let mut seen = Vec::new();
        let done = loop {
            let st: Value =
                c.get(format!("{url}/m/v1/remove")).bearer_auth(&device).send().await.unwrap().json().await.unwrap();
            let part = st["part"].as_str().unwrap().to_string();
            if seen.last() != Some(&part) {
                seen.push(part);
            }
            if st["state"] == "done" {
                break st;
            }
            assert!(seen.len() < 10);
            tokio::time::sleep(Duration::from_millis(5)).await;
        };
        // the parts only move forward
        let order = |p: &String| ["stop", "engine", "caches", "models", "manager"].iter().position(|x| x == p);
        assert!(seen.windows(2).all(|w| order(&w[0]) < order(&w[1])), "{seen:?}");
        assert_eq!(done["left"], json!([]));
        assert_eq!(done["freed"], done["total"]);
        assert!(done["total"].as_u64().unwrap() > 140_000);
        assert_eq!(entries(&paths.root), [paths.default_models()]);
        // the token still works for the removal, nothing else answers
        let r = c.get(format!("{url}/m/v1/settings")).bearer_auth(&device).send().await.unwrap();
        assert_eq!(r.status(), 409);
    }

    /// The community runs are fetched in the background from the moment the Manager starts.
    #[tokio::test]
    async fn a_removal_ends_a_running_fetch_and_nothing_it_wrote_stays() {
        use axum::routing::get as route;
        let sha = "a".repeat(40);
        let files: Vec<Value> = (0..400)
            .map(|i| json!({"path": format!("docs/community/runs/m/{i}.json"), "type": "blob", "size": 9}))
            .collect();
        let commit = json!({"sha": sha});
        let server = Router::new()
            .route("/repos/{o}/{r}/commits/{tag}", route(move || async move { Json(commit) }))
            .route("/repos/{o}/{r}/git/trees/{sha}", route(move || async move { Json(json!({"tree": files})) }))
            .route(
                "/{*rest}",
                route(|| async {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    "{}"
                }),
            );
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, server).await.unwrap() });
        let t = tempfile::tempdir().unwrap();
        let (paths, _) = data(t.path());
        let (app, _) = crate::api::tests::app_for_test(&paths.root);
        let fetch = {
            let (app, url) = (app.clone(), url.clone());
            tokio::spawn(async move { crate::runs::fetch_kept(&app, &url, &url, "v1", &["m".to_string()]).await })
        };
        let written = paths.root.join("community-runs").join(&sha).join("m");
        while entries(&written).is_empty() {
            assert!(!fetch.is_finished(), "the fetch ended before it wrote a file");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let _ = start(State(app.clone()), Json(Start { models: false })).await.ok().unwrap();
        while app.removal.status().state != "done" {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(fetch.await.unwrap().is_err());
        assert_eq!(app.removal.status().left, []);
        assert_eq!(entries(&paths.root), [paths.default_models()]);
        // work that comes later does not start
        assert!(crate::runs::fetch_kept(&app, &url, &url, "v1", &["m".to_string()]).await.is_err());
        assert_eq!(entries(&paths.root), [paths.default_models()]);
    }

    #[test]
    fn the_parts_run_in_a_fixed_order() {
        let t = tempfile::tempdir().unwrap();
        let (paths, dirs) = data(t.path());
        let names: Vec<&str> = plan(&paths, &dirs, true, None).parts.iter().map(|p| p.name).collect();
        assert_eq!(names, PARTS);
    }

    #[test]
    fn a_running_program_in_the_data_folder_is_kept_for_last() {
        let t = tempfile::tempdir().unwrap();
        let (paths, dirs) = data(t.path());
        let exe = paths.root.join("basalt-manager.exe");
        fs::write(&exe, b"exe").unwrap();
        let p = plan(&paths, &dirs, true, Some(&exe));
        for part in &p.parts {
            for path in &part.paths {
                remove::delete(&p.roots, path, &mut |_| {});
            }
        }
        remove::delete(&p.roots, &paths.root, &mut |_| {});
        assert_eq!(entries(&paths.root), [exe]);
    }
}

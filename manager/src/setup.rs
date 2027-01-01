//! One-click setup: the engine, cuBLAS and the model pack fetched at the same time, then the config written, the engine
//! started and its model loaded. An engine-only setup fetches just the engine and cuBLAS (or finds them already there)
//! and writes nothing else. It runs here rather than in the app, so a closed window does not stop it and a
//! remote machine sets itself up the same way. `GET /m/v1/setup` answers where it is; `setup` events carry each change.
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::api::{self, App};
use crate::engine::{cuda, install};
use crate::models;

/// How long the engine may take to load the model before the setup says it failed.
const LOAD_TIMEOUT: Duration = Duration::from_secs(900);

pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/m/v1/setup", get(status).post(start))
}

/// Where the setup is: `state` idle, running, done or failed; `step` fetch, config, start, load or ready; and one lane
/// per piece being fetched, with bytes done and total.
#[derive(Default)]
pub struct Progress(Mutex<Value>);

impl Progress {
    pub(crate) fn get(&self) -> Value {
        let v = self.0.lock().unwrap().clone();
        if v.is_null() {
            json!({"state": "idle", "lanes": []})
        } else {
            v
        }
    }
}

fn err(code: StatusCode, m: impl Into<String>) -> Response {
    (code, Json(json!({"error": m.into()}))).into_response()
}

async fn status(State(app): State<Arc<App>>) -> Json<Value> {
    Json(app.setup.get())
}

#[derive(Deserialize)]
struct Body {
    /// The index of the recommended setup, as `/m/v1/recommend` lists them.
    setup: Option<usize>,
    /// Set up the engine and its NVIDIA libraries only: no model, no config entry, nothing started.
    #[serde(default)]
    engine_only: bool,
}

/// The detail of a lane whose piece was already on the machine.
const PRESENT: &str = "Already installed";

struct Lane {
    id: String,
    label: String,
    detail: String,
    total: u64,
}

async fn start(State(app): State<Arc<App>>, Json(b): Json<Body>) -> Response {
    let index = match (b.setup, b.engine_only) {
        (Some(i), false) => Some(i),
        (None, true) => None,
        _ => return err(StatusCode::BAD_REQUEST, "give either a setup index or engine_only, not both and not neither"),
    };
    let before = {
        let mut cur = app.setup.0.lock().unwrap();
        if cur["state"] == "running" {
            return err(StatusCode::CONFLICT, "a setup is already running");
        }
        std::mem::replace(&mut *cur, json!({"state": "running", "step": "plan", "lanes": []}))
    };
    match plan(&app, index).await {
        Ok(p) => {
            let snap = json!({
                "state": "running", "step": "fetch", "model": p.model_name, "alias": p.alias, "error": null,
                "engine_only": p.setup.is_none(), "already": p.setup.is_none() && p.engine.is_none() && !p.cuda,
                "lanes": p.lanes.iter().map(|l| {
                    let have = l.detail == PRESENT;
                    json!({"id": l.id, "label": l.label, "detail": l.detail, "done": if have { l.total } else { 0 }, "total": l.total,
                           "state": if have { "done" } else { "running" }})
                }).collect::<Vec<_>>(),
            });
            publish(&app, snap.clone());
            let app2 = app.clone();
            tokio::spawn(async move { run(app2, p, snap).await });
            Json(app.setup.get()).into_response()
        }
        Err(e) => {
            *app.setup.0.lock().unwrap() = before;
            err(StatusCode::BAD_REQUEST, e)
        }
    }
}

struct Plan {
    /// None for an engine-only setup.
    setup: Option<crate::recommend::Setup>,
    alias: Option<String>,
    model_name: Option<String>,
    /// The cuBLAS archive is to be fetched.
    cuda: bool,
    /// The pack on disk, or the one to download into `into`.
    local: Option<std::path::PathBuf>,
    remote: Option<(String, models::RemoteFile, std::path::PathBuf)>,
    engine: Option<(String, crate::engine::source::Asset)>,
    lanes: Vec<Lane>,
}

/// The engine and cuBLAS lanes: what is missing is fetched. An engine-only setup also lists what is already there as
/// finished lanes, so the screen can say it checked them.
async fn engine_lanes(
    app: &Arc<App>,
    lanes: &mut Vec<Lane>,
    need: &mut u64,
    listed: bool,
) -> Result<Option<(String, crate::engine::source::Asset)>, String> {
    let engine = if let Some((tag, _)) = install::active(&app.paths) {
        if listed {
            lanes.push(Lane {
                id: format!("engine-{tag}"),
                label: format!("Engine {tag}"),
                detail: PRESENT.into(),
                total: 0,
            });
        }
        None
    } else {
        let rels = api::release_list(app).await.map_err(|e| e.1)?;
        let rel = rels.into_iter().find(|r| r.pick.is_some()).ok_or("no engine release runs on this machine")?;
        let asset = rel.pick.clone().unwrap();
        lanes.push(Lane {
            id: format!("engine-{}", rel.tag),
            label: if rel.unverified {
                format!("Engine {} · unverified", rel.tag)
            } else {
                format!("Engine {}", rel.tag)
            },
            detail: asset.name.clone(),
            total: asset.size,
        });
        *need += asset.size * 3;
        Some((rel.tag, asset))
    };
    if cuda::ready(&app.paths).is_none() {
        let size = cuda::archive().map(|a| a.size).ok_or("NVIDIA ships no cuBLAS 13 for this machine")?;
        lanes.push(Lane {
            id: "cuda".into(),
            label: "CUDA libraries".into(),
            detail: format!("cuBLAS {} from NVIDIA", cuda::VERSION),
            total: size,
        });
        *need += size * 3;
    } else if listed {
        lanes.push(Lane { id: "cuda".into(), label: "CUDA libraries".into(), detail: PRESENT.into(), total: 0 });
    }
    Ok(engine)
}

/// Refuse up front when the disk holding `at` cannot take `need` bytes and a gigabyte to spare.
fn enough_disk(machine: &crate::hw::Machine, at: &std::path::Path, need: u64) -> Result<(), String> {
    if need == 0 {
        return Ok(());
    }
    let Some(free) = crate::hw::free_mib_at(machine, at) else { return Ok(()) };
    let need_mib = (need >> 20) + 1024;
    if need_mib > free {
        return Err(format!(
            "not enough disk: {} needs {:.1} GB and has {:.1} GB free",
            at.display(),
            need_mib as f64 / 1024.0,
            free as f64 / 1024.0
        ));
    }
    Ok(())
}

/// Decide what to fetch, and refuse up front what cannot work: no engine for this machine, or too little disk. No index
/// plans the engine and cuBLAS alone.
async fn plan(app: &Arc<App>, index: Option<usize>) -> Result<Plan, String> {
    let mut lanes = Vec::new();
    let mut need: u64 = 0;
    let Some(index) = index else {
        let engine = engine_lanes(app, &mut lanes, &mut need, true).await?;
        enough_disk(&api::probe().await, &app.paths.engines(), need)?;
        let cuda = cuda::ready(&app.paths).is_none();
        return Ok(Plan { setup: None, alias: None, model_name: None, cuda, local: None, remote: None, engine, lanes });
    };
    let machine = api::probe().await;
    let setup = api::recommend_for(app, &machine).await.into_iter().nth(index).ok_or(format!("no setup {index}"))?;
    if setup.fit == "no" {
        return Err(format!("{} does not fit this machine: {}", setup.model, setup.fit_note));
    }
    let catalog = api::catalog(app).await;
    let entry = catalog["models"].as_array().into_iter().flatten().find(|m| m["id"] == setup.model.as_str());
    let model_name = entry.and_then(|m| m["name"].as_str()).unwrap_or(&setup.model).to_string();
    let dirs = app.settings.read().unwrap().model_dirs.clone();
    // the setup's version: on this server, or downloaded
    let local = models::local_found(&dirs, &catalog)
        .into_iter()
        .find(|l| l.model.as_deref() == Some(&setup.model) && l.file == setup.file);
    let engine = engine_lanes(app, &mut lanes, &mut need, false).await?;
    let cuda = cuda::ready(&app.paths).is_none();
    let remote = match &local {
        Some(_) => None,
        None => {
            let model = entry.ok_or("model missing from catalog")?;
            let repo = model["pack"]
                .as_str()
                .and_then(models::repo_of)
                .ok_or(format!("{} has no pack to download", setup.model))?;
            let repo = basalt_common::packs::source(model, &setup.file, &repo).to_owned();
            let files = models::remote_files(&app.http, &repo).await?;
            let file = models::unique_versions(model, &files)?
                .into_iter()
                .find(|f| basalt_common::packs::local_name(&f.file) == Some(setup.file.as_str()))
                .ok_or(format!("{repo} has no {} for {}", setup.file, setup.model))?;
            let into = models::writable_dir(&dirs).ok_or("no writable models folder in manager.json")?.path.clone();
            std::fs::create_dir_all(&into).map_err(|e| format!("{}: {e}", into.display()))?;
            let name = basalt_common::packs::local_name(&file.file).ok_or("invalid pack name")?;
            let left = file.size.saturating_sub(basalt_common::fetch::have(&into.join(name)));
            lanes.push(Lane {
                id: name.to_owned(),
                label: model_name.clone(),
                detail: file.file.clone(),
                total: file.size,
            });
            need += left;
            enough_disk(&machine, &into, need)?;
            Some((repo, file, into))
        }
    };
    let alias = crate::recommend::alias(&setup.model);
    Ok(Plan {
        setup: Some(setup),
        alias: Some(alias),
        model_name: Some(model_name),
        cuda,
        local: local.map(|l| l.path),
        remote,
        engine,
        lanes,
    })
}

fn publish(app: &App, v: Value) {
    let mut ev = v.clone();
    ev["type"] = json!("setup");
    *app.setup.0.lock().unwrap() = v;
    app.hub.send(ev);
}

async fn run(app: Arc<App>, p: Plan, mut snap: Value) {
    let result = steps(&app, &p, &mut snap).await;
    match result {
        Ok(()) => {
            snap["state"] = json!("done");
            snap["step"] = json!("ready");
        }
        Err(e) => {
            app.hub.log("manager", &format!("setup: {e}"));
            snap["state"] = json!("failed");
            snap["error"] = json!(e);
        }
    }
    publish(&app, snap);
}

async fn steps(app: &Arc<App>, p: &Plan, snap: &mut Value) -> Result<(), String> {
    let mut rx = app.hub.subscribe();
    if let Some((tag, asset)) = p.engine.clone() {
        let (paths, http, hub) = (app.paths.clone(), app.http.clone(), app.hub.clone());
        tokio::spawn(async move {
            if let Err(e) = install::install(paths, http, hub.clone(), tag.clone(), asset).await {
                hub.send(json!({"type": "job", "id": format!("engine-{tag}"), "state": "failed", "error": e}));
            }
        });
    } else if cuda::ready(&app.paths).is_none() {
        let (paths, http, hub) = (app.paths.clone(), app.http.clone(), app.hub.clone());
        tokio::spawn(async move {
            let _ = cuda::ensure_job(&http, &paths, &hub).await;
        });
    }
    let model_path = match (&p.local, &p.remote) {
        (Some(path), _) => Some(path.clone()),
        (None, Some((repo, file, into))) => {
            let free = crate::hw::free_mib_at(&api::probe().await, into);
            let name = app.downloads.start(
                app.http.clone(),
                app.hub.clone(),
                repo.clone(),
                file.clone(),
                into.clone(),
                free,
            )?;
            Some(into.join(name))
        }
        (None, None) => None,
    };
    let mut deadline = tokio::time::Instant::now() + Duration::from_secs(120);
    while snap["lanes"].as_array().is_some_and(|l| l.iter().any(|x| x["state"] != "done")) {
        let ev = match tokio::time::timeout_at(deadline, rx.recv()).await {
            Err(_) => return Err("nothing moved for two minutes: check the network and try again".into()),
            Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => continue,
            Ok(Err(e)) => return Err(e.to_string()),
            Ok(Ok(ev)) => ev,
        };
        if !matches!(ev["type"].as_str(), Some("job" | "download")) {
            continue;
        }
        let Some(lane) = snap["lanes"].as_array_mut().and_then(|l| l.iter_mut().find(|x| x["id"] == ev["id"])) else {
            continue;
        };
        let before = lane.clone();
        // bytes only grow: the unpack and Python steps report no bytes, and must not move the lane back
        if let Some(d) = ev["done"].as_u64() {
            let total = lane["total"].as_u64().unwrap_or(d);
            let was = lane["done"].as_u64().unwrap_or(0);
            let fetched = matches!(ev["step"].as_str(), Some("unpack" | "python"));
            lane["done"] = json!(if fetched { total } else { d.min(total).max(was) });
        }
        let state = ev["state"].as_str().unwrap_or("running");
        if ev["type"] == "job" && ev["step"].is_string() {
            lane["step"] = ev["step"].clone();
        }
        lane["state"] = json!(state);
        match state {
            "done" => {
                lane["done"] = lane["total"].clone();
            }
            "failed" => {
                let label = lane["label"].as_str().unwrap_or("").to_owned();
                if ev["damaged"] == true {
                    lane["done"] = json!(0);
                    lane["damaged"] = json!(true);
                    return Err(format!("The download of {label} was damaged, so I removed it. Try again."));
                }
                let why = ev["error"].as_str().unwrap_or("failed").to_string();
                return Err(format!("{}: {why}", lane["label"].as_str().unwrap_or("")));
            }
            "paused" => return Err(format!("{} was paused", lane["label"].as_str().unwrap_or(""))),
            _ => {}
        }
        if *lane != before {
            deadline = tokio::time::Instant::now() + Duration::from_secs(120);
            publish(app, snap.clone());
        }
    }
    // an engine-only setup ends with the engine and its libraries in place: no config entry, nothing started
    let (Some(setup), Some(alias), Some(model_path)) = (&p.setup, &p.alias, model_path) else { return Ok(()) };
    snap["step"] = json!("config");
    publish(app, snap.clone());
    // one absolute path, written once: the config resolves a relative one against its own folder
    let model_path = std::path::absolute(&model_path).unwrap_or(model_path);
    let st = api::store(app);
    // made on the file as it is when written: one edited by hand meanwhile is read again, never written over
    st.change(api::schema(app).as_ref(), |current| {
        let value: Value = serde_json::from_str(&crate::config::strip_comments(current)).unwrap_or(json!({}));
        serde_json::to_string_pretty(&crate::recommend::apply(&value, setup, &model_path.display().to_string(), alias))
            .map(|text| text + "\n")
            .map_err(|e| e.to_string())
    })
    .map_err(|e| {
        let crate::config::WriteError::Problems(problems) = e else {
            app.hub.log("manager", "setup: the config kept changing while it was written");
            return "Basalt couldn't save the engine's settings. Try again.".to_string();
        };
        let details = problems.iter().map(|x| x.message.clone()).collect::<Vec<_>>().join("; ");
        app.hub.log("manager", &format!("setup: the config has problems: {details}"));
        if problems.iter().any(|x| x.message.ends_with("does not exist")) {
            "Basalt couldn't find the model file. Try again.".to_string()
        } else {
            "Basalt couldn't save the engine's settings. Try again.".to_string()
        }
    })?;
    app.hub.send(json!({"type": "config"}));
    snap["step"] = json!("start");
    publish(app, snap.clone());
    if matches!(app.sup.status().state, crate::server::State::Running | crate::server::State::Starting) {
        app.sup.stop().await?;
    }
    api::start_engine(app, false).await?;
    snap["step"] = json!("load");
    publish(app, snap.clone());
    app.sup.wait_loaded(LOAD_TIMEOUT).await
}

#[cfg(test)]
mod tests {
    use crate::api::tests::serve_for_test;
    use crate::engine::{cuda, install, source};
    use crate::settings::Paths;
    use serde_json::{json, Value};

    async fn post(url: &str, owner: &str, body: Value) -> reqwest::Response {
        basalt_common::fetch::client()
            .post(format!("{url}/m/v1/setup"))
            .bearer_auth(owner)
            .json(&body)
            .send()
            .await
            .unwrap()
    }

    async fn finished(url: &str, owner: &str) -> Value {
        let c = basalt_common::fetch::client();
        for _ in 0..100 {
            let v: Value =
                c.get(format!("{url}/m/v1/setup")).bearer_auth(owner).send().await.unwrap().json().await.unwrap();
            if v["state"] != "running" {
                return v;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        panic!("the setup did not finish");
    }

    #[test]
    fn the_disk_check_names_the_folder_and_the_sizes() {
        let disk = |free_mib| crate::hw::Disk { mount: "/".into(), total_mib: 100_000, free_mib };
        let m = |free_mib| crate::hw::Machine {
            os: "linux".into(),
            os_name: "x".into(),
            arch: "x86_64".into(),
            glibc: None,
            cpu: "x".into(),
            cores: 1,
            ram_mib: 1,
            ram_free_mib: 1,
            disks: vec![disk(free_mib)],
            gpus: vec![],
            driver: None,
            cuda: None,
            problems: vec![],
        };
        let at = std::path::Path::new("/data/engines");
        // 3 GiB of engine and libraries needs 4 GiB with the spare gigabyte
        assert!(super::enough_disk(&m(4096), at, 3 << 30).is_ok());
        // nothing to fetch needs no space
        assert!(super::enough_disk(&m(10), at, 0).is_ok());
        assert_eq!(
            super::enough_disk(&m(2048), at, 3 << 30).unwrap_err(),
            "not enough disk: /data/engines needs 4.0 GB and has 2.0 GB free"
        );
    }

    #[tokio::test]
    async fn a_setup_needs_a_model_or_engine_only_and_never_both() {
        let dir = tempfile::tempdir().unwrap();
        let (url, owner, _) = serve_for_test(dir.path()).await;
        for body in [json!({}), json!({"setup": 0, "engine_only": true}), json!({"setup": null, "engine_only": false})]
        {
            assert_eq!(post(&url, &owner, body).await.status(), 400);
        }
        // a refused request leaves the setup idle
        assert_eq!(finished(&url, &owner).await["state"], "idle");
    }

    #[tokio::test]
    async fn an_engine_only_setup_on_a_machine_that_has_both_checks_and_finishes() {
        let dir = tempfile::tempdir().unwrap();
        let (url, owner, _) = serve_for_test(dir.path()).await;
        let paths = Paths::new(dir.path().to_path_buf());
        let eng = paths.engines().join("v0.7.4");
        let bin = source::engine_binary(&eng);
        std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
        std::fs::write(&bin, "x").unwrap();
        install::activate(&paths, "v0.7.4").unwrap();
        std::fs::create_dir_all(cuda::dir(&paths)).unwrap();
        std::fs::write(cuda::dir(&paths).join(".complete"), "").unwrap();

        let r = post(&url, &owner, json!({"engine_only": true})).await;
        assert_eq!(r.status(), 200);
        let done = finished(&url, &owner).await;
        assert_eq!(done["state"], "done");
        assert_eq!(done["step"], "ready");
        assert_eq!(done["engine_only"], true);
        assert_eq!(done["already"], true);
        assert!(done["model"].is_null() && done["alias"].is_null());
        let lanes = done["lanes"].as_array().unwrap();
        assert_eq!(
            lanes.iter().map(|l| l["label"].as_str().unwrap()).collect::<Vec<_>>(),
            ["Engine v0.7.4", "CUDA libraries"]
        );
        assert!(lanes.iter().all(|l| l["state"] == "done" && l["detail"] == "Already installed"));
        // no model entry and no engine start
        assert!(!paths.config().exists());
        let c = basalt_common::fetch::client();
        let st: Value =
            c.get(format!("{url}/m/v1/server")).bearer_auth(&owner).send().await.unwrap().json().await.unwrap();
        assert_ne!(st["state"], "running");
        assert_ne!(st["state"], "starting");
        // it can run again
        assert_eq!(post(&url, &owner, json!({"engine_only": true})).await.status(), 200);
        assert_eq!(finished(&url, &owner).await["state"], "done");
    }
}

#[cfg(test)]
#[tokio::test]
async fn failed_verification_clears_full_progress() {
    use crate::{
        auth::Devices,
        events::Hub,
        models::Downloads,
        pair::Pairing,
        server::Supervisor,
        settings::{Paths, Settings},
    };
    use std::sync::RwLock;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    basalt_common::fetch::install_tls_provider();
    let paths = Paths::new(dir.to_path_buf());
    let devices = Devices::load(&paths, "test".into()).unwrap();
    let (_device, _) = devices.add("laptop").unwrap();
    let hub = Arc::new(Hub::default());
    let app = Arc::new(App {
        paths: paths.clone(),
        fingerprint: String::new(),
        settings: RwLock::new(Settings::default()),
        devices,
        pairing: Pairing::default(),
        hub: hub.clone(),
        sup: Supervisor::new(0, hub),
        downloads: Arc::new(Downloads::new(paths.downloaded())),
        http: basalt_common::fetch::client(),
        maintenance: Default::default(),
        switching: Default::default(),
        releases: Default::default(),
        setup: Default::default(),
        speeds: Default::default(),
        speeds_gate: Default::default(),
        hardware: Default::default(),
        removal: Default::default(),
    });
    std::fs::create_dir_all(cuda::dir(&paths)).unwrap();
    std::fs::write(cuda::dir(&paths).join(".complete"), "").unwrap();
    assert!(cuda::ready(&paths).is_some());
    let p = Plan {
        setup: None,
        alias: None,
        model_name: None,
        cuda: false,
        local: None,
        remote: None,
        engine: None,
        lanes: vec![],
    };
    let initial = json!({"state":"running","step":"fetch","lanes":[{"id":"model","label":"Qwen","state":"running","done":0,"total":100}]});
    let events = async {
        tokio::task::yield_now().await;
        app.hub.send(json!({"type":"download","id":"model","state":"verifying","done":100,"total":100}));
        app.hub.send(json!({"type":"download","id":"model","state":"failed","damaged":true,"done":100,"total":100}));
    };
    tokio::time::timeout(Duration::from_secs(3), async {
        tokio::join!(run(app.clone(), p, initial), events);
    })
    .await
    .unwrap();
    let result = app.setup.get();
    assert_eq!(result["state"], "failed");
    let lane = &result["lanes"][0];
    assert!(lane["state"] == "failed" && lane["done"] == 0, "Stale progress: {result}");
}

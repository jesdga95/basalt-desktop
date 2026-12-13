//! One-click setup: the engine, cuBLAS and the model pack fetched at the same time, then the config written, the engine
//! started and its model loaded. It runs here rather than in the app, so a closed window does not stop it and a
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
    fn get(&self) -> Value {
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
    setup: usize,
}

struct Lane {
    id: String,
    label: String,
    detail: String,
    total: u64,
}

async fn start(State(app): State<Arc<App>>, Json(b): Json<Body>) -> Response {
    let before = {
        let mut cur = app.setup.0.lock().unwrap();
        if cur["state"] == "running" {
            return err(StatusCode::CONFLICT, "a setup is already running");
        }
        std::mem::replace(&mut *cur, json!({"state": "running", "step": "plan", "lanes": []}))
    };
    match plan(&app, b.setup).await {
        Ok(p) => {
            let snap = json!({
                "state": "running", "step": "fetch", "model": p.model_name, "alias": p.alias, "error": null,
                "lanes": p.lanes.iter().map(|l| json!({"id": l.id, "label": l.label, "detail": l.detail, "done": 0,
                                                        "total": l.total, "state": "running"})).collect::<Vec<_>>(),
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
    setup: crate::recommend::Setup,
    alias: String,
    model_name: String,
    /// The pack on disk, or the one to download into `into`.
    local: Option<std::path::PathBuf>,
    remote: Option<(String, models::RemoteFile, std::path::PathBuf)>,
    engine: Option<(String, crate::engine::source::Asset)>,
    lanes: Vec<Lane>,
}

/// Decide what to fetch, and refuse up front what cannot work: no engine for this machine, or too little disk.
async fn plan(app: &Arc<App>, index: usize) -> Result<Plan, String> {
    let machine = api::probe().await;
    let setup = api::recommend_for(app, &machine).await.into_iter().nth(index).ok_or(format!("no setup {index}"))?;
    if setup.fit == "no" {
        return Err(format!("{} does not fit this machine: {}", setup.model, setup.fit_note));
    }
    let catalog = api::catalog(app).await;
    let entry = catalog["models"].as_array().into_iter().flatten().find(|m| m["id"] == setup.model.as_str());
    let model_name = entry.and_then(|m| m["name"].as_str()).unwrap_or(&setup.model).to_string();
    let dirs = app.settings.read().unwrap().model_dirs.clone();
    let local = models::local_found(&dirs, &catalog, &models::known_dirs(&app.paths))
        .into_iter()
        .find(|l| l.model.as_deref() == Some(&setup.model));
    let mut lanes = Vec::new();
    let mut need: u64 = 0;
    let engine = if install::active(&app.paths).is_some() {
        None
    } else {
        let rels = api::release_list(app).await.map_err(|e| e.1)?;
        let rel = rels.into_iter().find(|r| r.pick.is_some()).ok_or("no engine release runs on this machine")?;
        let asset = rel.pick.clone().unwrap();
        lanes.push(Lane {
            id: format!("engine-{}", rel.tag),
            label: format!("Engine {}", rel.tag),
            detail: asset.name.clone(),
            total: asset.size,
        });
        need += asset.size * 3;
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
        need += size * 3;
    }
    let remote = match &local {
        Some(_) => None,
        None => {
            let repo = entry
                .and_then(|m| m["pack"].as_str())
                .and_then(models::repo_of)
                .ok_or(format!("{} has no pack to download", setup.model))?;
            let files = models::remote_files(&app.http, &repo).await?;
            let file = models::pick_file(&files, &setup.model)
                .ok_or(format!("{repo} has no .basalt file for {}", setup.model))?;
            // a folder that already holds part of this file wins, so nothing is downloaded twice
            let into = match models::resume_dir(&models::known_dirs(&app.paths), &file.file) {
                Some(d) => d,
                None => models::writable_dir(&dirs).ok_or("no writable models folder in manager.json")?.path.clone(),
            };
            std::fs::create_dir_all(&into).map_err(|e| format!("{}: {e}", into.display()))?;
            let left = file.size.saturating_sub(basalt_common::fetch::have(&into.join(&file.file)));
            lanes.push(Lane {
                id: file.file.clone(),
                label: model_name.clone(),
                detail: file.file.clone(),
                total: file.size,
            });
            need += left;
            if let Some(free) = crate::hw::free_mib_at(&machine, &into) {
                let need_mib = (need >> 20) + 1024;
                if need_mib > free {
                    return Err(format!(
                        "not enough disk: {} needs {:.1} GB and has {:.1} GB free",
                        into.display(),
                        need_mib as f64 / 1024.0,
                        free as f64 / 1024.0
                    ));
                }
            }
            Some((repo, file, into))
        }
    };
    let alias = crate::recommend::alias(&setup.model);
    Ok(Plan { setup, alias, model_name, local: local.map(|l| l.path), remote, engine, lanes })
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
        (Some(path), _) => path.clone(),
        (None, Some((repo, file, into))) => {
            let free = crate::hw::free_mib_at(&api::probe().await, into);
            app.downloads.start(app.http.clone(), app.hub.clone(), repo.clone(), file.clone(), into.clone(), free)?;
            into.join(&file.file)
        }
        (None, None) => return Err("no model to set up".into()),
    };
    while snap["lanes"].as_array().is_some_and(|l| l.iter().any(|x| x["state"] != "done")) {
        let ev = match tokio::time::timeout(Duration::from_secs(120), rx.recv()).await {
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
        match state {
            "done" => {
                lane["state"] = json!("done");
                lane["done"] = lane["total"].clone();
            }
            "failed" => {
                let label = lane["label"].as_str().unwrap_or("");
                if ev["damaged"] == true {
                    return Err(format!("The download of {label} was damaged, so I removed it. Try again."));
                }
                let why = ev["error"].as_str().unwrap_or("failed").to_string();
                return Err(format!("{}: {why}", lane["label"].as_str().unwrap_or("")));
            }
            "paused" => return Err(format!("{} was paused", lane["label"].as_str().unwrap_or(""))),
            _ => {}
        }
        publish(app, snap.clone());
    }
    snap["step"] = json!("config");
    publish(app, snap.clone());
    // one absolute path, written once: the config resolves a relative one against its own folder
    let model_path = std::path::absolute(&model_path).unwrap_or(model_path);
    let st = api::store(app);
    let current = st.read()?;
    let value: Value = serde_json::from_str(&crate::config::strip_comments(&current)).unwrap_or(json!({}));
    let text = serde_json::to_string_pretty(&crate::recommend::apply(
        &value,
        &p.setup,
        &model_path.display().to_string(),
        &p.alias,
    ))
    .map_err(|e| e.to_string())?
        + "\n";
    st.write(&text, api::schema(app).as_ref()).map_err(|problems| {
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
    api::start_engine(app).await?;
    snap["step"] = json!("load");
    publish(app, snap.clone());
    app.sup.wait_healthy(LOAD_TIMEOUT).await
}

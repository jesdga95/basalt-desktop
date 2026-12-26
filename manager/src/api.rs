//! The Manager's HTTPS API (docs/protocol.md): routes, device-token auth, the source-address rule and the stream.
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, Path as UrlPath, Query, Request, State};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, delete, get, post};
use axum::{Json, Router};
use base64::Engine as _;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::Devices;
use crate::config;
use crate::engine::switch::{self, ConfigChoice, Fit, Switcher};
use crate::engine::{cuda, install, source, versions};
use crate::events::Hub;
use crate::models::{self, Downloads};
use crate::pair::Pairing;
use crate::server::{Launch, Supervisor};
use crate::settings::{Paths, Settings};

pub use basalt_common::MANAGER_PROTOCOL as PROTOCOL;

mod config_routes;
use config_routes::*;

pub struct App {
    pub maintenance: crate::upgrade::Maintenance,
    pub paths: Paths,
    pub settings: RwLock<Settings>,
    pub fingerprint: String,
    pub devices: Devices,
    pub pairing: Pairing,
    pub hub: Arc<Hub>,
    pub sup: Arc<Supervisor>,
    pub downloads: Arc<Downloads>,
    pub http: reqwest::Client,
    /// Set while an engine switch runs; a second one is refused.
    pub switching: std::sync::atomic::AtomicBool,
    /// The last answer about engine releases, and when it came.
    pub releases: crate::engine::releases::Cache,
    pub setup: crate::setup::Progress,
    /// The speeds from the community runs, and when they were read (an empty answer is asked again after ten minutes).
    pub speeds: std::sync::Mutex<Option<(std::time::Instant, Arc<Vec<crate::runs::Speed>>)>>,
    /// Held while the speeds are being fetched, so the start-up fetch and a request share one fetch.
    pub speeds_gate: tokio::sync::Mutex<()>,
    /// The box's hardware now (sample.rs): the Engine page and Salty read it.
    pub hardware: crate::sample::Sampler,
    /// Removing Basalt from this machine (remove.rs).
    pub removal: crate::remove::Removal,
}

type S = State<Arc<App>>;

pub(crate) struct ApiError(pub StatusCode, pub String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error": self.1}))).into_response()
    }
}

fn bad(m: impl Into<String>) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, m.into())
}

fn fail(m: impl Into<String>) -> ApiError {
    ApiError(StatusCode::INTERNAL_SERVER_ERROR, m.into())
}

type R = Result<Json<Value>, ApiError>;

/// Loopback always; private ranges (RFC 1918, link-local, ULA, CGNAT) when LAN is on.
pub fn source_allowed(ip: IpAddr, lan: bool) -> bool {
    let ip = match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(IpAddr::V6(v6)),
        v4 => v4,
    };
    if ip.is_loopback() {
        return true;
    }
    lan && match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            v4.is_private() || v4.is_link_local() || (o[0] == 100 && (64..128).contains(&o[1]))
        }
        IpAddr::V6(v6) => {
            let s = v6.segments()[0];
            (s & 0xfe00) == 0xfc00 || (s & 0xffc0) == 0xfe80
        }
    }
}

fn bearer(h: &HeaderMap) -> Option<&str> {
    h.get("authorization")?.to_str().ok()?.strip_prefix("Bearer ")
}

async fn guard(State(app): S, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request, next: Next) -> Response {
    let lan = app.settings.read().unwrap().lan;
    if !source_allowed(peer.ip(), lan) {
        return ApiError(StatusCode::FORBIDDEN, "this address may not use the Manager".into()).into_response();
    }
    let path = req.uri().path();
    let open = matches!(path, "/m/v1/hello" | "/m/v1/pair/start" | "/m/v1/pair/finish");
    let token = bearer(req.headers()).unwrap_or("");
    let reservation = path == "/m/v1/upgrade/reserve";
    let owner_only = path == "/m/v1/pair/direct" || reservation;
    let ok = open || app.devices.is_owner(token) || (!owner_only && app.devices.check(token));
    if !ok {
        return ApiError(StatusCode::UNAUTHORIZED, "missing or unknown device token: pair this device first".into())
            .into_response();
    }
    // once a removal starts, nothing may start the engine or write the data folder again
    if app.removal.started() && !path.starts_with("/m/v1/remove") && path != "/m/v1/hello" {
        return ApiError(StatusCode::CONFLICT, "Basalt is being removed from this machine".into()).into_response();
    }
    let _permit = if reservation || req.method() == axum::http::Method::GET {
        None
    } else {
        let permit = app.maintenance.until.read().await;
        if permit.is_some_and(|t| t > std::time::Instant::now()) {
            return ApiError(StatusCode::CONFLICT, "The Manager is restarting for an update.".into()).into_response();
        }
        Some(permit)
    };
    next.run(req).await
}

pub fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/m/v1/hello", get(hello))
        .route("/m/v1/upgrade/reserve", post(crate::upgrade::reserve))
        .route("/m/v1/pair/start", post(pair_start))
        .route("/m/v1/pair/finish", post(pair_finish))
        .route("/m/v1/pair/code", post(pair_code).get(pair_code_current))
        .route("/m/v1/pair/direct", post(pair_direct))
        .route("/m/v1/devices", get(devices))
        .route("/m/v1/devices/{id}", delete(device_remove))
        .route("/m/v1/machine", get(machine))
        .route("/m/v1/hardware", get(hardware))
        .route("/m/v1/settings", get(settings_get).patch(settings_patch))
        .route("/m/v1/share", get(share_get).patch(share_patch))
        .route("/m/v1/share/key", post(share_regenerate))
        .route("/m/v1/engine", get(engine))
        .route("/m/v1/engine/releases", get(releases))
        .route("/m/v1/engine/install", post(engine_install))
        .route("/m/v1/engine/switch", post(engine_switch))
        .route("/m/v1/engine/previous", post(engine_previous))
        .route("/m/v1/engine/fit", get(engine_fit))
        .route("/m/v1/engine/doctor", get(doctor))
        .route("/m/v1/engine/docs", get(engine_docs))
        .route("/m/v1/engine/docs/{*path}", get(engine_doc))
        .route("/m/v1/models", get(models_list))
        .route("/m/v1/models/files", get(model_files))
        .route("/m/v1/models/fit", post(crate::fit::route))
        .route("/m/v1/models/download", post(download_start))
        .route("/m/v1/models/download/{id}", delete(download_pause))
        .route("/m/v1/models/file", delete(model_delete))
        .route("/m/v1/models/partial", delete(partial_delete))
        .route("/m/v1/config", get(config_get).put(config_put))
        .route("/m/v1/config/check", post(config_check))
        .route("/m/v1/config/history", get(config_history))
        .route("/m/v1/config/history/{id}", get(config_version))
        .route("/m/v1/config/rollback", post(config_rollback))
        .route("/m/v1/config/propose", post(config_propose))
        .route("/m/v1/recommend", get(recommend))
        .route("/m/v1/speeds", get(speeds_route))
        .route("/m/v1/server", get(server_status))
        .route("/m/v1/server/start", post(server_start))
        .route("/m/v1/server/stop", post(server_stop))
        .route("/m/v1/shutdown", post(shutdown))
        .route("/m/v1/server/{op}", post(server_control))
        .route("/m/v1/logs", get(logs))
        .route("/m/v1/state", get(state))
        .route("/m/v1/stream", get(stream))
        .merge(crate::storage::routes())
        .merge(crate::remove::routes())
        .merge(crate::browse::routes())
        .merge(crate::setup::routes())
        .route("/v1/{*rest}", any(proxy))
        .route("/api/salty/config", get(proxy))
        .route("/health", get(proxy))
        .route("/status", get(proxy))
        .layer(middleware::from_fn_with_state(app.clone(), guard))
        .with_state(app)
}

async fn hello(State(app): S) -> Json<Value> {
    Json(json!({
        "product": "basalt-manager", "version": env!("CARGO_PKG_VERSION"), "protocol": PROTOCOL,
        "name": app.settings.read().unwrap().name, "fingerprint": app.fingerprint,
        "os": crate::hw::os(), "arch": crate::hw::arch(),
    }))
}

fn b64(s: &str) -> Result<Vec<u8>, ApiError> {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(s.trim_end_matches('=')).map_err(|_| bad("not base64url"))
}

fn enc(b: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b)
}

fn fp_bytes(app: &App) -> [u8; 32] {
    hex::decode(&app.fingerprint).ok().and_then(|v| v.try_into().ok()).unwrap_or([0; 32])
}

#[derive(Deserialize)]
struct PairStart {
    #[serde(rename = "X")]
    x: String,
    name: String,
}

async fn pair_start(State(app): S, Json(b): Json<PairStart>) -> R {
    let started = app.pairing.start(&b64(&b.x)?, &b.name, &fp_bytes(&app)).map_err(bad)?;
    Ok(Json(json!({"session": started.session, "Y": enc(&started.y_msg), "confirm": enc(&started.confirm)})))
}

#[derive(Deserialize)]
struct PairFinish {
    session: String,
    confirm: String,
}

async fn pair_finish(State(app): S, Json(b): Json<PairFinish>) -> R {
    let name = app
        .pairing
        .finish(&b.session, &b64(&b.confirm)?, &fp_bytes(&app))
        .map_err(|e| ApiError(StatusCode::FORBIDDEN, e))?;
    let (token, device) = app.devices.add(&name).map_err(fail)?;
    app.hub.log("manager", &format!("paired {name} ({device}) with a code"));
    Ok(Json(json!({"token": token, "device": device})))
}

async fn pair_code(State(app): S) -> R {
    let (code, expires) = app.pairing.new_code();
    Ok(Json(json!({"code": code, "display": crate::pair::spake::display(&code), "expires": expires,
                   "fingerprint": app.fingerprint})))
}

/// The code that is open now (a new one when none is), for `basalt-manager code`.
async fn pair_code_current(State(app): S) -> R {
    let (code, expires) = app.pairing.current_code();
    Ok(Json(json!({"code": code, "display": crate::pair::spake::display(&code), "expires": expires,
                   "fingerprint": app.fingerprint})))
}

#[derive(Deserialize)]
struct Named {
    name: String,
}

async fn pair_direct(State(app): S, Json(b): Json<Named>) -> R {
    let (token, device) = app.devices.add(&b.name).map_err(fail)?;
    app.hub.log("manager", &format!("paired {} ({device}) from this machine", b.name));
    let s = app.settings.read().unwrap();
    Ok(Json(json!({"token": token, "device": device, "fingerprint": app.fingerprint, "port": s.port, "name": s.name})))
}

async fn devices(State(app): S) -> R {
    Ok(Json(json!(app.devices.views())))
}

async fn device_remove(State(app): S, UrlPath(id): UrlPath<String>) -> R {
    match app.devices.remove(&id).map_err(fail)? {
        true => Ok(Json(json!({"removed": id}))),
        false => Err(ApiError(StatusCode::NOT_FOUND, format!("no device {id}"))),
    }
}

pub(crate) async fn probe() -> crate::hw::Machine {
    tokio::task::spawn_blocking(crate::hw::probe).await.expect("probe")
}

/// The cards alone: a fraction of a whole `probe`.
pub(crate) async fn gpus() -> Vec<crate::hw::Gpu> {
    tokio::task::spawn_blocking(|| crate::hw::cards().unwrap_or_default().0).await.expect("cards")
}

async fn machine() -> R {
    let m = probe().await;
    let mut v = json!(m);
    v["blockers"] = json!(source::platform_problems(&m));
    Ok(Json(v))
}

/// The last hardware sample, or one taken now before the first.
async fn hardware(State(app): S) -> R {
    if let Some(h) = app.hardware.last() {
        return Ok(Json(json!(h)));
    }
    let a = app.clone();
    let h = tokio::task::spawn_blocking(move || {
        let models = crate::models::writable_dir(&a.settings.read().unwrap().model_dirs).map(|d| d.path.clone());
        a.hardware.sample(&a.paths.engines(), a.sup.status().pid, models.as_deref())
    })
    .await
    .map_err(|e| fail(e.to_string()))?;
    Ok(Json(json!(h)))
}

async fn settings_get(State(app): S) -> R {
    Ok(Json(json!(*app.settings.read().unwrap())))
}

/// The settings the app may change; the rest is edited in manager.json.
#[derive(Deserialize)]
struct SettingsPatch {
    engine_keep: Option<usize>,
    /// The folder to load models from besides the data folder: one that already holds packs, read-only, so its packs
    /// are used where they are. It replaces the folder picked before.
    model_dir: Option<PathBuf>,
}

async fn settings_patch(State(app): S, Json(b): Json<SettingsPatch>) -> R {
    let s = {
        let mut s = app.settings.write().unwrap();
        if let Some(k) = b.engine_keep {
            s.engine_keep = k.min(50);
        }
        if let Some(d) = b.model_dir {
            if !d.is_dir() {
                return Err(bad(format!("{} is not a folder on this machine", d.display())));
            }
            // the picked folder is the one models folder: models load from it and downloads go to it
            basalt_common::browse::write_probe(&d).map_err(|e| {
                if basalt_common::browse::is_read_only(&e) {
                    bad(format!("{} is read-only. Pick a folder Basalt can write to.", d.display()))
                } else {
                    bad(format!("can't write to {}: {e}", d.display()))
                }
            })?;
            s.model_dirs = vec![crate::settings::ModelDir { path: d, writable: true }];
        }
        s.clone()
    };
    crate::settings::save(&app.paths, &s).map_err(fail)?;
    Ok(Json(json!(s)))
}

/// The API-sharing page of Settings: the switch, port and key mode, the addresses to reach the engine at, the model
/// names clients put in their model field, and the engine key.
async fn share_get(State(app): S) -> R {
    Ok(Json(share_view(&app).await?))
}

async fn share_view(app: &App) -> Result<Value, ApiError> {
    let (s, key_file) = {
        let s = app.settings.read().unwrap();
        (s.clone(), app.paths.engine_key())
    };
    let addresses = tokio::task::spawn_blocking(crate::share::addresses).await.map_err(|e| fail(e.to_string()))?;
    let key = crate::share::read_or_create_key(&key_file).map_err(fail)?;
    Ok(json!({
        "share_api": s.share_api, "share_port": s.share_port, "share_key": s.share_key,
        "addresses": addresses, "models": model_aliases(app), "key": key,
    }))
}

/// The aliases of the config's models: what a client puts in its model field.
fn model_aliases(app: &App) -> Vec<String> {
    let Ok(text) = store(app).read() else { return Vec::new() };
    let v: Value = serde_json::from_str(&config::strip_comments(&text)).unwrap_or(Value::Null);
    v["models"]
        .as_array()
        .map(|m| m.iter().filter_map(|m| m["alias"].as_str().map(String::from)).collect())
        .unwrap_or_default()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SharePatch {
    share_api: Option<bool>,
    share_port: Option<u16>,
    share_key: Option<bool>,
}

fn engine_up(app: &App) -> bool {
    matches!(app.sup.status().state, crate::server::State::Running | crate::server::State::Starting)
}

/// Start the engine again with the current settings: stop it if it is up, then start it, when `wanted`.
async fn restart_engine(app: &App, wanted: bool) -> Result<(), String> {
    if wanted {
        if engine_up(app) {
            app.sup.stop().await?;
        }
        start_engine(app).await?;
    }
    Ok(())
}

async fn share_patch(State(app): S, Json(b): Json<SharePatch>) -> R {
    let (before, after) = {
        let mut s = app.settings.write().unwrap();
        let before = s.clone();
        if let Some(p) = b.share_port {
            crate::share::check_port(p, &s).map_err(bad)?;
            s.share_port = p;
        }
        if let Some(on) = b.share_api {
            s.share_api = on;
        }
        if let Some(k) = b.share_key {
            s.share_key = k;
        }
        (before, s.clone())
    };
    let changed =
        (before.share_api, before.share_port, before.share_key) != (after.share_api, after.share_port, after.share_key);
    if changed {
        crate::settings::save(&app.paths, &after).map_err(fail)?;
        let was_up = engine_up(&app);
        if let Err(e) = restart_engine(&app, was_up).await {
            // the settings that did not start stay out: the engine comes back as it was
            *app.settings.write().unwrap() = before.clone();
            crate::settings::save(&app.paths, &before).map_err(fail)?;
            let _ = restart_engine(&app, was_up).await;
            return Err(bad(e));
        }
        app.hub.log("manager", &format!("API sharing: {}", if after.share_api { "on" } else { "off" }));
    }
    Ok(Json(share_view(&app).await?))
}

/// Write a new engine key and restart the engine with it.
async fn share_regenerate(State(app): S) -> R {
    crate::share::new_key(&app.paths.engine_key()).map_err(fail)?;
    let was_up = engine_up(&app);
    restart_engine(&app, was_up).await.map_err(bad)?;
    Ok(Json(share_view(&app).await?))
}

fn active_dir(app: &App) -> Option<PathBuf> {
    install::active(&app.paths).map(|(_, d)| d)
}

async fn engine(State(app): S) -> R {
    let active = install::active(&app.paths).map(|(t, _)| t);
    let s = app.settings.read().unwrap().clone();
    Ok(Json(json!({"installed": install::installed(&app.paths), "active": active,
                   "previous": versions::previous(&app.paths), "running": app.sup.status().engine,
                   "keep": s.engine_keep, "switching": app.switching.load(std::sync::atomic::Ordering::SeqCst),
                   "uv": install::find_uv(&app.paths), "repo": s.engine_repo, "cuda": cuda::ready(&app.paths).is_some()})))
}

/// The folder of the engine whose docs are read: the running one, else the active one.
fn docs_folder(app: &App) -> Result<(String, std::path::PathBuf), ApiError> {
    let tag = app.sup.status().engine.or_else(|| install::active(&app.paths).map(|(t, _)| t));
    let tag = tag.ok_or(ApiError(StatusCode::NOT_FOUND, "no engine installed".into()))?;
    let dir = app.paths.engines().join(&tag);
    if !install::installed(&app.paths).iter().any(|i| i.tag == tag) {
        return Err(ApiError(StatusCode::NOT_FOUND, "no engine installed".into()));
    }
    Ok((tag, dir.join("docs")))
}

/// `GET /m/v1/engine/docs`: the pages of the engine's installed `docs/`: `{tag, stamp, pages[{path, size}]}`. `stamp`
/// changes whenever the pages do, so a reader's copy is current while it is the same.
async fn engine_docs(State(app): S) -> R {
    let (tag, dir) = docs_folder(&app)?;
    let pages = tokio::task::spawn_blocking(move || basalt_common::docs::list(&dir))
        .await
        .map_err(|e| fail(e.to_string()))?
        .map_err(fail)?;
    use sha2::Digest;
    let mut h = sha2::Sha256::new();
    for (p, size, mtime) in &pages {
        h.update(format!("{p}\0{size}\0{mtime}\0"));
    }
    let stamp = hex::encode(h.finalize())[..16].to_string();
    let pages: Vec<Value> = pages.iter().map(|(p, size, _)| json!({"path": p, "size": size})).collect();
    Ok(Json(json!({"tag": tag, "stamp": stamp, "pages": pages})))
}

/// `GET /m/v1/engine/docs/{path}`: one page, `{path, content}`.
async fn engine_doc(State(app): S, axum::extract::Path(path): axum::extract::Path<String>) -> R {
    let (_, dir) = docs_folder(&app)?;
    let p = path.clone();
    let content = tokio::task::spawn_blocking(move || basalt_common::docs::read(&dir, &p))
        .await
        .map_err(|e| fail(e.to_string()))?
        .map_err(|e| ApiError(StatusCode::NOT_FOUND, e))?;
    Ok(Json(json!({"path": path, "content": content})))
}

pub(crate) async fn release_list(app: &App) -> Result<Vec<source::Release>, ApiError> {
    published(app, false).await
}

async fn published(app: &App, refresh: bool) -> Result<Vec<source::Release>, ApiError> {
    app.releases
        .get(refresh, async {
            let repo = app.settings.read().unwrap().engine_repo.clone();
            source::releases(&app.http, crate::runs::GITHUB_API, &repo, &probe().await).await
        })
        .await
        .map_err(|e| match e {
            source::Unread::Limited(_) => ApiError(StatusCode::TOO_MANY_REQUESTS, e.to_string()),
            source::Unread::Failed(reason) => fail(reason),
        })
}

#[derive(Deserialize)]
struct ReleaseQuery {
    #[serde(default)]
    refresh: bool,
}

async fn releases(State(app): S, Query(q): Query<ReleaseQuery>) -> R {
    Ok(Json(json!(published(&app, q.refresh).await?)))
}

#[derive(Deserialize)]
struct Tag {
    tag: String,
}

async fn engine_install(State(app): S, Json(b): Json<Tag>) -> R {
    let rels = release_list(&app).await?;
    let rel = rels.into_iter().find(|r| r.tag == b.tag).ok_or(bad(format!("no release {}", b.tag)))?;
    let asset = rel.pick.ok_or(bad(format!("{} does not fit this machine: {}", b.tag, rel.problems.join("; "))))?;
    let (paths, http, hub, tag) = (app.paths.clone(), app.http.clone(), app.hub.clone(), b.tag.clone());
    let installing = crate::upgrade::Installing::new(app.clone());
    tokio::spawn(async move {
        let _installing = installing;
        if let Err(e) = install::install(paths, http, hub.clone(), tag.clone(), asset).await {
            hub.log("manager", &format!("engine {tag}: {e}"));
            hub.send(json!({"type": "job", "id": format!("engine-{tag}"), "kind": "engine", "tag": tag,
                            "state": "failed", "error": e}));
        }
    });
    Ok(Json(json!({"job": format!("engine-{}", b.tag)})))
}

fn switcher(app: &App) -> Switcher {
    let s = app.settings.read().unwrap();
    Switcher {
        paths: app.paths.clone(),
        sup: app.sup.clone(),
        hub: app.hub.clone(),
        http: app.http.clone(),
        wrapper: s.engine_wrapper.clone(),
        keep: s.engine_keep,
        binding: crate::share::binding(&app.paths, &s),
        health_timeout: switch::HEALTH_TIMEOUT,
    }
}

#[derive(Deserialize)]
struct SwitchBody {
    tag: String,
    #[serde(default)]
    config: ConfigChoice,
}

/// What the current config means to an installed version (the confirm row shows it before a switch).
async fn engine_fit(State(app): S, Query(b): Query<Tag>) -> R {
    if !install::installed(&app.paths).iter().any(|i| i.tag == b.tag) {
        return Ok(Json(json!({"kind": "unknown"})));
    }
    Ok(Json(json!(switcher(&app).fit(&b.tag).map_err(fail)?)))
}

async fn engine_switch(State(app): S, Json(b): Json<SwitchBody>) -> Result<Response, ApiError> {
    start_switch(app, b.tag, b.config).await
}

async fn engine_previous(State(app): S) -> Result<Response, ApiError> {
    let tag = versions::previous(&app.paths).ok_or(bad("there is no previous engine version"))?;
    start_switch(app, tag, ConfigChoice::Ask).await
}

/// Start a switch as a job; refuses at once what would only fail later: a busy switch, an unknown release, or a config
/// the installed target cannot read while the user has not chosen a copy.
async fn start_switch(app: Arc<App>, tag: String, choice: ConfigChoice) -> Result<Response, ApiError> {
    use std::sync::atomic::Ordering;
    let installed = install::installed(&app.paths).iter().any(|i| i.tag == tag);
    let sw = switcher(&app);
    if installed {
        if let (Fit::Unreadable { keys, problems }, ConfigChoice::Ask) = (sw.fit(&tag).map_err(fail)?, choice) {
            return Ok((
                StatusCode::CONFLICT,
                Json(
                    json!({"error": format!("Basalt {tag} cannot read these keys of your config: {}", keys.join(", ")),
                            "keys": keys, "problems": problems}),
                ),
            )
                .into_response());
        }
    }
    let asset = if installed {
        None
    } else {
        let rels = release_list(&app).await?;
        let rel = rels.into_iter().find(|r| r.tag == tag).ok_or(bad(format!("no release {tag}")))?;
        Some(rel.pick.ok_or(bad(format!("{tag} does not fit this machine: {}", rel.problems.join("; "))))?)
    };
    if app.switching.swap(true, Ordering::SeqCst) {
        return Err(ApiError(StatusCode::CONFLICT, "an engine switch is already running".into()));
    }
    let job = format!("switch-{tag}");
    tokio::spawn(async move {
        let _ = sw.switch(&tag, asset, choice).await;
        app.switching.store(false, Ordering::SeqCst);
    });
    Ok(Json(json!({"job": job})).into_response())
}

async fn doctor(State(app): S) -> R {
    let dir = active_dir(&app).ok_or(bad("no engine installed yet"))?;
    let cfg = store(&app).path;
    let m = probe().await;
    let libs = cuda::ready(&app.paths);
    let binding = {
        let s = app.settings.read().unwrap();
        crate::share::binding(&app.paths, &s)
    };
    let d = source::doctor(&dir, cfg.exists().then_some(cfg.as_path()), &m, libs.as_deref(), &binding)
        .await
        .map_err(fail)?;
    Ok(Json(json!(d)))
}

pub(crate) async fn catalog(app: &App) -> Value {
    let repo = app.settings.read().unwrap().engine_repo.clone();
    source::catalog(&app.http, &repo, active_dir(app).as_deref())
        .await
        .unwrap_or_else(|e| json!({"models": [], "error": e}))
}

async fn models_list(State(app): S) -> R {
    let mut cat = catalog(&app).await;
    for m in cat["models"].as_array_mut().into_iter().flatten() {
        if let Some(repo) = m["pack"].as_str().and_then(models::repo_of) {
            m["repo"] = json!(repo);
        }
    }
    let dirs = app.settings.read().unwrap().model_dirs.clone();
    let partials = models::writable_dir(&dirs).map(|d| models::partials(&d.path)).unwrap_or_default();
    let mut local = models::local_found(&dirs, &cat);
    let config = store(&app).path;
    let text = std::fs::read_to_string(&config).unwrap_or_default();
    let configured = models::add_configured(&text, config.parent().unwrap_or(&app.paths.root), &cat, &mut local);
    Ok(Json(json!({
        "dirs": dirs, "local": local, "catalog": cat, "configured":configured,
        "downloading": app.downloads.running(),
        "paused": partials.into_iter().map(|(f, n)| json!({"file": f, "done": n})).collect::<Vec<_>>(),
    })))
}

#[derive(Deserialize)]
struct RepoQ {
    repo: String,
}

async fn model_files(State(app): S, Query(q): Query<RepoQ>) -> R {
    Ok(Json(json!(models::remote_files(&app.http, &q.repo).await.map_err(fail)?)))
}

#[derive(Deserialize)]
struct DownloadReq {
    repo: String,
    file: String,
}

async fn download_start(State(app): S, Json(b): Json<DownloadReq>) -> R {
    let files = models::remote_files(&app.http, &b.repo).await.map_err(fail)?;
    let remote = files.into_iter().find(|f| f.file == b.file).ok_or(bad(format!("{} has no {}", b.repo, b.file)))?;
    let dirs = app.settings.read().unwrap().model_dirs.clone();
    let into = models::writable_dir(&dirs).ok_or(bad("no writable models folder in manager.json"))?.path.clone();
    std::fs::create_dir_all(&into).map_err(|e| fail(e.to_string()))?;
    let free = crate::hw::free_mib_at(&probe().await, &into);
    let id = app.downloads.start(app.http.clone(), app.hub.clone(), b.repo, remote, into, free).map_err(bad)?;
    Ok(Json(json!({"id": id})))
}

async fn download_pause(State(app): S, UrlPath(id): UrlPath<String>) -> R {
    match app.downloads.pause(&id) {
        true => Ok(Json(json!({"paused": id}))),
        false => Err(ApiError(StatusCode::NOT_FOUND, format!("{id} is not downloading"))),
    }
}

#[derive(Deserialize)]
struct FileReq {
    file: String,
}

async fn model_delete(State(app): S, Json(b): Json<FileReq>) -> R {
    let dirs = app.settings.read().unwrap().model_dirs.clone();
    models::delete(&dirs, &b.file, &app.paths.downloaded()).map_err(bad)?;
    Ok(Json(json!({"deleted": b.file})))
}

/// Cancel a paused download: its partial files go, and Get starts it over.
async fn partial_delete(State(app): S, Json(b): Json<FileReq>) -> R {
    let dirs = app.settings.read().unwrap().model_dirs.clone();
    models::discard_partial(&dirs, &b.file).map_err(bad)?;
    Ok(Json(json!({"discarded": b.file})))
}

pub(crate) fn store(app: &App) -> config::Store {
    let paths = &app.paths;
    if let Some((tag, _)) = install::active(paths) {
        return switch::config_for(paths, &tag);
    }
    config::Store::new(paths.config(), paths.config_history())
}

pub(crate) fn schema(app: &App) -> Option<Value> {
    active_dir(app).and_then(|d| source::config_schema(&d))
}

async fn recommend(State(app): S) -> R {
    Ok(Json(json!({"setups": recommend_for(&app, &probe().await).await})))
}

async fn server_status(State(app): S) -> R {
    Ok(Json(json!(app.sup.status())))
}

async fn server_start(State(app): S) -> R {
    start_engine(&app).await.map_err(bad)?;
    Ok(Json(json!(app.sup.status())))
}

/// Start the active engine with the config, after checking it and fetching cuBLAS if it is not there yet.
/// What a start says when the config names no model: there is nothing to serve.
pub(crate) const NO_MODEL: &str = "The server needs a model before it can start. Add one on the Models page.";

/// Whether a config text names a model.
fn has_model(text: &str) -> bool {
    serde_json::from_str::<Value>(&config::strip_comments(text))
        .is_ok_and(|v| v["models"].as_array().is_some_and(|m| m.iter().any(|e| e["model"].is_string())))
}

/// Start the engine; a start that is refused says why in the log too, so the Log tab shows it (the reply alone
/// reaches only whoever asked).
pub(crate) async fn start_engine(app: &App) -> Result<(), String> {
    let r = try_start_engine(app).await;
    if let Err(e) = &r {
        app.hub.log("manager", &format!("the engine did not start: {e}"));
    }
    r
}

async fn try_start_engine(app: &App) -> Result<(), String> {
    let (tag, dir) = install::active(&app.paths).ok_or("no engine installed yet: install one from the Engine page")?;
    let st = switch::config_for(&app.paths, &tag);
    let text = st.read()?;
    if !has_model(&text) {
        return Err(NO_MODEL.into());
    }
    let problems = config::check(&text, schema(app).as_ref(), &st.dir());
    if !problems.is_empty() {
        return Err(format!(
            "the config has problems: {}",
            problems.iter().map(|p| format!("{} {}", p.at, p.message)).collect::<Vec<_>>().join("; ")
        ));
    }
    let (wrapper, binding) = {
        let s = app.settings.read().unwrap();
        (s.engine_wrapper.clone(), crate::share::binding(&app.paths, &s))
    };
    let libs = cuda::ensure_job(&app.http, &app.paths, &app.hub).await?;
    app.sup.start(Launch {
        engine_dir: dir,
        engine_tag: tag,
        config: st.path,
        binding,
        wrapper,
        libs,
        conversation_dir: crate::storage::launch_conversation_dir(&text, &app.paths.root),
    })
}

async fn server_stop(State(app): S) -> R {
    app.sup.stop().await.map_err(bad)?;
    Ok(Json(json!(app.sup.status())))
}

/// End the Manager and its engine for the desktop app on this computer. The reply comes once the engine has stopped;
/// the process exits just after it.
async fn shutdown(State(app): S, ConnectInfo(peer): ConnectInfo<SocketAddr>) -> R {
    if !peer.ip().is_loopback() {
        return Err(ApiError(StatusCode::FORBIDDEN, "only this computer may end the Manager".into()));
    }
    if app.sup.status().pid.is_some() {
        app.sup.stop().await.map_err(bad)?;
    }
    tokio::spawn(async {
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        std::process::exit(0);
    });
    Ok(Json(json!({"stopped": true})))
}

async fn server_control(
    State(app): S,
    UrlPath(op): UrlPath<String>,
    body: Option<Json<Value>>,
) -> Result<Response, ApiError> {
    if !matches!(op.as_str(), "load" | "unload" | "sleep" | "wake") {
        return Err(ApiError(StatusCode::NOT_FOUND, format!("no server operation {op}")));
    }
    let body = body.map(|Json(v)| v).unwrap_or(json!({}));
    let (code, v) = app.sup.control(&format!("/{op}"), body).await.map_err(bad)?;
    Ok((StatusCode::from_u16(code).unwrap_or(StatusCode::BAD_GATEWAY), Json(v)).into_response())
}

/// The engine's latest state frame, as the stream carries it; null while the engine is not running.
async fn state(State(app): S) -> Json<Value> {
    Json(app.hub.last_state().map(|v| v["data"].clone()).unwrap_or(Value::Null))
}

async fn logs(State(app): S) -> R {
    Ok(Json(json!({"lines": app.hub.recent_logs(500)})))
}

async fn stream(State(app): S, ws: WebSocketUpgrade) -> Response {
    ws.on_upgrade(move |socket| relay(app, socket))
}

async fn relay(app: Arc<App>, mut socket: WebSocket) {
    let mut rx = app.hub.subscribe();
    let status = app.sup.status();
    let mut first = vec![
        json!({"type": "server", "state": status.state, "pid":status.pid, "launched_packs":status.launched_packs, "error": status.error}),
        json!({"type": "log", "lines": app.hub.recent_logs(300)}),
    ];
    first.extend(app.hub.last_state());
    for ev in first {
        if socket.send(Message::Text(ev.to_string().into())).await.is_err() {
            return;
        }
    }
    let mut ping = tokio::time::interval(std::time::Duration::from_secs(20));
    loop {
        tokio::select! {
            ev = rx.recv() => match ev {
                Ok(ev) => if socket.send(Message::Text(ev.to_string().into())).await.is_err() { return },
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => return,
            },
            msg = socket.recv() => match msg {
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => return,
                _ => {}
            },
            _ = ping.tick() => if socket.send(Message::Ping(Vec::new().into())).await.is_err() { return },
        }
    }
}

async fn proxy(State(app): S, method: Method, req: Request) -> Response {
    let pq = req.uri().path_and_query().map(|p| p.as_str().to_string()).unwrap_or_default();
    let headers = req.headers().clone();
    app.sup.forward(method, &pq, &headers, req.into_body()).await
}

/// Chat speeds per model and card from Basalt's community runs: the installed engine's docs when there is one,
/// else the newest release's run files, fetched once as data. Empty when neither is reachable: no number then.
pub(crate) async fn speeds(app: &App) -> Arc<Vec<crate::runs::Speed>> {
    let fresh = || {
        app.speeds.lock().unwrap().as_ref().and_then(|(at, v)| {
            (!v.is_empty() || at.elapsed() < std::time::Duration::from_secs(600)).then(|| v.clone())
        })
    };
    if let Some(v) = fresh() {
        return v;
    }
    // one fetch at a time: a request that arrives while the start-up fetch runs waits for it and reads its answer
    let _gate = app.speeds_gate.lock().await;
    if let Some(v) = fresh() {
        return v;
    }
    // the installed engine's own run files when its archive ships them; release archives may not, so then the runs
    // of that engine's tag (or the newest release before one is installed) are fetched as plain data
    let installed = install::active(&app.paths);
    let mut runs = installed
        .as_ref()
        .map(|(_, d)| crate::runs::read_dir(&d.join("docs").join("community").join("runs")))
        .unwrap_or_default();
    if runs.is_empty() {
        // every model the catalog lists, so Models has a speed for each, not only the ones the welcome offers
        let mut slugs: Vec<String> = Vec::new();
        // the catalog and the release list do not depend on each other: ask both at once
        let (cat, newest) = tokio::join!(catalog(app), async {
            match &installed {
                Some((t, _)) => Some(t.clone()),
                None => release_list(app).await.ok().and_then(|l| l.first().map(|r| r.tag.clone())),
            }
        });
        for m in cat["models"].as_array().into_iter().flatten() {
            if let Some(id) = m["id"].as_str().map(str::to_lowercase).filter(|id| !slugs.contains(id)) {
                slugs.push(id);
            }
        }
        match newest {
            Some(tag) => {
                match crate::runs::fetch_kept(app, crate::runs::GITHUB_API, crate::runs::GITHUB_RAW, &tag, &slugs).await
                {
                    Ok(dir) => runs = crate::runs::read_dir(&dir),
                    Err(e) => app.hub.log("manager", &format!("community runs: {e}")),
                }
            }
            None => app.hub.log("manager", "community runs: no engine release to read them from"),
        }
        if runs.is_empty() {
            app.hub.log("manager", "community runs: none found, so no model shows a speed");
        }
    }
    let v = Arc::new(crate::runs::aggregate(&runs));
    *app.speeds.lock().unwrap() = Some((std::time::Instant::now(), v.clone()));
    v
}

/// The setups for this machine, with the speeds the runs give its card. Each is made of its own model's plans, which the
/// rows of the Models list and the version picker share (fit.rs keeps them).
pub(crate) async fn recommend_for(app: &Arc<App>, m: &crate::hw::Machine) -> Vec<crate::recommend::Setup> {
    if active_dir(app).is_none() {
        return Vec::new();
    }
    let catalog = recommend_catalog(app).await;
    let speeds = speeds(app).await;
    let versions = |c: crate::recommend::Candidate| async move { crate::fit::versions_of(app, &c.id).await };
    let plan = |c: crate::recommend::Candidate, file: String, entry: Value| async move {
        crate::fit::plan_catalog(app, &c.id, &file, &entry, crate::fit::Urgency::Sweep).await
    };
    let main = crate::recommend::compatible(&m.gpus).next().map(|g| (g.index, g.name.clone()));
    let gbps = match main {
        Some((index, name)) => tokio::task::spawn_blocking(move || {
            crate::hw::max_memory_clock(index).and_then(|mhz| crate::recommend::card_gbps(&name, mhz))
        })
        .await
        .ok()
        .flatten(),
        None => None,
    };
    crate::recommend::setups(m, &catalog, &speeds, gbps, versions, plan).await
}

/// Catalog model `id`'s setup on `gpus`, from its own versions' plans alone and without its speed; None when it has none
/// or does not start.
pub(crate) async fn setup_for(app: &Arc<App>, gpus: &[crate::hw::Gpu], id: &str) -> Option<crate::recommend::Setup> {
    let catalog = recommend_catalog(app).await;
    let candidate = crate::recommend::candidates(&catalog).into_iter().find(|c| c.id == id)?;
    let versions = crate::fit::versions_of(app, id).await;
    let plan = |c: crate::recommend::Candidate, file: String, entry: Value| async move {
        crate::fit::plan_catalog(app, &c.id, &file, &entry, crate::fit::Urgency::Row).await
    };
    crate::recommend::setup(&candidate, gpus, versions, &[], None, &plan).await.filter(|s| s.fit != "no")
}

/// The catalog the recommendation reads: the installed engine's, or the repository's current one when the engine's has no
/// `recommend` block (an older engine).
pub(crate) async fn recommend_catalog(app: &App) -> Value {
    let cat = catalog(app).await;
    if crate::recommend::has_recommend(&cat) || active_dir(app).is_none() {
        return cat;
    }
    // every row of the Models list reads it: asked for once in a while
    static NEWEST: tokio::sync::Mutex<Option<(std::time::Instant, String, Value)>> =
        tokio::sync::Mutex::const_new(None);
    let repo = app.settings.read().unwrap().engine_repo.clone();
    let mut newest = NEWEST.lock().await;
    if let Some((at, of, v)) = newest.as_ref() {
        if *of == repo && at.elapsed() < std::time::Duration::from_secs(120) {
            return v.clone();
        }
    }
    let v = source::catalog(&app.http, &repo, None).await.unwrap_or(cat);
    *newest = Some((std::time::Instant::now(), repo, v.clone()));
    v
}

/// `GET /m/v1/speeds`: the (conservative) speed of every model with community runs on this machine's main
/// card: the median prose decode speed, rounded down, per model (lower-case id) and quant. A model with fewer is absent.
async fn speeds_route(State(app): S) -> R {
    let gpus = gpus().await;
    let main = crate::recommend::compatible(&gpus).next().or(gpus.first());
    let Some(card) = main.map(|g| crate::runs::card_key(&g.name)) else { return Ok(Json(json!({"speeds": []}))) };
    let out: Vec<Value> = speeds(&app)
        .await
        .iter()
        .filter(|s| s.card == card)
        .map(|s| json!({"model": s.model, "quant": s.quant, "tps": s.tps, "runs": s.runs}))
        .collect();
    Ok(Json(json!({"speeds": out})))
}

#[cfg(test)]
pub(crate) mod tests;

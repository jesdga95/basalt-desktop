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

pub const PROTOCOL: u32 = 1;

pub struct App {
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
    let owner_only = path == "/m/v1/pair/direct";
    let ok = open || app.devices.is_owner(token) || (!owner_only && app.devices.check(token));
    if !ok {
        return ApiError(StatusCode::UNAUTHORIZED, "missing or unknown device token: pair this device first".into())
            .into_response();
    }
    // once a removal starts, nothing may start the engine or write the data folder again
    if app.removal.started() && !path.starts_with("/m/v1/remove") && path != "/m/v1/hello" {
        return ApiError(StatusCode::CONFLICT, "Basalt is being removed from this machine".into()).into_response();
    }
    next.run(req).await
}

pub fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/m/v1/hello", get(hello))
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
            source::releases(&app.http, &repo, &probe().await).await
        })
        .await
        .map_err(fail)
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
    tokio::spawn(async move {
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
    let d = source::doctor(&dir, cfg.exists().then_some(cfg.as_path()), &m, libs.as_deref()).await.map_err(fail)?;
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

async fn config_get(State(app): S) -> R {
    let st = store(&app);
    let text = st.read().map_err(fail)?;
    let problems = config::check(&text, schema(&app).as_ref(), &st.dir());
    Ok(Json(json!({"path": st.path, "text": text, "valid": problems.is_empty(), "problems": problems,
                   "schema": schema(&app).is_some()})))
}

#[derive(Deserialize)]
struct Text {
    text: String,
}

async fn config_check(State(app): S, Json(b): Json<Text>) -> R {
    let st = store(&app);
    let problems = config::check(&b.text, schema(&app).as_ref(), &st.dir());
    let diff = config::diff(&st.read().map_err(fail)?, &b.text);
    Ok(Json(json!({"valid": problems.is_empty(), "problems": problems, "diff": diff})))
}

async fn config_put(State(app): S, Json(b): Json<Text>) -> Result<Json<Value>, Response> {
    match store(&app).write(&b.text, schema(&app).as_ref()) {
        Ok(kept) => {
            app.hub.send(json!({"type": "config", "kept": kept}));
            Ok(Json(json!({"kept": kept})))
        }
        Err(problems) => Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({"error": "the config has problems", "problems": problems})),
        )
            .into_response()),
    }
}

async fn config_history(State(app): S) -> R {
    Ok(Json(json!(store(&app).history())))
}

async fn config_version(State(app): S, UrlPath(id): UrlPath<String>) -> R {
    let st = store(&app);
    let text = st.version(&id).map_err(|e| ApiError(StatusCode::NOT_FOUND, e))?;
    let diff = config::diff(&st.read().map_err(fail)?, &text);
    Ok(Json(json!({"id": id, "text": text, "diff": diff})))
}

#[derive(Deserialize)]
struct Id {
    id: String,
}

async fn config_rollback(State(app): S, Json(b): Json<Id>) -> Result<Json<Value>, Response> {
    match store(&app).rollback(&b.id, schema(&app).as_ref()) {
        Ok(kept) => {
            app.hub.send(json!({"type": "config", "kept": kept}));
            Ok(Json(json!({"restored": b.id, "kept": kept})))
        }
        Err(problems) => Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({"error": "that version has problems now", "problems": problems})),
        )
            .into_response()),
    }
}

#[derive(Deserialize)]
struct Propose {
    /// The pack's full path on this machine.
    path: String,
    setup: usize,
    alias: String,
}

async fn config_propose(State(app): S, Json(b): Json<Propose>) -> R {
    let setups = recommend_for(&app, &probe().await).await;
    let setup = setups.get(b.setup).ok_or(bad(format!("no setup {}", b.setup)))?;
    let st = store(&app);
    let current = st.read().map_err(fail)?;
    let value: Value = serde_json::from_str(&config::strip_comments(&current)).unwrap_or(json!({}));
    let text = serde_json::to_string_pretty(&crate::recommend::apply(&value, setup, &b.path, &b.alias))
        .map_err(|e| fail(e.to_string()))?
        + "\n";
    let problems = config::check(&text, schema(&app).as_ref(), &st.dir());
    Ok(Json(
        json!({"text": text, "diff": config::diff(&current, &text), "valid": problems.is_empty(), "problems": problems}),
    ))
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

pub(crate) async fn start_engine(app: &App) -> Result<(), String> {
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
        let mut slugs: Vec<String> = crate::recommend::model_ids().iter().map(|m| m.to_lowercase()).collect();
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
        let repo = app.settings.read().unwrap().engine_repo.clone();
        let root = app.paths.root.join("community-runs");
        match newest {
            Some(tag) => {
                match crate::runs::fetch(
                    &app.http,
                    crate::runs::GITHUB_API,
                    crate::runs::GITHUB_RAW,
                    &repo,
                    &tag,
                    &root,
                    &slugs,
                )
                .await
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

/// The setups for this machine, with the speeds the runs give its card.
pub(crate) async fn recommend_for(app: &App, m: &crate::hw::Machine) -> Vec<crate::recommend::Setup> {
    crate::recommend::setups(m, &speeds(app).await)
}

/// `GET /m/v1/speeds`: the (conservative) speed of every model with at least three community runs on this machine's main
/// card: the median prose decode speed, rounded down, per model (lower-case id) and quant. A model with fewer is absent.
async fn speeds_route(State(app): S) -> R {
    let m = probe().await;
    let main = m.gpus.iter().find(|g| g.sm == "12.0" || g.sm == "12.1").or(m.gpus.first());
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
pub(crate) mod tests {
    use super::*;

    #[test]
    fn source_addresses() {
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        assert!(source_allowed(ip("127.0.0.1"), false));
        assert!(source_allowed(ip("::1"), false));
        assert!(!source_allowed(ip("192.168.1.5"), false));
        for a in [
            "192.168.1.5",
            "10.0.0.2",
            "172.16.4.4",
            "169.254.1.1",
            "100.100.1.1",
            "fd00::1",
            "fe80::1",
            "::ffff:192.168.1.5",
        ] {
            assert!(source_allowed(ip(a), true), "{a}");
        }
        for a in ["8.8.8.8", "100.200.1.1", "2001:db8::1", "::ffff:8.8.8.8"] {
            assert!(!source_allowed(ip(a), true), "{a}");
        }
    }

    /// A Manager on a loopback port with one paired device; returns its URL, the owner token and the device token.
    pub(crate) async fn serve_for_test(dir: &std::path::Path) -> (String, String, String) {
        basalt_common::fetch::install_tls_provider();
        let paths = Paths::new(dir.to_path_buf());
        let devices = Devices::load(&paths, "owner-secret".into()).unwrap();
        let (device, _) = devices.add("laptop").unwrap();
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
            switching: Default::default(),
            releases: Default::default(),
            setup: Default::default(),
            speeds: Default::default(),
            speeds_gate: Default::default(),
            hardware: Default::default(),
            removal: Default::default(),
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let router = router(app).into_make_service_with_connect_info::<SocketAddr>();
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        (url, "owner-secret".into(), device)
    }

    #[tokio::test]
    async fn picking_a_folder_preserves_existing_files() {
        let dir = tempfile::tempdir().unwrap();
        let (url, owner, _) = serve_for_test(dir.path()).await;
        let file = dir.path().join(".basalt-write-check");
        std::fs::write(&file, "keep").unwrap();
        let r = basalt_common::fetch::client()
            .patch(format!("{url}/m/v1/settings"))
            .bearer_auth(owner)
            .json(&json!({"model_dir": dir.path()}))
            .send()
            .await
            .unwrap();
        assert!(r.status().is_success());
        assert_eq!(std::fs::read(file).unwrap(), b"keep");
    }

    #[test]
    fn a_config_names_a_model_only_with_a_model_file() {
        assert!(!has_model(""));
        assert!(!has_model("{\"version\": 2, \"models\": []}"));
        assert!(!has_model("{\"models\": [{\"alias\": \"a\"}]}"));
        assert!(has_model("// c\n{\"models\": [{\"alias\": \"a\", \"model\": \"/m/a.basalt\"}]}"));
    }

    #[tokio::test]
    async fn editing_an_active_version_copy_leaves_the_shared_config_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path().to_owned());
        let tag = "v9.0.1";
        let bin = source::engine_binary(&paths.engines().join(tag));
        std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
        std::fs::write(&bin, b"test").unwrap();
        install::activate(&paths, tag).unwrap();
        std::fs::write(paths.config(), "{}").unwrap();
        let copy = paths.version_config(tag);
        std::fs::write(&copy, r#"{"version":1}"#).unwrap();
        let (url, owner, _) = serve_for_test(dir.path()).await;
        let http = basalt_common::fetch::client();
        let url = format!("{url}/m/v1/config");
        let current: Value = http.get(&url).bearer_auth(&owner).send().await.unwrap().json().await.unwrap();
        assert_eq!(current["path"], json!(copy));
        let text = r#"{"version":2,"models":[]}"#;
        let r = http.put(url).bearer_auth(owner).json(&json!({"text":text})).send().await.unwrap();
        assert!(r.status().is_success());
        assert_eq!(std::fs::read_to_string(copy).unwrap().trim(), text);
        assert_eq!(std::fs::read_to_string(paths.config()).unwrap(), "{}");
    }

    #[tokio::test]
    async fn starting_with_no_model_in_the_config_says_a_model_is_needed() {
        let dir = tempfile::tempdir().unwrap();
        let (url, owner, _) = serve_for_test(dir.path()).await;
        let paths = Paths::new(dir.path().to_path_buf());
        let eng = paths.engines().join("v0.7.4");
        let bin = crate::engine::source::engine_binary(&eng);
        std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
        std::fs::write(&bin, "x").unwrap();
        crate::engine::install::activate(&paths, "v0.7.4").unwrap();
        let c = basalt_common::fetch::client();
        // no config file, then a config with no model
        for text in [None, Some("{\"version\": 2, \"models\": []}\n")] {
            if let Some(t) = text {
                std::fs::write(paths.config(), t).unwrap();
            }
            let r = c.post(format!("{url}/m/v1/server/start")).bearer_auth(&owner).send().await.unwrap();
            assert!(r.status().is_client_error());
            let v: Value = r.json().await.unwrap();
            assert_eq!(v["error"], NO_MODEL);
        }
    }

    #[tokio::test]
    async fn the_engines_docs_are_listed_and_served_as_plain_pages() {
        let dir = tempfile::tempdir().unwrap();
        let (url, owner, _) = serve_for_test(dir.path()).await;
        let c = basalt_common::fetch::client();
        let get = |path: &str| c.get(format!("{url}/m/v1/engine/docs{path}")).bearer_auth(&owner).send();
        // no engine installed
        assert_eq!(get("").await.unwrap().status(), 404);
        // an installed engine with a docs folder, and a file outside it
        let paths = Paths::new(dir.path().to_path_buf());
        let eng = paths.engines().join("v0.7.4-dev");
        let bin = crate::engine::source::engine_binary(&eng);
        std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
        std::fs::write(&bin, "x").unwrap();
        crate::engine::install::activate(&paths, "v0.7.4-dev").unwrap();
        std::fs::create_dir_all(eng.join("docs/configuration")).unwrap();
        std::fs::write(eng.join("docs/configuration/kv.md"), "# KV\n\nint8\n").unwrap();
        std::fs::write(eng.join("docs/schema.json"), "{}").unwrap();
        std::fs::write(eng.join("secret.md"), "no").unwrap();

        let list: Value = get("").await.unwrap().json().await.unwrap();
        assert_eq!(list["tag"], "v0.7.4-dev");
        assert_eq!(list["pages"], json!([{"path": "configuration/kv.md", "size": 11}]));
        let stamp = list["stamp"].clone();
        let page: Value = get("/configuration/kv.md").await.unwrap().json().await.unwrap();
        assert_eq!(page, json!({"path": "configuration/kv.md", "content": "# KV\n\nint8\n"}));
        for no in ["/..%2Fsecret.md", "/%2e%2e/secret.md", "/schema.json", "/missing.md", "/community/x.md"] {
            assert!(get(no).await.unwrap().status().is_client_error(), "{no}");
        }
        // an edited page changes the stamp
        std::fs::write(eng.join("docs/configuration/kv.md"), "# KV\n\nint8, fp8\n").unwrap();
        let again: Value = get("").await.unwrap().json().await.unwrap();
        assert_ne!(again["stamp"], stamp);
        // a page over the cap fails the listing instead of being cut
        std::fs::write(eng.join("docs/big.md"), vec![b'x'; basalt_common::docs::MAX_FILE as usize + 1]).unwrap();
        assert_eq!(get("").await.unwrap().status(), 500);
        assert!(get("/big.md").await.unwrap().status().is_client_error());
        // docs need the same token as every other read
        let r = c.get(format!("{url}/m/v1/engine/docs")).send().await.unwrap();
        assert_eq!(r.status(), 401);
    }

    #[tokio::test]
    async fn a_paired_device_reads_and_replaces_the_api_key() {
        let dir = tempfile::tempdir().unwrap();
        let (url, owner, device) = serve_for_test(dir.path()).await;
        let c = basalt_common::fetch::client();
        let get = |token: &str| c.get(format!("{url}/m/v1/share")).bearer_auth(token.to_string()).send();

        let from_owner: Value = get(&owner).await.unwrap().json().await.unwrap();
        let from_device: Value = get(&device).await.unwrap().json().await.unwrap();
        let key = from_device["key"].as_str().unwrap().to_string();
        assert!(!key.is_empty());
        assert_eq!(from_owner["key"], from_device["key"]);

        let r = c.post(format!("{url}/m/v1/share/key")).bearer_auth(&device).send().await.unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let new: Value = r.json().await.unwrap();
        assert_ne!(new["key"].as_str().unwrap(), key);
        let again: Value = get(&device).await.unwrap().json().await.unwrap();
        assert_eq!(again["key"], new["key"]);

        assert_eq!(get("not-a-token").await.unwrap().status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn pairing_directly_stays_owner_only() {
        let dir = tempfile::tempdir().unwrap();
        let (url, owner, device) = serve_for_test(dir.path()).await;
        let c = basalt_common::fetch::client();
        let direct = |token: &str| {
            c.post(format!("{url}/m/v1/pair/direct")).bearer_auth(token.to_string()).json(&json!({"name": "x"})).send()
        };
        assert_eq!(direct(&device).await.unwrap().status(), StatusCode::UNAUTHORIZED);
        assert_eq!(direct(&owner).await.unwrap().status(), StatusCode::OK);
    }
}

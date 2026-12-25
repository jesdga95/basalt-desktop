//! The agent's HTTP surface for the app, under /a/v1: chats, sending a question, stopping, approvals, and the event
//! stream. Plain HTTP on loopback, with the bearer token the agent wrote to its data folder.
use std::convert::Infallible;
use std::sync::Arc;

use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Path, Query, Request, State};
use axum::http::StatusCode;
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::{Stream, StreamExt};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio_stream::wrappers::BroadcastStream;

use basalt_common::attach::{ENGINE_BODY_MAX, SEND_BODY_MAX};

use crate::agents::{self, Agent};
use crate::app::{App, Sess};
use crate::chats::{self, Record};
use crate::model::Endpoint;
use crate::runloop::{run, Ctx, Decision, Model, Outcome};
use crate::turns::Turns;

type S = State<Arc<App>>;
type R = Result<Json<Value>, Bad>;

pub struct Bad(pub StatusCode, pub String);

impl IntoResponse for Bad {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error": self.1}))).into_response()
    }
}

impl From<String> for Bad {
    fn from(s: String) -> Self {
        Bad(StatusCode::BAD_REQUEST, s)
    }
}

async fn guard(State(app): S, req: Request, next: Next) -> Response {
    let ok = req
        .headers()
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .is_some_and(|t| {
            t.len() == app.token.len() && t.bytes().zip(app.token.bytes()).fold(0, |a, (x, y)| a | (x ^ y)) == 0
        });
    if ok {
        next.run(req).await
    } else {
        Bad(StatusCode::UNAUTHORIZED, "missing or wrong agent token".into()).into_response()
    }
}

/// A body past a route's limit is refused by axum as plain text; the app gets the same JSON `{error}` as for any refusal.
/// The rest of the body is read first: Windows drops a connection closed with unread data, and the answer with it.
async fn plain_too_large(req: Request, next: Next) -> Response {
    let (parts, body) = req.into_parts();
    let body = Arc::new(tokio::sync::Mutex::new(body.into_data_stream()));
    let read = futures_util::stream::unfold(body.clone(), |b| async move {
        let chunk = b.lock().await.next().await;
        chunk.map(|c| (c, b))
    });
    let r = next.run(Request::from_parts(parts, Body::from_stream(read))).await;
    let json = r.headers().get("content-type").and_then(|v| v.to_str().ok()).is_some_and(|t| t.contains("json"));
    if r.status() == StatusCode::PAYLOAD_TOO_LARGE && !json {
        let mut rest = body.lock().await;
        while let Some(Ok(_)) = rest.next().await {}
        return Bad(StatusCode::PAYLOAD_TOO_LARGE, basalt_common::attach::too_much().into()).into_response();
    }
    r
}

/// The bodies that carry attachments or turns take what the app allows (the files of a question as base64, a whole
/// chat for a new one); every other route keeps axum's default. The token guard runs before any body is read.
pub fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/a/v1/hello", get(hello))
        .route("/a/v1/events", get(events))
        .route("/a/v1/chats", get(list).merge(post(create).layer(DefaultBodyLimit::max(ENGINE_BODY_MAX))))
        .route("/a/v1/chats/{id}", get(open).delete(remove).patch(change))
        .route("/a/v1/chats/{id}/send", post(send).layer(DefaultBodyLimit::max(SEND_BODY_MAX)))
        .route("/a/v1/salty/suggest", post(suggest))
        .route("/a/v1/chats/{id}/stop", post(stop))
        .route("/a/v1/chats/{id}/answer_now", post(answer_now))
        .route("/a/v1/chats/{id}/decide", post(decide))
        .route("/a/v1/chats/{id}/title", post(title))
        .route("/a/v1/settings", get(settings).patch(change_settings))
        .merge(crate::folders::routes())
        .merge(crate::browse::routes())
        .layer(middleware::from_fn_with_state(app.clone(), guard))
        .layer(middleware::from_fn(plain_too_large))
        .with_state(app)
}

async fn settings(State(app): S) -> R {
    Ok(Json(json!(app.settings.get())))
}

/// Change some of the agent's settings (a JSON object with the fields to change); answers all of them.
async fn change_settings(State(app): S, Json(b): Json<Value>) -> R {
    Ok(Json(json!(app.settings.patch(&b)?)))
}

async fn hello() -> Json<Value> {
    Json(
        json!({"product": "basalt-agent", "version": env!("CARGO_PKG_VERSION"), "os": std::env::consts::OS, "arch": std::env::consts::ARCH, "compact_at": crate::runloop::COMPACT_AT, "summarize_at": crate::compact::SUMMARIZE_AT}),
    )
}

async fn events(State(app): S) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let rx = app.events.subscribe();
    // A reader that fell behind lost events: it is told so and reads again what it shows.
    let s = BroadcastStream::new(rx).map(|m| {
        let v = m.unwrap_or_else(|_| json!({"type": "resync"}));
        Ok(Event::default().data(v.to_string()))
    });
    Sse::new(s).keep_alive(KeepAlive::default())
}

#[derive(Deserialize)]
struct ListQ {
    q: Option<String>,
}

async fn list(State(app): S, Query(q): Query<ListQ>) -> R {
    Ok(Json(match q.q {
        Some(q) => json!({"chats": app.chats.search(&q, 30)}),
        None => json!({"chats": listed(&app)}),
    }))
}

/// The saved chats, each open one with whether a reply runs in it and the number of its last event (as in `view`).
fn listed(app: &App) -> Vec<Value> {
    app.chats
        .list()
        .into_iter()
        .map(|c| {
            let mut v = json!(c);
            if let Some(s) = app.session(&c.id) {
                let (streaming, seq) = s.turns.observe(|_| s.running.lock().unwrap().is_some());
                v["streaming"] = json!(streaming);
                v["seq"] = json!(seq);
            }
            v
        })
        .collect()
}

/// The folder as a chat keeps it: opened (again) by path, so its id is the one this agent knows now.
fn folder_of(app: &App, f: &Value) -> Result<Value, String> {
    if f.is_null() {
        return Ok(Value::Null);
    }
    let p = f["path"].as_str().ok_or("the folder has no path")?;
    let o = app.work.add(p)?;
    app.emit(json!({"type": "folders"}));
    Ok(json!({"id": o.id, "name": o.name, "path": o.path}))
}

/// The chat as the app reads it. `seq` is the number of the last event this state includes: the app applies the events
/// numbered above it and no others, so a reply that ends or a patch that lands while it reads is neither lost nor
/// counted twice.
fn view(app: &App, s: &Sess) -> Value {
    let ((turns, streaming), seq) = s.turns.observe(|t| (t.to_vec(), s.running.lock().unwrap().is_some()));
    json!({"id": s.id, "title": *s.title.lock().unwrap(), "named": *s.named.lock().unwrap(), "folder": *s.folder.lock().unwrap(),
           "turns": turns, "streaming": streaming, "seq": seq, "ephemeral": s.ephemeral, "name": app.name})
}

fn register(app: &App, id: String, rec: Record, ephemeral: bool) -> Arc<Sess> {
    let s = Arc::new(Sess {
        turns: Turns::new(rec.turns, Some((app.events.clone(), id.clone()))),
        id: id.clone(),
        folder: rec.folder.into(),
        title: rec.title.into(),
        named: rec.named.into(),
        ephemeral,
        running: None.into(),
    });
    app.sessions.lock().unwrap().insert(id, s.clone());
    s
}

/// The conversation `id`: the open one, else the saved one.
fn session(app: &App, id: &str) -> Result<Arc<Sess>, Bad> {
    let _guard = app.chat_io.lock().unwrap();
    if let Some(s) = app.session(id) {
        return Ok(s);
    }
    let mut rec = app.chats.get(id).map_err(|e| Bad(StatusCode::NOT_FOUND, e))?;
    rec.folder = folder_of(app, &rec.folder).unwrap_or(rec.folder);
    Ok(register(app, id.to_string(), rec, false))
}

#[derive(Deserialize, Default)]
struct New {
    #[serde(default)]
    title: String,
    #[serde(default)]
    folder: Value,
    #[serde(default)]
    turns: Vec<Value>,
    /// Not saved: Salty's conversation.
    #[serde(default)]
    ephemeral: bool,
}

async fn create(State(app): S, Json(b): Json<New>) -> R {
    let folder = folder_of(&app, &b.folder)?;
    let id = if b.ephemeral { format!("e_{}", &basalt_common::util::random_token()[..16]) } else { chats::new_id() };
    let named = !b.title.is_empty();
    let title = if named { b.title.clone() } else { chats::title_of(&b.turns) };
    let s = register(&app, id, Record { title, folder, turns: b.turns, named, ..Record::default() }, b.ephemeral);
    if !b.ephemeral && !s.turns.snapshot().is_empty() {
        app.save(&s)?;
    }
    Ok(Json(view(&app, &s)))
}

async fn open(State(app): S, Path(id): Path<String>) -> R {
    let s = session(&app, &id)?;
    Ok(Json(view(&app, &s)))
}

#[derive(Deserialize)]
struct Change {
    /// The chat's project folder, opened by path.
    #[serde(default)]
    folder: Option<Value>,
    /// A title the user gave it; the model no longer names it.
    #[serde(default)]
    title: Option<String>,
}

/// Give a chat its project folder (a chat that had none opens one from the files panel), or rename it.
async fn change(State(app): S, Path(id): Path<String>, Json(b): Json<Change>) -> R {
    let s = session(&app, &id)?;
    if let Some(f) = &b.folder {
        *s.folder.lock().unwrap() = folder_of(&app, f)?;
    }
    if let Some(t) = b.title.map(|t| t.trim().to_string()).filter(|t| !t.is_empty()) {
        *s.title.lock().unwrap() = t.clone();
        *s.named.lock().unwrap() = true;
        app.emit(json!({"type": "title", "chat": s.id, "title": t}));
    }
    if !s.ephemeral && !s.turns.snapshot().is_empty() {
        app.save(&s)?;
    }
    Ok(Json(view_head(&app, &s)))
}

async fn remove(State(app): S, Path(id): Path<String>) -> R {
    let _registration = app.replies.lock().unwrap();
    let _guard = app.chat_io.lock().unwrap();
    if let Some(s) = app.sessions.lock().unwrap().remove(&id) {
        if let Some(c) = s.running.lock().unwrap().as_ref() {
            c.stop();
        }
    }
    app.chats.remove(&id).or_else(|e| if id.starts_with("e_") { Ok(()) } else { Err(e) })?;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct Send {
    #[serde(default)]
    text: String,
    #[serde(default)]
    files: Vec<Value>,
    /// "work" in the chat's folder, "salty", or "none" for plain chat.
    #[serde(default)]
    agent: String,
    /// How long the model thinks; absent leaves the template's default.
    think: Option<crate::runloop::Think>,
    /// Drop this turn and everything after it first (edit and regenerate).
    from: Option<usize>,
    /// The machine that runs the model, and the model. Salty reads this machine's state and docs.
    endpoint: Option<Endpoint>,
    #[serde(default)]
    model: String,
    #[serde(default)]
    max_context: u64,
    /// The model's row lists image input: the coding agent gets view_image.
    #[serde(default)]
    vision: bool,
    #[serde(default)]
    tz_min: i32,
    /// "auto": edits and commands run without asking; anything else, they wait for the user.
    #[serde(default)]
    mode: String,
}

/// Answer now: the engine closes the running reply's thinking and goes on to its answer (`POST /v1/answer_now`).
async fn answer_now(State(app): S, Path(id): Path<String>) -> R {
    let s = session(&app, &id)?;
    let ctx = s
        .running
        .lock()
        .unwrap()
        .clone()
        .ok_or_else(|| Bad(StatusCode::CONFLICT, "no reply is running in this chat".into()))?;
    let rid = ctx
        .request
        .lock()
        .unwrap()
        .clone()
        .ok_or_else(|| Bad(StatusCode::CONFLICT, "the reply has not started yet".into()))?;
    let ep = &ctx.model.ep;
    let r = app
        .clients
        .get(ep)?
        .post(ep.url("/v1/answer_now"))
        .bearer_auth(&ep.token)
        .json(&json!({"request_id": rid}))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    let (code, text) = (r.status(), r.text().await.unwrap_or_default());
    if !code.is_success() {
        return Err(Bad(StatusCode::CONFLICT, crate::model::error_text(code.as_u16(), &text)));
    }
    Ok(Json(json!({"ok": true})))
}

/// What the pictures of these turns weigh as sent: a question's attached images, and what the model looked at.
pub fn pictures(turns: &[Value]) -> usize {
    let one = |v: &Value| v["image"].as_str().map_or(0, str::len);
    turns
        .iter()
        .map(|t| {
            let files: usize = t["files"].as_array().map_or(0, |f| f.iter().map(one).sum());
            files + if t["compacted"] == true { 0 } else { one(t) }
        })
        .sum()
}

async fn send(State(app): S, Path(id): Path<String>, Json(b): Json<Send>) -> R {
    let mut registration = app.replies.lock().unwrap();
    let replies =
        registration.as_mut().ok_or_else(|| Bad(StatusCode::SERVICE_UNAVAILABLE, "Agent is closing".into()))?;
    while replies.try_join_next().is_some() {}
    let s = session(&app, &id)?;
    if s.running.lock().unwrap().is_some() {
        return Err(Bad(StatusCode::CONFLICT, "a reply is already running in this chat".into()));
    }
    let kept = s.turns.read(|t| pictures(&t[..b.from.unwrap_or(t.len()).min(t.len())]));
    if kept + pictures(&[json!({"files": b.files})]) > app.pictures_max.load(std::sync::atomic::Ordering::Relaxed) {
        return Err(Bad(
            StatusCode::PAYLOAD_TOO_LARGE,
            "This chat holds too many pictures to send together. Start a new chat for this question.".into(),
        ));
    }
    if let Some(n) = b.from {
        s.turns.truncate(n);
    }
    let mut q = json!({"role": "user", "content": b.text});
    if !b.files.is_empty() {
        q["files"] = json!(b.files);
    }
    s.turns.push(q);
    s.turns.flush();
    app.save(&s)?;
    let salty = b.agent == "salty";
    let settings = app.settings.get();
    // Salty answers with the server's model too, through the same endpoint as the chat, with his own prompt and tools
    let ep = b.endpoint.clone().ok_or_else(|| "no machine to ask: pair one first".to_string())?;
    let folder = if b.agent == "work" { Some(folder_of(&app, &s.folder.lock().unwrap().clone())?) } else { None };
    let agent: Option<Agent> = match (b.agent.as_str(), folder) {
        ("salty", _) => Some(agents::salty()),
        ("work", Some(f)) if !f.is_null() => Some(agents::work(
            &app.work.folder(f["id"].as_str().unwrap_or(""))?,
            &app.name,
            b.mode == "auto",
            b.vision,
            &settings,
        )),
        _ => None,
    };
    let model = Model {
        ep: ep.clone(),
        name: b.model.clone(),
        think: if salty { None } else { b.think.clone() },
        max_context: b.max_context,
        tz_min: b.tz_min,
        auto: b.mode == "auto",
    };
    let ctx = Ctx::new(app.clone(), model, settings);
    s.turns.status(true, false, || *s.running.lock().unwrap() = Some(ctx.clone()));
    let (a, s2) = (app.clone(), s.clone());
    replies.spawn(async move {
        let started = std::time::Instant::now();
        let out = run(&ctx, &s2.turns, agent.as_ref(), true).await;
        // how long the question took, tool rounds included, on its last turn ("Worked for 9 s")
        if let Some(last) = s2.turns.read(|t| t.len().checked_sub(1)) {
            s2.turns.edit(last, |t| t["took"] = json!(started.elapsed().as_secs_f64()));
        }
        s2.turns.flush();
        let _ = a.save(&s2);
        let stopped = out == Outcome::Stopped && ctx.cancel.is_cancelled();
        s2.turns.status(false, stopped, || *s2.running.lock().unwrap() = None);
        if out == Outcome::Done || out == Outcome::Capped {
            tokio::spawn(async move { name_chat(&a, &s2, &ep, &b.model).await });
        }
    });
    Ok(Json(view_head(&app, &s)))
}

fn view_head(app: &App, s: &Sess) -> Value {
    let mut v = view(app, s);
    v.as_object_mut().map(|o| o.remove("turns"));
    v
}

/// Once the first reply is in, the loaded model writes a short title; the first question stays the title when no
/// model answers.
async fn name_chat(app: &Arc<App>, s: &Arc<Sess>, ep: &Endpoint, model: &str) {
    if s.ephemeral || *s.named.lock().unwrap() {
        return;
    }
    let turns = s.turns.snapshot();
    if !turns.iter().any(|t| t["role"] == "assistant" && t["content"].as_str().is_some_and(|c| !c.is_empty())) {
        return;
    }
    *s.named.lock().unwrap() = true;
    if let Some(t) = crate::title::short_title(&app.clients, ep, model, &turns).await {
        *s.title.lock().unwrap() = t.clone();
        let _ = app.save(s);
        app.emit(json!({"type": "title", "chat": s.id, "title": t}));
    } else {
        let _ = app.save(s);
    }
}

#[derive(Deserialize)]
struct Titling {
    endpoint: Endpoint,
    model: String,
}

async fn title(State(app): S, Path(id): Path<String>, Json(b): Json<Titling>) -> R {
    let s = session(&app, &id)?;
    let a = app.clone();
    tokio::spawn(async move { name_chat(&a, &s, &b.endpoint, &b.model).await });
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct Suggesting {
    endpoint: Endpoint,
}

/// Salty's two greeting suggestions, picked from the same live state his answers read (no model call).
async fn suggest(State(app): S, Json(b): Json<Suggesting>) -> R {
    let (src, doctor) = tokio::join!(
        crate::salty::gather(&app, &b.endpoint),
        crate::model::request(&app.clients, &b.endpoint, reqwest::Method::GET, "/m/v1/engine/doctor", None)
    );
    Ok(Json(json!({"suggestions": crate::salty::suggest(&src, &doctor.unwrap_or(Value::Null))})))
}

async fn stop(State(app): S, Path(id): Path<String>) -> R {
    if let Some(c) = session(&app, &id)?.running.lock().unwrap().as_ref() {
        c.stop();
    }
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct Decide {
    id: String,
    approve: bool,
    /// Allow always, for a command: the prefix that runs without asking from now on (it must start the command).
    #[serde(default)]
    prefix: Option<String>,
    #[serde(default)]
    reason: String,
}

async fn decide(State(app): S, Path(id): Path<String>, Json(b): Json<Decide>) -> R {
    let s = session(&app, &id)?;
    let c = s.running.lock().unwrap().clone();
    let prefix = match b.prefix.as_deref() {
        Some(p) if b.approve => Some(app.work.check_prefix(&b.id, p)?),
        _ => None,
    };
    let known = c.is_some_and(|c| c.decide(&b.id, Decision { yes: b.approve, prefix, reason: b.reason }));
    if !known {
        return Err(format!("no waiting action {}", b.id).into());
    }
    Ok(Json(json!({"ok": true})))
}

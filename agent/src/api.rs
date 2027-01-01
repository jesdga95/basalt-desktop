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
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use futures_util::{Stream, StreamExt};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio_stream::wrappers::BroadcastStream;

use basalt_common::attach::{ENGINE_BODY_MAX, SEND_BODY_MAX};

use crate::agents::{self, Agent};
use crate::app::{App, Sess};
use crate::chats::{self, Record};
use crate::interrupted::Keeper;
use crate::jobs::{Act, Jobs};
use crate::model::Endpoint;
use crate::projects;
use crate::queue::{self, Queue, Waiting};
use crate::runloop::{run, unsaved, Ctx, Decision, Mode, Model, Outcome};
use crate::turns::{End, Turns};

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
        .route("/a/v1/chats/{id}/queue/{message}", patch(change_queued).delete(remove_queued))
        .route("/a/v1/chats/{id}/draft", get(draft).put(keep_draft).layer(DefaultBodyLimit::max(SEND_BODY_MAX)))
        .route("/a/v1/salty/suggest", post(suggest))
        .route("/a/v1/chats/{id}/stop", post(stop))
        .route("/a/v1/chats/{id}/jobs", post(act_on_job))
        .route("/a/v1/chats/{id}/output/{name}", get(output))
        .route("/a/v1/chats/{id}/answer_now", post(answer_now))
        .route("/a/v1/chats/{id}/decide", post(decide))
        .route("/a/v1/chats/{id}/browser/{browser}", post(browser_preview))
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
        json!({"product": "basalt-agent", "version": env!("CARGO_PKG_VERSION"), "os": std::env::consts::OS, "arch": std::env::consts::ARCH, "compact_at": crate::room::SHORTEN_AT, "summarize_at": crate::compact::SUMMARIZE_AT}),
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

/// The saved chats, each with the project it belongs to. An open one says whether a reply runs in it, whether that
/// reply waits for an approval, and the number of its last event (as in `view`).
fn listed(app: &App) -> Vec<Value> {
    let mut places = app.work.places();
    app.chats
        .list()
        .into_iter()
        .map(|mut c| {
            c.folder = projects::placed(&mut places, c.folder);
            let mut v = json!(c);
            if let Some(s) = app.session(&c.id) {
                let ((streaming, waiting, due), seq) = s.turns.observe(|t| {
                    let live = s.running.lock().unwrap().is_some();
                    let due = s.turns.queued(|q| q.due(crate::turns::busy(t, live)).map(str::to_string));
                    (live, crate::turns::waiting(t, live), due)
                });
                v["due"] = json!(due);
                v["streaming"] = json!(streaming);
                v["waiting"] = json!(waiting);
                v["seq"] = json!(seq);
                v["jobs"] = json!(app.jobs.names(&c.id));
            }
            v
        })
        .collect()
}

/// The chat as the app reads it, with what waits in it (the fields of a `queue` event). `seq` is the number of the last
/// event this state includes: the app applies the events numbered above it and no others, so a reply that ends or a
/// patch that lands while it reads is neither lost nor counted twice.
fn view(app: &App, s: &Sess) -> Value {
    let ((turns, writing, streaming, queue), seq) = s.turns.observe(|t| {
        let live = s.running.lock().unwrap().is_some();
        (t.to_vec(), s.turns.writing(), live, s.turns.queued(|q| q.view(crate::turns::busy(t, live))))
    });
    let mut v = json!({"id": s.id, "title": *s.title.lock().unwrap(), "named": *s.named.lock().unwrap(), "folder": *s.folder.lock().unwrap(),
           "mode": *s.mode.lock().unwrap(), "turns": turns, "writing": writing, "streaming": streaming, "seq": seq, "ephemeral": s.ephemeral, "name": app.name});
    for key in ["queue", "paused", "due"] {
        v[key] = queue[key].clone();
    }
    v["jobs"] = json!(app.jobs.view(&s.id));
    v
}

fn register(app: &App, id: String, rec: Record, ephemeral: bool) -> Arc<Sess> {
    let s = Arc::new(Sess {
        saved: rec.updated.into(),
        turns: Turns::new(rec.turns, Some((app.events.clone(), id.clone()))),
        id: id.clone(),
        folder: rec.folder.into(),
        title: rec.title.into(),
        named: rec.named.into(),
        ephemeral,
        running: None.into(),
        parked: Default::default(),
        mode: Mode::of(&rec.mode).into(),
    });
    if !rec.queue.is_empty() {
        s.turns.queue(|q| *q = Queue::read_back(rec.queue));
    }
    app.sessions.lock().unwrap().insert(id, s.clone());
    s
}

/// The conversation `id`: the open one, else the saved one, with what a reply left open when the agent died settled.
fn session(app: &App, id: &str) -> Result<Arc<Sess>, Bad> {
    let _guard = app.chat_io.lock().unwrap();
    if let Some(s) = app.session(id) {
        return Ok(s);
    }
    let mut rec = app.chats.get(id).map_err(|e| Bad(StatusCode::NOT_FOUND, e))?;
    rec.folder = projects::placed(&mut app.work.places(), rec.folder);
    let file = app.chats.path(id)?;
    if crate::interrupted::settle(&mut rec.turns, rec.updated, &file) {
        // until it is saved, what the reply left stays beside it
        match app.chats.put(rec.clone()) {
            Ok(updated) => {
                rec.updated = updated;
                crate::interrupted::remove(&file);
            }
            Err(e) => eprintln!("basalt-agent: {}", e.error),
        }
    }
    crate::jobs::orphaned(&mut rec.turns, false);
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
    #[serde(default)]
    mode: Value,
    /// Not saved: Salty's conversation.
    #[serde(default)]
    ephemeral: bool,
}

async fn create(State(app): S, Json(mut b): Json<New>) -> R {
    b.turns.iter_mut().filter_map(|t| t.get_mut("files")).for_each(crate::attached::whole);
    crate::jobs::orphaned(&mut b.turns, true);
    let id = if b.ephemeral { format!("e_{}", &basalt_common::util::random_token()[..16]) } else { chats::new_id() };
    let named = !b.title.is_empty();
    let title = if named { b.title.clone() } else { chats::title_of(&b.turns) };
    let s = {
        // in one step, so a project that is being removed takes the chat with it or is opened anew
        let _io = app.chat_io.lock().unwrap();
        let folder = projects::open(&app, &b.folder)?;
        register(
            &app,
            id,
            Record { title, folder, turns: b.turns, named, mode: b.mode, ..Record::default() },
            b.ephemeral,
        )
    };
    if !b.ephemeral && !s.turns.snapshot().is_empty() {
        app.save(&s)?;
    }
    Ok(Json(view(&app, &s)))
}

async fn open(State(app): S, Path(id): Path<String>) -> R {
    let s = session(&app, &id)?;
    let mut v = view(&app, &s);
    let running = s.running.lock().unwrap().clone();
    if let Some(ctx) = running {
        let browser = ctx.browser.lock().await;
        if browser.tab.is_some() {
            v["browser"] = json!({"id":browser.id,"manual":browser.manual});
        }
    }
    if !s.ephemeral {
        v["draft"] = app.chats.draft(&id)?;
    }
    Ok(Json(v))
}

async fn draft(State(app): S, Path(id): Path<String>) -> R {
    Ok(Json(app.chats.draft(&id)?))
}

#[derive(Deserialize)]
struct Draft {
    text: Option<String>,
    files: Option<Vec<Value>>,
}

/// Keep what is typed and attached in a chat and not sent, or in the chat that has not begun (`new`).
async fn keep_draft(State(app): S, Path(id): Path<String>, Json(b): Json<Draft>) -> R {
    // a chat that is being deleted takes its draft with it: none is written after it
    let _io = app.chat_io.lock().unwrap();
    if id != chats::NEW && app.session(&id).is_none() && !app.chats.exists(&id) {
        return Err(Bad(StatusCode::NOT_FOUND, format!("no chat {id}")));
    }
    app.chats.keep_draft(&id, b.text.as_deref(), b.files.as_deref())?;
    Ok(Json(json!({})))
}

#[derive(Deserialize)]
struct Change {
    /// The chat's project folder, opened by path.
    #[serde(default)]
    folder: Option<Value>,
    /// A title the user gave it; the model no longer names it.
    #[serde(default)]
    title: Option<String>,
    /// What runs without asking, from now on; a reply that runs follows at its next step.
    #[serde(default)]
    mode: Option<Mode>,
}

/// Give a chat its project folder (a chat that had none opens one from the files panel), rename it, or change its mode.
async fn change(State(app): S, Path(id): Path<String>, Json(b): Json<Change>) -> R {
    let s = session(&app, &id)?;
    if let Some(f) = &b.folder {
        let _io = app.chat_io.lock().unwrap();
        *s.folder.lock().unwrap() = projects::open(&app, f)?;
    }
    if let Some(m) = b.mode {
        app.set_mode(&s, m);
        // kept with the chat's next message: switching to and fro does not make it the newest chat
        if b.folder.is_none() && b.title.is_none() {
            return Ok(Json(view_head(&app, &s)));
        }
    }
    if let Some(t) = b.title.map(|t| t.trim().to_string()).filter(|t| !t.is_empty()) {
        *s.title.lock().unwrap() = t.clone();
        *s.named.lock().unwrap() = true;
        app.emit(json!({"type": "title", "chat": s.id, "title": t}));
    }
    app.save(&s)?;
    Ok(Json(view_head(&app, &s)))
}

async fn remove(State(app): S, Path(id): Path<String>) -> R {
    // an unsaved chat that is no longer held is already gone
    projects::remove_chat(&app, &id).or_else(|e| if id.starts_with("e_") { Ok(()) } else { Err(e) })?;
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
    /// Whether the model's row lists image input; None when it is not known. With it the coding agent gets view_image,
    /// and a model without it is sent no images.
    vision: Option<bool>,
    #[serde(default)]
    browser: bool,
    #[serde(default)]
    tz_min: i32,
    /// What runs without asking.
    #[serde(default)]
    mode: Mode,
    /// Ask nothing new: the reply goes on from what the chat ends with (a tool's result, a notice).
    #[serde(default)]
    resume: bool,
    /// The user's pick for a question of the model: the reply goes on once every question has its answer.
    answer: Option<Answer>,
}

#[derive(Deserialize)]
struct Answer {
    /// The question's tool call.
    id: String,
    /// The answers by their place.
    picked: Vec<usize>,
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
    let s = session(&app, &id)?;
    let running = s.running.lock().unwrap().is_some();
    let conflict = |why: &str| Err(Bad(StatusCode::CONFLICT, why.into()));
    if running && (b.from.is_some() || b.answer.is_some()) {
        return conflict("a reply is already running in this chat");
    }
    if b.from.is_some() && s.turns.queued(Queue::shows) {
        return conflict("Send or delete the waiting messages first.");
    }
    if let Some(a) = &b.answer {
        let place = |t: &[Value]| crate::ask::open(t).into_iter().find(|i| t[*i]["tool_call_id"] == a.id);
        let Some(at) = s.turns.read(place) else {
            return conflict("This question is no longer open.");
        };
        let asked = s.turns.read(|t| t[at].clone());
        let mut answered = asked.clone();
        crate::ask::answer(&mut answered, &a.picked)?;
        s.turns.edit(at, |t| *t = answered);
        s.turns.flush();
        if s.turns.read(|t| !crate::ask::open(t).is_empty()) {
            app.save(&s)?;
            return Ok(Json(view_head(&app, &s)));
        }
        // when the reply cannot go on, the question is still there to be answered
        if let Err(e) = app.save(&s).map_err(Bad::from).and_then(|_| reply(&app, replies, &s, b, None)) {
            s.turns.edit(at, |t| *t = asked);
            s.turns.flush();
            return Err(e);
        }
        return Ok(Json(view_head(&app, &s)));
    }
    let new = if b.resume { None } else { Some(question(&app, &s, &b)?) };
    // a message written while questions of the model are open is the answer to them, and goes before what waits
    let open = if b.resume { vec![] } else { s.turns.read(crate::ask::open) };
    let asked = s.turns.read(|t| open.iter().map(|i| (*i, t[*i].clone())).collect::<Vec<_>>());
    open.iter().for_each(|i| s.turns.edit(*i, crate::ask::answer_in_words));
    let first = !open.is_empty();
    // a running reply takes the message at its next step; without a model it waits for one
    let taken = if running || b.model.is_empty() {
        new.map_or(Ok(()), |w| queue::add(&app, &s, w, first)).map_err(Bad::from)
    } else {
        reply(&app, replies, &s, b, new.map(|w| (w, first)))
    };
    if taken.is_err() {
        asked.into_iter().for_each(|(i, was)| s.turns.edit(i, |t| *t = was));
        s.turns.flush();
    }
    taken?;
    Ok(Json(view_head(&app, &s)))
}

/// The question as it waits for a reply, refused when the chat would hold more pictures than one request takes.
fn question(app: &App, s: &Sess, b: &Send) -> Result<Waiting, Bad> {
    let mut q = json!({"role": "user", "content": b.text});
    if b.agent == "work" {
        q["mode"] = json!(b.mode);
    }
    if !b.files.is_empty() {
        q["files"] = json!(b.files);
        crate::attached::whole(&mut q["files"]);
    }
    let q = Waiting::new(q, b.model.clone(), b.think.clone());
    let kept = s.turns.read(|t| pictures(&t[..b.from.unwrap_or(t.len()).min(t.len())]));
    let waits = s.turns.queued(|q| q.turns().map(|t| pictures(std::slice::from_ref(t))).sum::<usize>());
    if kept + waits + pictures(std::slice::from_ref(&q.turn))
        > app.pictures_max.load(std::sync::atomic::Ordering::Relaxed)
    {
        return Err(Bad(
            StatusCode::PAYLOAD_TOO_LARGE,
            "This chat holds too many pictures to send together. Start a new chat for this question.".into(),
        ));
    }
    Ok(q)
}

/// Start a reply to what waits, `new` last or first of it (and in the place of turn `from` and everything after it when
/// it says so), or to what the chat ends with (a tool's result, a notice). Every run of a chat starts here. A refusal
/// changes nothing.
fn reply(
    app: &Arc<App>,
    replies: &mut tokio::task::JoinSet<()>,
    s: &Arc<Sess>,
    b: Send,
    new: Option<(Waiting, bool)>,
) -> Result<(), Bad> {
    while replies.try_join_next().is_some() {}
    if s.turns.read(|t| !crate::ask::open(t).is_empty()) {
        return Err(Bad(StatusCode::CONFLICT, "a question waits for your answer in this chat".into()));
    }
    let salty = b.agent == "salty";
    let settings = app.settings.get();
    // Salty answers with the server's model too, through the same endpoint as the chat, with his own prompt and tools
    let ep = b.endpoint.ok_or_else(|| "no machine to ask: pair one first".to_string())?;
    let saved = s.folder.lock().unwrap().clone();
    let folder = if b.agent == "work" { projects::work_folder(app, &saved)? } else { None };
    let agent: Option<Agent> = match (b.agent.as_str(), folder) {
        ("salty", _) => Some(agents::salty()),
        ("work", Some(f)) => {
            let agent = agents::work(&f, &app.name, b.vision == Some(true), &settings);
            Some(if b.browser { agents::with_browser(agent) } else { agent })
        }
        _ => None,
    };
    if let Some(n) = b.from {
        s.turns.truncate(n);
        if !s.turns.queued(Queue::is_empty) {
            let kept = s.turns.snapshot();
            s.turns.queue(|q| q.cut_back(&kept));
        }
        s.turns.read(|t| Jobs::keep_only(app, &s.id, t));
    }
    // a chat that goes on by itself stays in its own mode, whatever the app shows
    let mode = if b.resume { s.mode.lock().unwrap().unwrap_or(b.mode) } else { b.mode };
    let asked = queue::ask(app, s, new, mode)?;
    if !asked && !s.turns.read(|t| t.last().is_some_and(|t| t["role"] != "assistant" && t["role"] != "summary")) {
        // what waited was taken back meanwhile
        return Ok(());
    }
    let model = Model {
        ep: ep.clone(),
        name: b.model.clone(),
        think: if salty { None } else { b.think },
        max_context: b.max_context,
        images: b.vision != Some(false),
        tz_min: b.tz_min,
    };
    let ctx = Ctx::new(app.clone(), model, settings);
    if b.browser && b.agent == "work" && agent.is_some() {
        if let Some(parked) = s.parked.lock().unwrap().take() {
            *ctx.browser.try_lock().expect("new run") = parked;
        }
    }
    s.turns.status(true, false, || *s.running.lock().unwrap() = Some(ctx.clone()));
    if !salty {
        app.set_mode(s, mode);
    }
    let (a, s2) = (app.clone(), s.clone());
    let mut keeper = Keeper::start(app, s);
    replies.spawn(async move {
        let mut out = run(&ctx, &s2.turns, agent.as_ref(), true).await;
        let mut answered = false;
        loop {
            answered |= out != Outcome::Stopped;
            if out == Outcome::Done {
                // what was sent during the last words is answered next
                match queue::join(&ctx, &s2.turns, true) {
                    Ok(false) => {}
                    Ok(true) => {
                        out = run(&ctx, &s2.turns, agent.as_ref(), true).await;
                        continue;
                    }
                    Err(e) => out = unsaved(&s2.turns, &e),
                }
            }
            ctx.lap(&s2.turns);
            s2.turns.flush();
            let saved = a.save(&s2).inspect_err(|e| crate::runloop::not_saved(&s2.turns, e)).is_ok();
            if let Some(k) = keeper.take() {
                k.end(saved);
            }
            let stopped = out == Outcome::Stopped && ctx.cancel.is_cancelled();
            let more = |q: &Queue| q.ready(|w| w.fits(&ctx.model, true));
            let end = End {
                goes_on: out == Outcome::Done,
                failed: matches!(out, Outcome::Stopped | Outcome::Capped),
                stopped,
            };
            let mut browser = ctx.browser.lock().await;
            if s2.turns.finish(end, more, || {
                if out == Outcome::Done && !ctx.cancel.is_cancelled() {
                    browser.park(&s2);
                }
                *s2.running.lock().unwrap() = None;
            }) {
                break;
            }
            // a message came at the last moment: it goes on
            keeper = Keeper::start(&a, &s2);
        }
        ctx.browser.lock().await.shutdown().await;
        if answered {
            tokio::spawn(async move { name_chat(&a, &s2, &ep, &b.model).await });
        }
    });
    Ok(())
}

/// Stop a command of the chat, or let the reply go on without the one it waits for.
async fn act_on_job(State(app): S, Path(id): Path<String>, Json(b): Json<Act>) -> R {
    app.jobs.act(&session(&app, &id)?.id, &b).await;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct Part {
    /// Only this many bytes of the end, from a whole line on.
    last: Option<usize>,
}

/// What a command printed, from its file: `text`, its whole size, and where the file is.
async fn output(State(app): S, Path((id, name)): Path<(String, String)>, Query(q): Query<Part>) -> R {
    let gone = |e: String| Bad(StatusCode::NOT_FOUND, e);
    let file = app.outputs.find(&id, &format!("{}{name}", crate::outputs::PREFIX)).expect("it has the prefix");
    let file = file.map_err(gone)?;
    let (text, size) = crate::jobs::end_of(&file, q.last.unwrap_or(usize::MAX))
        .map_err(|e| gone(format!("{}: {e}", file.display())))?;
    Ok(Json(json!({"text": text, "size": size, "path": file})))
}

/// Change a message that waits: its words, its place, that it is held while the user edits it, or "Send now".
async fn change_queued(State(app): S, Path((id, message)): Path<(String, String)>, Json(b): Json<queue::Change>) -> R {
    let s = session(&app, &id)?;
    let now = b.now;
    s.turns.queue(|q| q.change(&message, b)).map_err(refused)?;
    app.save(&s)?;
    if now {
        let ctx = s.running.lock().unwrap().clone();
        if let Some(ctx) = ctx {
            ctx.cut();
        }
    }
    Ok(Json(json!({"ok": true})))
}

async fn remove_queued(State(app): S, Path((id, message)): Path<(String, String)>) -> R {
    let s = session(&app, &id)?;
    s.turns.queue(|q| q.remove(&message)).map_err(refused)?;
    app.save(&s)?;
    Ok(Json(json!({"ok": true})))
}

fn refused(why: String) -> Bad {
    let gone = why == queue::GONE;
    Bad(if gone { StatusCode::CONFLICT } else { StatusCode::BAD_REQUEST }, why)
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

async fn browser_preview(
    State(app): S,
    Path((id, browser)): Path<(String, String)>,
    Json(input): Json<crate::browser::Input>,
) -> Result<Response, Bad> {
    let s = session(&app, &id)?;
    let ctx = s.running.lock().unwrap().clone().ok_or("No running browser.".to_string())?;
    let frame = matches!(input, crate::browser::Input::Frame { .. });
    let mut result = browser_control(&ctx, &browser, input).await?;
    if !frame {
        return Ok(Json(result).into_response());
    }
    // One line of metadata followed by optional binary JPEG. Never send pixels through chat events.
    use base64::Engine;
    let image = result["image"].take();
    let mut bytes = serde_json::to_vec(&result).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    if let Some(data) = image.as_str() {
        base64::engine::general_purpose::STANDARD.decode_vec(data, &mut bytes).map_err(|e| e.to_string())?;
    }
    Ok(([("cache-control", "no-store")], bytes).into_response())
}

pub(crate) async fn browser_control(ctx: &Ctx, browser: &str, input: crate::browser::Input) -> Result<Value, String> {
    let mut session = ctx.browser.lock().await;
    if session.id != browser || ctx.cancel.is_cancelled() {
        return Err("This browser session has ended.".into());
    }
    let was_manual = session.manual;
    let result = tokio::time::timeout(std::time::Duration::from_secs(3), session.control(input))
        .await
        .map_err(|_| "Browser timed out.".to_string())??;
    if was_manual && !session.manual {
        // Never replay an approval after manual interaction.
        ctx.decide(&session.pending, Decision::no());
        ctx.resumed.notify_waiters();
    }
    Ok(result)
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

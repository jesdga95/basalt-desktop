//! Workspace routes under /a/v1/folders: open folders, their files for the files panel, and the git panel.
use std::sync::Arc;

use axum::extract::{Path as UrlPath, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::app::App;
use crate::model::Endpoint;
use crate::work::{fs, git};

type S = State<Arc<App>>;
type R = Result<Json<Value>, Bad>;

pub struct Bad(String);

impl IntoResponse for Bad {
    fn into_response(self) -> Response {
        (StatusCode::BAD_REQUEST, Json(json!({"error": self.0}))).into_response()
    }
}

impl From<String> for Bad {
    fn from(s: String) -> Self {
        Bad(s)
    }
}

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/a/v1/folders", get(list).post(add))
        .route("/a/v1/folders/{id}", delete(remove))
        .route("/a/v1/folders/{id}/allow", delete(unallow))
        .route("/a/v1/folders/{id}/tree", get(tree))
        .route("/a/v1/folders/{id}/file", get(file))
        .route("/a/v1/folders/{id}/git", get(git_status))
        .route("/a/v1/folders/{id}/git/diff", get(git_diff))
        .route("/a/v1/folders/{id}/git/message", post(git_message))
        .route("/a/v1/folders/{id}/git/stage", post(git_stage))
        .route("/a/v1/folders/{id}/git/unstage", post(git_unstage))
        .route("/a/v1/folders/{id}/git/discard", post(git_discard))
        .route("/a/v1/folders/{id}/git/commit", post(git_commit))
        .route("/a/v1/folders/{id}/git/undo", post(git_undo))
        .route("/a/v1/folders/{id}/git/stash", post(git_stash))
        .route("/a/v1/folders/{id}/git/push", post(git_push))
        .route("/a/v1/folders/{id}/git/pull", post(git_pull))
        .route("/a/v1/folders/{id}/git/fetch", post(git_fetch))
        .route("/a/v1/folders/{id}/git/branches", get(git_branches))
        .route("/a/v1/folders/{id}/git/switch", post(git_switch))
        .route("/a/v1/folders/{id}/git/commits", get(git_log))
        .route("/a/v1/folders/{id}/git/commits/{hash}", get(git_show))
        .route("/a/v1/folders/{id}/git/commits/{hash}/diff", get(git_commit_diff))
}

async fn list(State(app): S) -> R {
    Ok(Json(json!({"folders": app.work.folders()})))
}

#[derive(Deserialize)]
struct AddBody {
    path: String,
}

async fn add(State(app): S, Json(b): Json<AddBody>) -> R {
    let f = app.work.add(&b.path)?;
    Ok(Json(json!(f)))
}

async fn remove(State(app): S, UrlPath(id): UrlPath<String>) -> R {
    Ok(Json(json!({"chats": crate::projects::remove(&app, &id)?})))
}

#[derive(Deserialize)]
struct Allowed {
    prefix: String,
}

/// Take a command off the folder's allowed list: it asks again.
async fn unallow(State(app): S, UrlPath(id): UrlPath<String>, Json(b): Json<Allowed>) -> R {
    app.work.unallow(&id, &b.prefix)?;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct TreeQ {
    path: Option<String>,
    depth: Option<usize>,
}

async fn tree(State(app): S, UrlPath(id): UrlPath<String>, Query(q): Query<TreeQ>) -> R {
    let f = app.work.folder(&id)?;
    let entries = fs::tree(&f.path, q.path.as_deref().unwrap_or(""), q.depth.unwrap_or(1).min(8))?;
    Ok(Json(json!({"entries": entries})))
}

#[derive(Deserialize)]
struct FileQ {
    path: String,
    /// The file as bytes (base64) for the image viewer, instead of text.
    #[serde(default)]
    bytes: bool,
}

/// One text file of the folder, whole, for the files panel's viewer (and to attach it to a question); with `bytes`,
/// an image as base64 with its type, or only its size when it is over the preview cap.
async fn file(State(app): S, UrlPath(id): UrlPath<String>, Query(q): Query<FileQ>) -> R {
    let f = app.work.folder(&id)?;
    if q.bytes {
        use base64::Engine;
        let mime = fs::image_type(&q.path).ok_or_else(|| format!("{} is not an image the viewer shows", q.path))?;
        return Ok(Json(match fs::bytes(&f.path, &q.path)? {
            (size, Some(b)) => json!({"path": q.path, "size": size, "mime": mime,
                                      "base64": base64::engine::general_purpose::STANDARD.encode(b)}),
            (size, None) => json!({"path": q.path, "size": size, "mime": mime, "too_large": true}),
        }));
    }
    let text = fs::content(&f.path, &q.path)?;
    Ok(Json(json!({"path": q.path, "text": text, "size": text.len()})))
}

/// The folder's path, for a git route.
fn dir(app: &App, id: &str) -> Result<std::path::PathBuf, Bad> {
    Ok(app.work.folder(id)?.path)
}

fn ok() -> Json<Value> {
    Json(json!({"ok": true}))
}

async fn git_status(State(app): S, UrlPath(id): UrlPath<String>) -> R {
    Ok(Json(json!(git::status(&dir(&app, &id)?).await?)))
}

#[derive(Deserialize)]
struct DiffQ {
    path: String,
    /// The staged change, instead of the one not staged yet.
    #[serde(default)]
    staged: bool,
}

async fn git_diff(State(app): S, UrlPath(id): UrlPath<String>, Query(q): Query<DiffQ>) -> R {
    Ok(Json(json!({"diff": git::diff(&dir(&app, &id)?, &q.path, q.staged).await?})))
}

#[derive(Deserialize)]
struct Drafting {
    endpoint: Endpoint,
    model: String,
}

/// A commit message for what a commit would take now, written by the loaded model from the diff.
async fn git_message(State(app): S, UrlPath(id): UrlPath<String>, Json(b): Json<Drafting>) -> R {
    let (diff, new) = git::draft_input(&dir(&app, &id)?).await?;
    let new: Vec<&str> = new.iter().map(String::as_str).collect();
    let message = crate::title::commit_message(&app.clients, &b.endpoint, &b.model, &diff, &new)
        .await
        .ok_or_else(|| "the model wrote no commit message".to_string())?;
    Ok(Json(json!({"message": message})))
}

#[derive(Deserialize)]
struct Paths {
    paths: Vec<String>,
}

async fn git_stage(State(app): S, UrlPath(id): UrlPath<String>, Json(b): Json<Paths>) -> R {
    git::stage(&dir(&app, &id)?, &b.paths).await?;
    Ok(ok())
}

async fn git_unstage(State(app): S, UrlPath(id): UrlPath<String>, Json(b): Json<Paths>) -> R {
    git::unstage(&dir(&app, &id)?, &b.paths).await?;
    Ok(ok())
}

async fn git_discard(State(app): S, UrlPath(id): UrlPath<String>, Json(b): Json<Paths>) -> R {
    git::discard(&dir(&app, &id)?, &b.paths).await?;
    Ok(ok())
}

#[derive(Deserialize)]
struct CommitBody {
    message: String,
    /// Every change in the folder, for a commit made with nothing staged.
    all: bool,
}

async fn git_commit(State(app): S, UrlPath(id): UrlPath<String>, Json(b): Json<CommitBody>) -> R {
    let hash = git::commit(&dir(&app, &id)?, &b.message, b.all).await?;
    Ok(Json(json!({"commit": hash})))
}

async fn git_undo(State(app): S, UrlPath(id): UrlPath<String>) -> R {
    git::undo(&dir(&app, &id)?).await?;
    Ok(ok())
}

async fn git_stash(State(app): S, UrlPath(id): UrlPath<String>) -> R {
    git::stash(&dir(&app, &id)?).await?;
    Ok(ok())
}

async fn git_push(State(app): S, UrlPath(id): UrlPath<String>) -> R {
    Ok(Json(json!({"report": git::push(&dir(&app, &id)?).await?})))
}

async fn git_pull(State(app): S, UrlPath(id): UrlPath<String>) -> R {
    git::pull(&dir(&app, &id)?).await?;
    Ok(ok())
}

async fn git_fetch(State(app): S, UrlPath(id): UrlPath<String>) -> R {
    git::fetch(&dir(&app, &id)?).await?;
    Ok(ok())
}

async fn git_branches(State(app): S, UrlPath(id): UrlPath<String>) -> R {
    Ok(Json(json!(git::branches(&dir(&app, &id)?).await?)))
}

#[derive(Deserialize)]
struct SwitchBody {
    branch: String,
    /// Make the branch first, from `start` (a commit) or from HEAD.
    #[serde(default)]
    create: bool,
    start: Option<String>,
}

async fn git_switch(State(app): S, UrlPath(id): UrlPath<String>, Json(b): Json<SwitchBody>) -> R {
    git::switch(&dir(&app, &id)?, &b.branch, b.create, b.start.as_deref()).await?;
    Ok(ok())
}

/// How many commits one page of the history holds at most.
const PAGE_MAX: usize = 200;

#[derive(Deserialize)]
struct LogQ {
    #[serde(default)]
    skip: usize,
    limit: usize,
}

async fn git_log(State(app): S, UrlPath(id): UrlPath<String>, Query(q): Query<LogQ>) -> R {
    Ok(Json(json!(git::log(&dir(&app, &id)?, q.skip, q.limit.clamp(1, PAGE_MAX)).await?)))
}

async fn git_show(State(app): S, UrlPath((id, hash)): UrlPath<(String, String)>) -> R {
    Ok(Json(json!({"files": git::show(&dir(&app, &id)?, &hash).await?})))
}

#[derive(Deserialize)]
struct CommitDiffQ {
    path: String,
}

async fn git_commit_diff(
    State(app): S,
    UrlPath((id, hash)): UrlPath<(String, String)>,
    Query(q): Query<CommitDiffQ>,
) -> R {
    Ok(Json(json!({"diff": git::commit_diff(&dir(&app, &id)?, &hash, &q.path).await?})))
}

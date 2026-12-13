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
        .route("/a/v1/folders/{id}/tree", get(tree))
        .route("/a/v1/folders/{id}/file", get(file))
        .route("/a/v1/folders/{id}/git", get(git_status))
        .route("/a/v1/folders/{id}/git/diff", get(git_diff))
        .route("/a/v1/folders/{id}/git/message", post(git_message))
        .route("/a/v1/folders/{id}/git/commit", post(git_commit))
        .route("/a/v1/folders/{id}/git/push", post(git_push))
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
    app.work.remove(&id)?;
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

async fn git_status(State(app): S, UrlPath(id): UrlPath<String>) -> R {
    Ok(Json(json!(git::status(&app.work.folder(&id)?.path).await?)))
}

#[derive(Deserialize)]
struct DiffQ {
    path: Option<String>,
}

async fn git_diff(State(app): S, UrlPath(id): UrlPath<String>, Query(q): Query<DiffQ>) -> R {
    Ok(Json(json!({"diff": git::diff(&app.work.folder(&id)?.path, q.path.as_deref()).await?})))
}

#[derive(Deserialize)]
struct CommitBody {
    message: String,
    #[serde(default)]
    paths: Vec<String>,
}

#[derive(Deserialize)]
struct Drafting {
    endpoint: Endpoint,
    model: String,
}

/// A commit message for the folder's changes, written by the loaded model from the diff.
async fn git_message(State(app): S, UrlPath(id): UrlPath<String>, Json(b): Json<Drafting>) -> R {
    let dir = app.work.folder(&id)?.path;
    let st = git::status(&dir).await?;
    let diff = git::diff(&dir, None).await.unwrap_or_default();
    let new: Vec<&str> = st.changes.iter().filter(|c| c.code == "??").map(|c| c.path.as_str()).collect();
    let message = crate::title::commit_message(&app.clients, &b.endpoint, &b.model, &diff, &new)
        .await
        .ok_or_else(|| "the model wrote no commit message".to_string())?;
    Ok(Json(json!({"message": message})))
}

async fn git_push(State(app): S, UrlPath(id): UrlPath<String>) -> R {
    Ok(Json(json!({"report": git::push(&app.work.folder(&id)?.path).await?})))
}

async fn git_commit(State(app): S, UrlPath(id): UrlPath<String>, Json(b): Json<CommitBody>) -> R {
    let hash = git::commit(&app.work.folder(&id)?.path, &b.message, &b.paths).await?;
    Ok(Json(json!({"commit": hash})))
}

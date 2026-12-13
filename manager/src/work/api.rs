//! Workspace routes under /m/v1/folders: open folders, call tools, decide held actions, and the git panel.
use std::sync::Arc;

use axum::extract::{Path as UrlPath, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{fs, git, Answer};
use crate::api::App;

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
        .route("/m/v1/folders", get(list).post(add))
        .route("/m/v1/folders/{id}", delete(remove).patch(rules))
        .route("/m/v1/folders/{id}/tree", get(tree))
        .route("/m/v1/folders/{id}/tools/{name}", post(tool))
        .route("/m/v1/folders/{id}/actions/{action}", post(decide))
        .route("/m/v1/folders/{id}/git", get(git_status))
        .route("/m/v1/folders/{id}/git/diff", get(git_diff))
        .route("/m/v1/folders/{id}/git/commit", post(git_commit))
        .route("/m/v1/folders/{id}/git/push", post(git_push))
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
    app.hub.log("manager", &format!("opened folder {}", f.path.display()));
    Ok(Json(json!(f)))
}

async fn rules(State(app): S, UrlPath(id): UrlPath<String>, Json(b): Json<super::Rules>) -> R {
    Ok(Json(json!(app.work.set_rules(&id, b)?)))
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

async fn tool(State(app): S, UrlPath((id, name)): UrlPath<(String, String)>, Json(args): Json<Value>) -> R {
    Ok(Json(match app.work.tool(&id, &name, &args).await? {
        Answer::Done(v) => json!({"result": v}),
        Answer::Pending(v) => json!({"pending": v}),
    }))
}

#[derive(Deserialize)]
struct Decide {
    approve: bool,
    #[serde(default)]
    always: bool,
}

async fn decide(State(app): S, UrlPath((id, action)): UrlPath<(String, String)>, Json(b): Json<Decide>) -> R {
    let v = app.work.decide(&id, &action, b.approve, b.always).await?;
    Ok(Json(json!({"result": v})))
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

async fn git_push(State(app): S, UrlPath(id): UrlPath<String>) -> R {
    Ok(Json(json!({"report": git::push(&app.work.folder(&id)?.path).await?})))
}

async fn git_commit(State(app): S, UrlPath(id): UrlPath<String>, Json(b): Json<CommitBody>) -> R {
    let hash = git::commit(&app.work.folder(&id)?.path, &b.message, &b.paths).await?;
    Ok(Json(json!({"commit": hash})))
}

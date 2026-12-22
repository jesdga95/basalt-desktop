//! The file picker's routes on this computer, under /a/v1/fs: the same answers as the Manager's /m/v1/fs, so the app
//! has one picker for both. A folder is read only when the picker asks for it, one level.
use std::path::PathBuf;
use std::sync::Arc;

use axum::extract::{DefaultBodyLimit, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use basalt_common::browse;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::app::App;

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/a/v1/fs/list", get(list))
        .route("/a/v1/fs/places", get(places))
        .route("/a/v1/fs/read", get(read))
        .route("/a/v1/attach", post(attach).layer(DefaultBodyLimit::max(basalt_common::attach::ATTACH_BODY_MAX)))
}

#[derive(Deserialize)]
struct ListQ {
    path: PathBuf,
}

async fn list(Query(q): Query<ListQ>) -> Response {
    match tokio::task::spawn_blocking(move || browse::list(&q.path)).await {
        Ok(Ok(l)) => Json(json!(l)).into_response(),
        Ok(Err(r)) => {
            (StatusCode::from_u16(r.status).unwrap_or(StatusCode::BAD_REQUEST), Json(json!({"error": r.message})))
                .into_response()
        }
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))).into_response(),
    }
}

async fn places(State(app): State<Arc<App>>) -> Json<Value> {
    let disks = tokio::task::spawn_blocking(browse::disks).await.unwrap_or_default();
    Json(
        json!({"home": browse::home(), "downloads": browse::downloads(), "models": null, "disks": disks, "name": app.name}),
    )
}

/// The most one file read for a question may be: the app's own limit on an image.
const READ_MAX: u64 = basalt_common::attach::IMAGE_MAX;

/// A file as it goes with a question: an image in a kind the engine reads (converted from another kind where need be,
/// told by its bytes, whatever its name), or any other file as it is, as base64 with its image type (empty for those).
fn attached(name: String, bytes: Vec<u8>, claimed: bool) -> Result<Value, String> {
    use base64::Engine;
    let (mime, bytes) = match crate::work::image::attachable(&name, &bytes, claimed)? {
        Some(a) => (a.mime, a.bytes),
        None => ("", bytes),
    };
    Ok(
        json!({"name": name, "size": bytes.len(), "mime": mime, "base64": base64::engine::general_purpose::STANDARD.encode(bytes)}),
    )
}

fn answer(got: Result<Result<Value, String>, tokio::task::JoinError>) -> Response {
    match got {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(m)) => (StatusCode::BAD_REQUEST, Json(json!({"error": m}))).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))).into_response(),
    }
}

#[derive(Deserialize)]
struct AttachQ {
    name: String,
    base64: String,
}

/// An image from the clipboard or the viewer, as the file route answers for a file: converted when the engine cannot
/// read its kind.
async fn attach(Json(b): Json<AttachQ>) -> Response {
    answer(
        tokio::task::spawn_blocking(move || {
            use base64::Engine;
            let bytes = base64::engine::general_purpose::STANDARD.decode(b.base64).map_err(|e| e.to_string())?;
            if bytes.len() as u64 > READ_MAX {
                return Err(format!("{} is larger than {} MB.", b.name, READ_MAX >> 20));
            }
            attached(b.name, bytes, true)
        })
        .await,
    )
}

/// A file the person picked to go with a question, whole, as base64 with its image type (empty for any other file).
async fn read(Query(q): Query<ListQ>) -> Response {
    let path = q.path;
    let got = tokio::task::spawn_blocking(move || -> Result<Value, String> {
        let size = std::fs::metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?.len();
        if size > READ_MAX {
            return Err(format!("{} is {} MB: files up to 10 MB go with a question", path.display(), size / 1_000_000));
        }
        let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let claimed = crate::work::fs::image_type(&name).is_some();
        attached(name, bytes, claimed)
    })
    .await;
    answer(got)
}

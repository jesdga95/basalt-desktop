//! The file picker's routes on this computer, under /a/v1/fs: the same answers as the Manager's /m/v1/fs, so the app
//! has one picker for both. A folder is read only when the picker asks for it, one level.
use std::path::PathBuf;
use std::sync::Arc;

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use basalt_common::browse;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::app::App;

pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/a/v1/fs/list", get(list)).route("/a/v1/fs/places", get(places))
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

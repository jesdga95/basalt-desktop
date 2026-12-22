//! The engine config routes: read, check, save, history, rollback and proposals from a recommended setup.
use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use super::{bad, fail, probe, recommend_for, schema, store, ApiError, R, S};
use crate::config::{self, WriteError};

pub(super) async fn config_get(State(app): S) -> R {
    let st = store(&app);
    let (text, revision) = st.read_revision().map_err(fail)?;
    let problems = config::check(&text, schema(&app).as_ref(), &st.dir());
    Ok(Json(json!({"path": st.path, "text": text, "revision": revision, "valid": problems.is_empty(),
                   "problems": problems, "schema": schema(&app).is_some()})))
}

#[derive(Deserialize)]
pub(super) struct Text {
    text: String,
    /// The revision of the file this text was made from. Absent from an older Desktop, which writes over the file.
    revision: Option<String>,
}

pub(super) async fn config_check(State(app): S, Json(b): Json<Text>) -> R {
    let st = store(&app);
    let problems = config::check(&b.text, schema(&app).as_ref(), &st.dir());
    let (current, revision) = st.read_revision().map_err(fail)?;
    let diff = config::diff(&current, &b.text);
    Ok(Json(json!({"valid": problems.is_empty(), "problems": problems, "diff": diff, "revision": revision})))
}

/// 409: the file is not what the caller's text was made from. The current revision comes with it.
fn changed(st: &config::Store) -> Response {
    let revision = st.read_revision().ok().map(|(_, r)| r);
    (StatusCode::CONFLICT, Json(json!({"error": basalt_common::CONFIG_CHANGED, "revision": revision}))).into_response()
}

pub(super) async fn config_put(State(app): S, Json(b): Json<Text>) -> Result<Json<Value>, Response> {
    let st = store(&app);
    match st.write(&b.text, schema(&app).as_ref(), b.revision.as_deref()) {
        Ok(kept) => {
            app.hub.send(json!({"type": "config", "kept": kept}));
            Ok(Json(json!({"kept": kept, "revision": config::revision(&b.text)})))
        }
        Err(WriteError::Changed) => Err(changed(&st)),
        Err(WriteError::Problems(problems)) => Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({"error": "the config has problems", "problems": problems})),
        )
            .into_response()),
    }
}

pub(super) async fn config_history(State(app): S) -> R {
    Ok(Json(json!(store(&app).history())))
}

pub(super) async fn config_version(State(app): S, UrlPath(id): UrlPath<String>) -> R {
    let st = store(&app);
    let text = st.version(&id).map_err(|e| ApiError(StatusCode::NOT_FOUND, e))?;
    let (current, revision) = st.read_revision().map_err(fail)?;
    let diff = config::diff(&current, &text);
    Ok(Json(json!({"id": id, "text": text, "diff": diff, "revision": revision})))
}

#[derive(Deserialize)]
pub(super) struct Id {
    id: String,
    /// The revision of the file the viewed version was compared with; see `Text`.
    revision: Option<String>,
}

pub(super) async fn config_rollback(State(app): S, Json(b): Json<Id>) -> Result<Json<Value>, Response> {
    let st = store(&app);
    match st.rollback(&b.id, schema(&app).as_ref(), b.revision.as_deref()) {
        Ok(kept) => {
            app.hub.send(json!({"type": "config", "kept": kept}));
            let revision = st.read_revision().ok().map(|(_, r)| r);
            Ok(Json(json!({"restored": b.id, "kept": kept, "revision": revision})))
        }
        Err(WriteError::Changed) => Err(changed(&st)),
        Err(WriteError::Problems(problems)) => Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({"error": "that version has problems now", "problems": problems})),
        )
            .into_response()),
    }
}

#[derive(Deserialize)]
pub(super) struct Propose {
    /// The pack's full path on this machine.
    path: String,
    setup: usize,
    alias: String,
}

pub(super) async fn config_propose(State(app): S, Json(b): Json<Propose>) -> R {
    let setups = recommend_for(&app, &probe().await).await;
    let setup = setups.get(b.setup).ok_or(bad(format!("no setup {}", b.setup)))?;
    let st = store(&app);
    let (current, revision) = st.read_revision().map_err(fail)?;
    let value: Value = serde_json::from_str(&config::strip_comments(&current)).unwrap_or(json!({}));
    let text = serde_json::to_string_pretty(&crate::recommend::apply(&value, setup, &b.path, &b.alias))
        .map_err(|e| fail(e.to_string()))?
        + "\n";
    let problems = config::check(&text, schema(&app).as_ref(), &st.dir());
    Ok(Json(
        json!({"text": text, "revision": revision, "diff": config::diff(&current, &text), "valid": problems.is_empty(),
               "problems": problems}),
    ))
}

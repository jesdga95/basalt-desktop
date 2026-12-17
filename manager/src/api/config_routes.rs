//! The engine config routes: read, check, save, history, rollback and proposals from a recommended setup.
use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use super::{bad, fail, probe, recommend_for, schema, store, ApiError, R, S};
use crate::config;

pub(super) async fn config_get(State(app): S) -> R {
    let st = store(&app);
    let text = st.read().map_err(fail)?;
    let problems = config::check(&text, schema(&app).as_ref(), &st.dir());
    Ok(Json(json!({"path": st.path, "text": text, "valid": problems.is_empty(), "problems": problems,
                   "schema": schema(&app).is_some()})))
}

#[derive(Deserialize)]
pub(super) struct Text {
    text: String,
}

pub(super) async fn config_check(State(app): S, Json(b): Json<Text>) -> R {
    let st = store(&app);
    let problems = config::check(&b.text, schema(&app).as_ref(), &st.dir());
    let diff = config::diff(&st.read().map_err(fail)?, &b.text);
    Ok(Json(json!({"valid": problems.is_empty(), "problems": problems, "diff": diff})))
}

pub(super) async fn config_put(State(app): S, Json(b): Json<Text>) -> Result<Json<Value>, Response> {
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

pub(super) async fn config_history(State(app): S) -> R {
    Ok(Json(json!(store(&app).history())))
}

pub(super) async fn config_version(State(app): S, UrlPath(id): UrlPath<String>) -> R {
    let st = store(&app);
    let text = st.version(&id).map_err(|e| ApiError(StatusCode::NOT_FOUND, e))?;
    let diff = config::diff(&st.read().map_err(fail)?, &text);
    Ok(Json(json!({"id": id, "text": text, "diff": diff})))
}

#[derive(Deserialize)]
pub(super) struct Id {
    id: String,
}

pub(super) async fn config_rollback(State(app): S, Json(b): Json<Id>) -> Result<Json<Value>, Response> {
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

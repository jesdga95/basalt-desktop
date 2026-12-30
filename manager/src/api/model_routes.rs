//! The model inventory and the published files for a catalog entry.
use super::{bad, catalog, fail, store, R, S};
use crate::models;
use axum::extract::{Query, State};
use axum::Json;
use serde::Deserialize;
use serde_json::json;

pub(super) async fn models_list(State(app): S) -> R {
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
pub(super) struct RepoQ {
    repo: String,
    model: Option<String>,
}

pub(super) async fn model_files(State(app): S, Query(q): Query<RepoQ>) -> R {
    if let Some(id) = q.model {
        let cat = catalog(&app).await;
        let m = crate::fit::entry_of(&cat, &id).map_err(bad)?;
        if m["pack"].as_str().and_then(models::repo_of).as_deref() != Some(&q.repo) {
            return Err(bad("model repository changed"));
        }
        return Ok(Json(json!(crate::fit::published(&app.http, m, &q.repo, None).await.map_err(fail)?)));
    }
    Ok(Json(json!(models::remote_files(&app.http, &q.repo).await.map_err(fail)?)))
}

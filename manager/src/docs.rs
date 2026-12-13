//! Basalt's own docs search and read (serve/docs_api.py, standard library only), run with the installed engine's
//! Python, so Salty searches exactly what the console searches, with or without a model loaded.
use std::path::Path;

use futures_util::StreamExt;
use serde_json::Value;

const SCRIPT: &str = r#"
import json, sys
from serve.docs_api import DocsIndex, DocsError
op, a, b = sys.argv[1], sys.argv[2], (sys.argv[3] or None)
try:
    idx = DocsIndex()
    out = {"results": idx.search(a)} if op == "search" else idx.read(a, b)
    print(json.dumps(out))
except DocsError as e:
    print(json.dumps({"error": e.message, "status": e.status}))
"#;

fn python(engine: &Path) -> std::path::PathBuf {
    let venv = crate::engine::source::python(engine);
    if venv.exists() {
        venv
    } else if cfg!(windows) {
        "python".into()
    } else {
        "python3".into()
    }
}

/// `op` is "search" (a = query) or "read" (a = path, b = section).
pub async fn run(engine: &Path, op: &str, a: &str, b: &str) -> Result<Value, String> {
    let py = python(engine);
    let out = tokio::process::Command::new(&py)
        .args(["-c", SCRIPT, op, a, b])
        .current_dir(engine)
        .output()
        .await
        .map_err(|e| format!("{}: {e}", py.display()))?;
    if !out.status.success() {
        return Err(format!(
            "docs search failed: {}",
            String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or("")
        ));
    }
    let v: Value = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
    match v.get("error").and_then(Value::as_str) {
        Some(e) => Err(e.to_string()),
        None => Ok(v),
    }
}

/// The files book mode needs from a release's source: its docs and the search over them.
fn book_files(tree: &Value) -> Vec<String> {
    let items = tree.get("tree").and_then(Value::as_array).cloned().unwrap_or_default();
    items
        .iter()
        .filter(|e| e.get("type").and_then(Value::as_str) == Some("blob"))
        .filter_map(|e| e.get("path").and_then(Value::as_str))
        .filter(|p| {
            (p.starts_with("docs/") && p.ends_with(".md")) || *p == "serve/__init__.py" || *p == "serve/docs_api.py"
        })
        .map(str::to_string)
        .collect()
}

async fn fetch(http: &reqwest::Client, url: String) -> Result<Vec<u8>, String> {
    let r = http.get(&url).timeout(std::time::Duration::from_secs(60)).send().await.map_err(|e| e.to_string())?;
    if !r.status().is_success() {
        return Err(format!("{url}: HTTP {}", r.status()));
    }
    r.bytes().await.map(|b| b.to_vec()).map_err(|e| e.to_string())
}

/// Before any engine is installed, Salty still answers from the docs: the newest release's docs and their search are
/// fetched once from its source into `root/<tag>`, which appears only when complete.
pub async fn book(http: &reqwest::Client, repo: &str, tag: &str, root: &Path) -> Result<std::path::PathBuf, String> {
    let dir = root.join(tag);
    if dir.exists() {
        return Ok(dir);
    }
    let tree = fetch(http, format!("https://api.github.com/repos/{repo}/git/trees/{tag}?recursive=1")).await?;
    let files = book_files(&serde_json::from_slice(&tree).map_err(|e| e.to_string())?);
    if !files.iter().any(|f| f == "serve/docs_api.py") {
        return Err(format!("Basalt {tag} has no docs search"));
    }
    let part = root.join(format!("{tag}.part"));
    let _ = std::fs::remove_dir_all(&part);
    let fetches = files.into_iter().map(|f| {
        let url = format!("https://raw.githubusercontent.com/{repo}/{tag}/{f}");
        let to = part.join(&f);
        let http = http.clone();
        async move {
            let body = fetch(&http, url).await?;
            std::fs::create_dir_all(to.parent().unwrap()).map_err(|e| e.to_string())?;
            std::fs::write(&to, body).map_err(|e| e.to_string())
        }
    });
    let results: Vec<Result<(), String>> = futures_util::stream::iter(fetches).buffer_unordered(8).collect().await;
    if let Some(Err(e)) = results.into_iter().find(Result::is_err) {
        let _ = std::fs::remove_dir_all(&part);
        return Err(format!("could not fetch the docs: {e}"));
    }
    std::fs::rename(&part, &dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn book_mode_takes_the_docs_and_their_search_only() {
        let tree = serde_json::json!({"tree": [
            {"path": "docs", "type": "tree"},
            {"path": "docs/configuration/kv.md", "type": "blob"},
            {"path": "docs/configuration/basalt_config.schema.json", "type": "blob"},
            {"path": "serve/__init__.py", "type": "blob"},
            {"path": "serve/docs_api.py", "type": "blob"},
            {"path": "serve/app.py", "type": "blob"},
            {"path": "README.md", "type": "blob"},
        ]});
        assert_eq!(book_files(&tree), ["docs/configuration/kv.md", "serve/__init__.py", "serve/docs_api.py"]);
    }
}

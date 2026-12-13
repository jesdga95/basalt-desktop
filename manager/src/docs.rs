//! Basalt's own docs search and read (serve/docs_api.py, standard library only), run with the installed engine's
//! Python, so Salty searches exactly what the console searches, with or without a model loaded.
use std::path::Path;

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

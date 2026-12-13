//! Before any engine is installed, Salty still answers from the docs: the newest release's `docs/*.md` are fetched once
//! as plain data. The tag is resolved to its commit once and every file is read at that commit, so a moved tag cannot
//! change what was fetched. Only Markdown pages are taken, within size caps, and only at paths made of plain names.
use std::path::{Path, PathBuf};

use futures_util::StreamExt;
use serde_json::Value;

use super::index::safe_page;

pub const GITHUB_API: &str = "https://api.github.com";
pub const GITHUB_RAW: &str = "https://raw.githubusercontent.com";
const MAX_FILES: usize = 600;
const MAX_FILE: u64 = 1 << 20;
const MAX_TOTAL: u64 = 32 << 20;

/// Where the docs come from: the GitHub API and raw file hosts.
pub struct Source<'a> {
    pub api: &'a str,
    pub raw: &'a str,
}

pub const GITHUB: Source<'static> = Source { api: GITHUB_API, raw: GITHUB_RAW };

async fn get(http: &reqwest::Client, url: &str, cap: u64) -> Result<Vec<u8>, String> {
    let r = http.get(url).timeout(std::time::Duration::from_secs(60)).send().await.map_err(|e| e.to_string())?;
    if !r.status().is_success() {
        return Err(format!("{url}: HTTP {}", r.status()));
    }
    if r.content_length().is_some_and(|n| n > cap) {
        return Err(format!("{url} is larger than {cap} bytes"));
    }
    let mut body = Vec::new();
    let mut stream = r.bytes_stream();
    while let Some(chunk) = stream.next().await {
        body.extend_from_slice(&chunk.map_err(|e| e.to_string())?);
        if body.len() as u64 > cap {
            return Err(format!("{url} is larger than {cap} bytes"));
        }
    }
    Ok(body)
}

/// The pages to fetch from a git tree listing: (path under docs/, size). Errors when the listing was cut short or the
/// pages pass the caps.
pub fn pages(tree: &Value) -> Result<Vec<(String, u64)>, String> {
    if tree.get("truncated").and_then(Value::as_bool) == Some(true) {
        return Err("the release's file list was cut short".into());
    }
    let items = tree.get("tree").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut out = Vec::new();
    for e in &items {
        let (Some(path), Some("blob")) = (e.get("path").and_then(Value::as_str), e.get("type").and_then(Value::as_str))
        else {
            continue;
        };
        let Some(rel) = path.strip_prefix("docs/") else { continue };
        if !safe_page(rel) {
            continue;
        }
        let size = e.get("size").and_then(Value::as_u64).unwrap_or(0);
        if size > MAX_FILE {
            return Err(format!("docs/{rel} is larger than {MAX_FILE} bytes"));
        }
        out.push((rel.to_string(), size));
    }
    if out.len() > MAX_FILES {
        return Err(format!("the release has more than {MAX_FILES} docs pages"));
    }
    if out.iter().map(|p| p.1).sum::<u64>() > MAX_TOTAL {
        return Err(format!("the release's docs are larger than {MAX_TOTAL} bytes"));
    }
    Ok(out)
}

fn is_sha(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The docs folder for release `tag` under `root`, fetched the first time. `root/<tag>.sha` names the commit the
/// pages were read at, and `root/<sha>` holds them once complete.
pub async fn book(
    http: &reqwest::Client,
    src: &Source<'_>,
    repo: &str,
    tag: &str,
    root: &Path,
) -> Result<PathBuf, String> {
    if tag.is_empty() || !tag.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)) {
        return Err(format!("not a release tag: {tag}"));
    }
    let pin = root.join(format!("{tag}.sha"));
    if let Ok(sha) = std::fs::read_to_string(&pin) {
        let dir = root.join(sha.trim());
        if is_sha(sha.trim()) && dir.is_dir() {
            return Ok(dir);
        }
    }
    let commit: Value =
        serde_json::from_slice(&get(http, &format!("{}/repos/{repo}/commits/{tag}", src.api), 4 << 20).await?)
            .map_err(|e| e.to_string())?;
    let sha =
        commit.get("sha").and_then(Value::as_str).filter(|s| is_sha(s)).ok_or("the release has no commit")?.to_string();
    let tree: Value = serde_json::from_slice(
        &get(http, &format!("{}/repos/{repo}/git/trees/{sha}?recursive=1", src.api), 64 << 20).await?,
    )
    .map_err(|e| e.to_string())?;
    let list = pages(&tree)?;
    let part = root.join(format!("{sha}.part"));
    let _ = std::fs::remove_dir_all(&part);
    let fetches = list.into_iter().map(|(rel, size)| {
        let url = format!("{}/{repo}/{sha}/docs/{rel}", src.raw);
        let to = part.join(&rel);
        let http = http.clone();
        async move {
            let body = get(&http, &url, size.min(MAX_FILE)).await?;
            std::fs::create_dir_all(to.parent().unwrap()).map_err(|e| e.to_string())?;
            std::fs::write(&to, body).map_err(|e| e.to_string())
        }
    });
    let results: Vec<Result<(), String>> = futures_util::stream::iter(fetches).buffer_unordered(8).collect().await;
    if let Some(Err(e)) = results.into_iter().find(Result::is_err) {
        let _ = std::fs::remove_dir_all(&part);
        return Err(format!("could not fetch the docs: {e}"));
    }
    let dir = root.join(&sha);
    if !dir.is_dir() {
        std::fs::rename(&part, &dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(&pin, &sha).map_err(|e| e.to_string())?;
    // an older release's pages are no longer read
    for e in std::fs::read_dir(root).map_err(|e| e.to_string())?.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name != sha && e.path().is_dir() {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::Path as P;
    use axum::routing::get as route;
    use serde_json::json;

    const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

    #[test]
    fn pages_take_markdown_at_plain_paths_within_the_caps() {
        let tree = json!({"tree": [
            {"path": "docs/configuration/kv.md", "type": "blob", "size": 10},
            {"path": "docs/configuration/schema.json", "type": "blob", "size": 10},
            {"path": "docs/community/run.md", "type": "blob", "size": 10},
            {"path": "docs/../x.md", "type": "blob", "size": 10},
            {"path": "serve/docs_api.py", "type": "blob", "size": 10},
            {"path": "README.md", "type": "blob", "size": 10},
        ]});
        assert_eq!(pages(&tree).unwrap(), [("configuration/kv.md".to_string(), 10)]);
        assert!(pages(&json!({"tree": [{"path": "docs/a.md", "type": "blob", "size": MAX_FILE + 1}]})).is_err());
        assert!(pages(&json!({"truncated": true, "tree": []})).is_err());
    }

    /// A stand-in for GitHub: the tag resolves to SHA, whose tree has one page and some code.
    async fn github() -> String {
        let app = axum::Router::new()
            .route("/repos/o/r/commits/{tag}", route(|| async { axum::Json(json!({"sha": SHA})) }))
            .route(
                "/repos/o/r/git/trees/{sha}",
                route(|| async {
                    axum::Json(json!({"tree": [
                        {"path": "docs/configuration/index.md", "type": "blob", "size": 60},
                        {"path": "serve/docs_api.py", "type": "blob", "size": 10},
                    ]}))
                }),
            )
            .route(
                "/o/r/{sha}/{*rest}",
                route(|P((sha, rest)): P<(String, String)>| async move {
                    assert_eq!((sha.as_str(), rest.as_str()), (SHA, "docs/configuration/index.md"));
                    "# Configuration\n\n## KV cache type\n\nSet kv to int8.\n"
                }),
            );
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        url
    }

    /// Run in a child with no PATH (see below): fetch, then search and read, with no program to run.
    #[tokio::test]
    async fn book_mode_inner() {
        let Ok(root) = std::env::var("BOOK_MODE_ROOT") else { return };
        let url = github().await;
        let http = basalt_common::fetch::client();
        let src = Source { api: &url, raw: &url };
        let dir = book(&http, &src, "o/r", "v1.0.0", Path::new(&root)).await.unwrap();
        assert_eq!(dir, Path::new(&root).join(SHA));
        assert!(!dir.join("serve").exists());
        let r = super::super::search(&dir, "how do I change the kv cache type", "").unwrap();
        assert_eq!(r["results"][0]["heading"], "KV cache type");
        assert!(super::super::read(&dir, "configuration/index.md", "").unwrap()["content"]
            .as_str()
            .unwrap()
            .contains("int8"));
        // the second time, the pinned commit's pages are used as they are
        assert_eq!(
            book(&http, &Source { api: "http://127.0.0.1:9", raw: "" }, "o/r", "v1.0.0", Path::new(&root))
                .await
                .unwrap(),
            dir
        );
    }

    #[test]
    fn book_mode_works_with_no_python_on_path() {
        let root = tempfile::tempdir().unwrap();
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "docs::book::tests::book_mode_inner", "--nocapture"])
            .env("PATH", "")
            .env("BOOK_MODE_ROOT", root.path())
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && text.contains("1 passed"), "{text}{}", String::from_utf8_lossy(&out.stderr));
    }
}

//! An installed engine's `docs/` Markdown pages as data: the Manager lists and serves them, the agent reads them.
//! Only Markdown pages at paths made of plain names are taken, within size caps; symbolic links are never followed.
use std::path::{Component, Path};

/// Folders that hold pages for the website only.
pub const SKIP: [&str; 3] = ["community", "img", "assets"];
pub const MAX_FILES: usize = 600;
pub const MAX_FILE: u64 = 1 << 20;
pub const MAX_TOTAL: u64 = 32 << 20;

/// A relative page path made only of plain names, ending in .md, outside the website-only folders.
pub fn safe_page(path: &str) -> bool {
    let p = Path::new(path);
    !path.is_empty()
        && path.ends_with(".md")
        && !path.contains(['\\', '\0', ':'])
        && p.components().all(|c| matches!(c, Component::Normal(_)))
        && p.components().next().is_some_and(|c| !SKIP.contains(&c.as_os_str().to_string_lossy().as_ref()))
}

/// Every page under `docs` as (path, size, modified seconds), sorted by path. Errors when a page or the whole passes
/// the caps.
pub fn list(docs: &Path) -> Result<Vec<(String, u64, u64)>, String> {
    fn walk(dir: &Path, prefix: &str, top: bool, out: &mut Vec<(String, u64, u64)>) -> Result<(), String> {
        let Ok(rd) = std::fs::read_dir(dir) else { return Ok(()) };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                if !(top && SKIP.contains(&name.as_str())) {
                    walk(&e.path(), &format!("{prefix}{name}/"), false, out)?;
                }
            } else if ft.is_file() && safe_page(&format!("{prefix}{name}")) {
                let m = e.metadata().map_err(|e| e.to_string())?;
                if m.len() > MAX_FILE {
                    return Err(format!("docs/{prefix}{name} is larger than {MAX_FILE} bytes"));
                }
                let secs = m
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_secs());
                out.push((format!("{prefix}{name}"), m.len(), secs));
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(docs, "", true, &mut out)?;
    out.sort();
    if out.len() > MAX_FILES {
        return Err(format!("the docs have more than {MAX_FILES} pages"));
    }
    if out.iter().map(|p| p.1).sum::<u64>() > MAX_TOTAL {
        return Err(format!("the docs are larger than {MAX_TOTAL} bytes"));
    }
    Ok(out)
}

/// One page's text. Errors for a path that is not a plain Markdown page, a missing page, or one behind a link.
pub fn read(docs: &Path, rel: &str) -> Result<String, String> {
    let bad = || "not a docs page".to_string();
    if !safe_page(rel) {
        return Err(bad());
    }
    let target = docs.join(rel);
    let real = crate::realpath::real_path(&target).map_err(|_| bad())?;
    let base = crate::realpath::real_path(docs).map_err(|_| bad())?;
    if real != base.join(rel) || !real.is_file() {
        return Err(bad());
    }
    let len = std::fs::metadata(&real).map_err(|_| bad())?.len();
    if len > MAX_FILE {
        return Err(format!("docs/{rel} is larger than {MAX_FILE} bytes"));
    }
    String::from_utf8(std::fs::read(&real).map_err(|_| bad())?).map_err(|_| "page is not UTF-8".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        for (p, t) in [("a.md", "# A"), ("configuration/kv.md", "# KV"), ("community/x.md", "no"), ("c.json", "{}")] {
            let f = d.path().join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, t).unwrap();
        }
        d
    }

    #[test]
    fn plain_markdown_pages_only() {
        for ok in ["a.md", "configuration/kv.md"] {
            assert!(safe_page(ok), "{ok}");
        }
        for no in ["", "a.txt", "../a.md", "/a.md", "a/../b.md", "community/x.md", "a\\b.md", "c:/a.md", "./a.md"] {
            assert!(!safe_page(no), "{no}");
        }
    }

    #[test]
    fn lists_and_reads_pages_and_refuses_the_rest() {
        let d = tree();
        let l = list(d.path()).unwrap();
        assert_eq!(l.iter().map(|p| p.0.as_str()).collect::<Vec<_>>(), ["a.md", "configuration/kv.md"]);
        assert_eq!(read(d.path(), "configuration/kv.md").unwrap(), "# KV");
        for no in ["../a.md", "c.json", "community/x.md", "missing.md"] {
            assert!(read(d.path(), no).is_err(), "{no}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn links_are_not_followed() {
        let d = tree();
        let out = tempfile::tempdir().unwrap();
        std::fs::write(out.path().join("s.md"), "secret").unwrap();
        std::os::unix::fs::symlink(out.path().join("s.md"), d.path().join("link.md")).unwrap();
        std::os::unix::fs::symlink(out.path(), d.path().join("dir")).unwrap();
        assert!(read(d.path(), "link.md").is_err());
        assert!(read(d.path(), "dir/s.md").is_err());
        assert_eq!(list(d.path()).unwrap().len(), 2);
    }

    #[test]
    fn caps_are_enforced() {
        let d = tree();
        std::fs::write(d.path().join("big.md"), vec![b'x'; MAX_FILE as usize + 1]).unwrap();
        assert!(list(d.path()).is_err());
        assert!(read(d.path(), "big.md").is_err());
        let d = tempfile::tempdir().unwrap();
        for i in 0..=MAX_FILES {
            std::fs::write(d.path().join(format!("p{i}.md")), "x").unwrap();
        }
        assert!(list(d.path()).unwrap_err().contains("more than"));
    }
}

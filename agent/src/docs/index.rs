//! The section index. Search is forgiving: filler words are dropped, a word matches its plural and -ing/-ed forms, and
//! a section needs only one of the words. Sections matching more of the words rank first, then by BM25 (a word found in
//! most sections weighs little, a rare one a lot, a heading or file-name hit counts extra). Changelog sections follow
//! the guides unless the question is about versions.
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::{json, Value};

/// Folders that hold pages for the website only.
pub const SKIP: [&str; 3] = ["community", "img", "assets"];
/// Sections a search returns.
const TOP: usize = 8;
/// Folders of history, design notes and measurements: their sections come after every other hit.
const LOW: [&str; 4] = ["changelog/", "architecture/", "precision/", "ci/"];
const SNIPPET: usize = 300;
const READ_CAP: usize = 16000;
const HAY: u8 = 1;
const FILE: u8 = 2;
const BONUS: [f64; 4] = [0.0, 6.0, 3.0, 9.0];
const STOP: &str = "a an and are as at be can could do does did for from how i in is it its me my of on or should the \
this that there to what whats when where which who why will would with you your we our about tell explain please want \
need help change set use make get any some";

#[derive(Debug)]
pub struct DocsError {
    pub message: String,
}

fn err(message: impl Into<String>) -> DocsError {
    DocsError { message: message.into() }
}

/// (section, count in the body, heading and file-name flags)
type Posting = (usize, u32, u8);
type Cache = Mutex<HashMap<PathBuf, (Stamp, Arc<Index>)>>;

struct Section {
    path: String,
    heading: String,
    body: String,
}

struct Index {
    sections: Vec<Section>,
    changelog: Vec<bool>,
    norm: Vec<f64>,
    /// Sorted words, each with its postings.
    vocab: Vec<(String, Vec<Posting>)>,
}

fn tokens(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '-')).filter(|w| !w.is_empty())
}

fn stem(w: &str) -> String {
    for suf in ["ing", "ies", "es", "ed", "s"] {
        if w.ends_with(suf) && w.chars().count() >= suf.len() + 4 {
            return w[..w.len() - suf.len()].to_string();
        }
    }
    w.to_string()
}

/// The words of a query, lower-cased and stemmed, filler dropped (all kept when nothing else is left).
pub fn query_terms(q: &str) -> Vec<String> {
    let stop: HashSet<&str> = STOP.split_whitespace().collect();
    let low = q.to_lowercase();
    let words: Vec<&str> = tokens(&low).filter(|w| !w.trim_matches('-').is_empty()).collect();
    let kept: Vec<&str> = words.iter().copied().filter(|w| !stop.contains(w)).collect();
    let mut out: Vec<String> = Vec::new();
    for w in if kept.is_empty() { words } else { kept } {
        let s = stem(w);
        if !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

/// A question about releases keeps changelog sections in their place by score.
fn asks_versions(q: &str) -> bool {
    let low = q.to_lowercase();
    ["version", "release", "changelog", "changed", "new in"].iter().any(|w| low.contains(w))
        || low.as_bytes().windows(3).any(|w| w[0].is_ascii_digit() && w[1] == b'.' && w[2].is_ascii_digit())
}

fn heading_of(line: &str) -> Option<(usize, String)> {
    let level = line.bytes().take_while(|&b| b == b'#').count();
    let rest = &line[level..];
    if !(1..=6).contains(&level) || !(rest.starts_with(' ') || rest.starts_with('\t')) {
        return None;
    }
    let h = rest.trim().trim_end_matches('#').trim();
    (!h.is_empty()).then(|| (level, h.to_string()))
}

fn fence_of(line: &str) -> Option<&'static str> {
    let t = line.trim_start_matches([' ', '\t']);
    if t.starts_with("```") {
        Some("```")
    } else if t.starts_with("~~~") {
        Some("~~~")
    } else {
        None
    }
}

/// Every heading's section: (level, heading, body, start line, end line). The body runs to the next heading of any
/// level, start..end to the next of the same or a higher one. Headings inside fenced code are not headings.
fn split_sections(text: &str) -> Vec<(usize, String, String, usize, usize)> {
    let text = text.replace("\r\n", "\n");
    let lines: Vec<&str> = text.split('\n').collect();
    let mut marks = vec![(0usize, 0usize, String::new())];
    let mut fence: Option<&str> = None;
    for (i, line) in lines.iter().enumerate() {
        if let Some(f) = fence_of(line) {
            fence = if fence == Some(f) { None } else { fence.or(Some(f)) };
            continue;
        }
        if fence.is_none() {
            if let Some((level, h)) = heading_of(line) {
                marks.push((i, level, h));
            }
        }
    }
    let mut out = Vec::new();
    for (n, (i, level, heading)) in marks.iter().enumerate() {
        let next = marks.get(n + 1).map_or(lines.len(), |m| m.0);
        let end =
            if *level > 0 { marks[n + 1..].iter().find(|m| m.1 <= *level).map_or(lines.len(), |m| m.0) } else { next };
        let from = (i + usize::from(*level > 0)).min(next);
        let body = lines[from..next].join("\n").trim().to_string();
        if *level > 0 || !body.is_empty() {
            out.push((*level, heading.clone(), body, *i, end));
        }
    }
    out
}

fn files(base: &Path) -> Vec<(String, PathBuf, std::time::SystemTime)> {
    fn walk(dir: &Path, prefix: &str, top: bool, out: &mut Vec<(String, PathBuf, std::time::SystemTime)>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let name = e.file_name().to_string_lossy().to_string();
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                if !(top && SKIP.contains(&name.as_str())) {
                    walk(&e.path(), &format!("{prefix}{name}/"), false, out);
                }
            } else if ft.is_file() && name.ends_with(".md") {
                let mtime = e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
                out.push((format!("{prefix}{name}"), e.path(), mtime));
            }
        }
    }
    let mut out = Vec::new();
    walk(base, "", true, &mut out);
    out
}

fn build(list: &[(String, PathBuf, std::time::SystemTime)]) -> Index {
    let mut sections = Vec::new();
    let mut words = Vec::new();
    let mut changelog = Vec::new();
    let mut postings: BTreeMap<String, Vec<Posting>> = BTreeMap::new();
    for (rel, path, _) in list {
        let stem_name = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        let mut title = stem_name.clone();
        let low_rel = rel.to_lowercase();
        let file_toks: HashSet<&str> = tokens(&low_rel).collect();
        let text = std::fs::read(path).map(|b| String::from_utf8_lossy(&b).to_string()).unwrap_or_default();
        for (level, heading, body, _, _) in split_sections(&text) {
            if level == 1 && title == stem_name {
                title = heading.clone();
            }
            let heading = if heading.is_empty() { title.clone() } else { heading };
            let idx = sections.len();
            let low_body = body.to_lowercase();
            let mut counts: HashMap<&str, u32> = HashMap::new();
            for t in tokens(&low_body) {
                *counts.entry(t).or_default() += 1;
            }
            let low_head = heading.to_lowercase();
            let hay: HashSet<&str> = tokens(&low_head).collect();
            let flag =
                |t: &str| (if hay.contains(t) { HAY } else { 0 }) | (if file_toks.contains(t) { FILE } else { 0 });
            for (t, c) in &counts {
                postings.entry(t.to_string()).or_default().push((idx, *c, flag(t)));
            }
            for t in hay.iter().chain(file_toks.iter()) {
                if !counts.contains_key(t) && !postings.get(*t).is_some_and(|p| p.last().is_some_and(|x| x.0 == idx)) {
                    postings.entry(t.to_string()).or_default().push((idx, 0, flag(t)));
                }
            }
            words.push(body.split_whitespace().count() + 1);
            changelog.push(rel.starts_with("changelog/"));
            sections.push(Section { path: rel.clone(), heading, body });
        }
    }
    let avg = words.iter().sum::<usize>() as f64 / words.len().max(1) as f64;
    let norm = words.iter().map(|&w| 1.2 * (0.7 + 0.3 * w as f64 / avg)).collect();
    Index { sections, changelog, norm, vocab: postings.into_iter().collect() }
}

type Stamp = Vec<(String, std::time::SystemTime)>;

/// The index of `base`, rebuilt when a page is added, removed or changed.
fn index(base: &Path) -> Result<Arc<Index>, DocsError> {
    static CACHE: OnceLock<Cache> = OnceLock::new();
    if !base.is_dir() {
        return Err(err("docs not found"));
    }
    let list = files(base);
    let stamp: Stamp = list.iter().map(|(r, _, m)| (r.clone(), *m)).collect();
    let mut cache = CACHE.get_or_init(Default::default).lock().unwrap();
    if let Some((s, ix)) = cache.get(base) {
        if *s == stamp {
            return Ok(ix.clone());
        }
    }
    let ix = Arc::new(build(&list));
    cache.insert(base.to_path_buf(), (stamp, ix.clone()));
    Ok(ix)
}

fn snippet(body: &str, terms: &[String]) -> String {
    let flat = body.split_whitespace().collect::<Vec<_>>().join(" ");
    let chars: Vec<char> = flat.chars().collect();
    let low: String = flat.to_lowercase();
    let at_byte = terms.iter().filter_map(|t| low.find(t.as_str())).min().unwrap_or(0);
    let at = low.get(..at_byte).map_or(0, |s| s.chars().count());
    let mut start = at.saturating_sub(SNIPPET / 3);
    if start > 0 {
        start = chars[..start].iter().rposition(|&c| c == ' ').map_or(0, |p| p + 1);
    }
    let end = (start + SNIPPET).min(chars.len());
    let cut: String = chars[start..end].iter().collect();
    format!("{}{cut}{}", if start > 0 { "..." } else { "" }, if end < chars.len() { "..." } else { "" })
}

/// `{"results": [{path, heading, snippet}]}`, best first, by BM25 alone; sections under the LOW folders come after the
/// rest (changelogs keep their place when the question is about versions). The terms are the query's and those of
/// `asked`, the user's latest message.
pub fn search(base: &Path, query: &str, asked: &str) -> Result<Value, DocsError> {
    if query_terms(query).is_empty() && asked.trim().is_empty() {
        return Err(err("q is empty: give words to search for"));
    }
    let mut terms = query_terms(query);
    for t in query_terms(asked) {
        if !terms.contains(&t) {
            terms.push(t);
        }
    }
    let ix = index(base)?;
    let n = ix.sections.len() as f64;
    let mut scores: HashMap<usize, f64> = HashMap::new();
    for t in &terms {
        let lo = ix.vocab.partition_point(|(w, _)| w.as_str() < t.as_str());
        let words = ix.vocab[lo..].iter().take_while(|(w, _)| w.starts_with(t.as_str()));
        let mut text: HashMap<usize, u32> = HashMap::new();
        let mut flags: HashMap<usize, u8> = HashMap::new();
        for (_, plist) in words {
            for &(idx, tf, fl) in plist {
                *text.entry(idx).or_default() += tf;
                *flags.entry(idx).or_default() |= fl;
            }
        }
        let df = text.len() as f64;
        let idf = (1.0 + (n - df + 0.5) / (df + 0.5)).ln();
        for (idx, tf) in text {
            let tf = f64::from(tf) + BONUS[usize::from(flags[&idx])];
            *scores.entry(idx).or_default() += idf * tf * 2.2 / (tf + ix.norm[idx]);
        }
    }
    let versions = asks_versions(query) || asks_versions(asked);
    let low = |i: usize| LOW.iter().any(|p| ix.sections[i].path.starts_with(p)) && !(versions && ix.changelog[i]);
    let mut order: Vec<usize> = scores.keys().copied().collect();
    order.sort_by(|&a, &b| {
        low(a).cmp(&low(b)).then(scores[&b].total_cmp(&scores[&a])).then_with(|| {
            (&ix.sections[a].path, &ix.sections[a].heading).cmp(&(&ix.sections[b].path, &ix.sections[b].heading))
        })
    });
    let results: Vec<Value> = order
        .into_iter()
        .take(TOP)
        .map(|i| {
            let s = &ix.sections[i];
            json!({"path": s.path, "heading": s.heading, "snippet": snippet(&s.body, &terms)})
        })
        .collect();
    Ok(json!({ "results": results }))
}

/// A relative page path made only of plain names, ending in .md, outside the website-only folders.
pub fn safe_page(path: &str) -> bool {
    let p = Path::new(path);
    !path.is_empty()
        && path.ends_with(".md")
        && !path.contains(['\\', '\0', ':'])
        && p.components().all(|c| matches!(c, Component::Normal(_)))
        && p.components().next().is_some_and(|c| !SKIP.contains(&c.as_os_str().to_string_lossy().as_ref()))
}

/// `{path, section, content, truncated}`: a page, or one section of it with its subsections.
pub fn read(base: &Path, path: &str, section: &str) -> Result<Value, DocsError> {
    if !base.is_dir() {
        return Err(err("docs not found"));
    }
    let bad = || err("path must be a .md file under docs/");
    if !safe_page(path) {
        return Err(bad());
    }
    let target = base.join(path);
    if !target.is_file() {
        return Err(bad());
    }
    let text = String::from_utf8_lossy(&std::fs::read(&target).map_err(|_| bad())?).replace("\r\n", "\n");
    let mut content = text.clone();
    if !section.trim().is_empty() {
        let want = section.trim().trim_start_matches('#').trim().to_lowercase();
        let heads: Vec<_> = split_sections(&text).into_iter().filter(|s| s.0 > 0).collect();
        let Some(hit) = heads.iter().find(|s| s.1.to_lowercase() == want) else {
            let names: Vec<&str> = heads.iter().take(40).map(|s| s.1.as_str()).collect();
            return Err(err(format!("no section '{section}' in {path}; its headings: {}", names.join("; "))));
        };
        let lines: Vec<&str> = text.split('\n').collect();
        content = lines[hit.3..hit.4].join("\n").trim().to_string();
    }
    let truncated = content.chars().count() > READ_CAP;
    if truncated {
        content = content.chars().take(READ_CAP).collect::<String>()
            + &format!("\n\n[truncated at {READ_CAP} characters; ask for a section to read the rest]");
    }
    let section = (!section.trim().is_empty()).then(|| section.to_string());
    Ok(json!({"path": path, "section": section, "content": content, "truncated": truncated}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn docs() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        let w = |p: &str, t: &str| {
            let f = d.path().join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, t).unwrap();
        };
        w("configuration/index.md", "# Configuration\n\n## KV cache type\n\nSet `kv` to int8 or nvfp4 in the model's entry.\n\n```\n# not a heading\n```\n\n## Context\n\nmax-context sets the window.\n");
        w("changelog/0.7.2.md", "# 0.7.2\n\n## Highlights\n\nThe kv cache type int8 is faster.\n");
        w("precision/report.md", "# Report\n\nkv kv kv cache numbers.\n");
        w("community/run.md", "# Runs\n\nkv cache type everywhere\n");
        d
    }

    #[test]
    fn search_finds_the_guide_from_a_question_and_puts_history_and_reports_last() {
        let d = docs();
        let r = search(d.path(), "how do I change the kv cache type", "").unwrap();
        let paths: Vec<&str> = r["results"].as_array().unwrap().iter().map(|h| h["path"].as_str().unwrap()).collect();
        assert_eq!(paths.first(), Some(&"configuration/index.md"));
        assert_eq!(r["results"][0]["heading"], "KV cache type");
        let low = |p: &&str| p.starts_with("changelog/") || p.starts_with("precision/");
        let first_low = paths.iter().position(low).unwrap();
        assert!(paths[first_low..].iter().all(low), "history and reports come after every other hit: {paths:?}");
        assert!(!paths.contains(&"community/run.md"));
        let r = search(d.path(), "what changed in 0.7.2 kv", "").unwrap();
        assert_eq!(r["results"][0]["path"], "changelog/0.7.2.md");
    }

    #[test]
    fn terms_drop_filler_and_stem() {
        assert_eq!(query_terms("my model is slow, what can I do?"), ["model", "slow"]);
        assert_eq!(query_terms("how?"), ["how"]);
        assert_eq!(query_terms("parking models"), ["park", "model"]);
    }

    #[test]
    fn read_gives_a_section_and_refuses_paths_outside_the_docs() {
        let d = docs();
        let r = read(d.path(), "configuration/index.md", "KV cache type").unwrap();
        let c = r["content"].as_str().unwrap();
        assert!(c.starts_with("## KV cache type") && c.contains("# not a heading") && !c.contains("max-context"));
        assert!(read(d.path(), "configuration/index.md", "nope").unwrap_err().message.contains("nope"));
        for p in ["../secret.md", "/etc/x.md", "community/run.md", "configuration\\index.md", "a.txt"] {
            assert!(read(d.path(), p, "").is_err(), "{p}");
        }
    }

    /// The fine-tune study's questions with their gold sections (Basalt docs at f978832f7, in testdata): the right
    /// section is among the 8 hits for at least as many as the study measured.
    #[test]
    fn the_gold_section_ranks_in_the_top_eight() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/testdata");
        let gold = std::fs::read_to_string(root.join("docs_gold.jsonl")).unwrap();
        let (mut found, mut missed) = (0, Vec::new());
        for line in gold.lines() {
            let v: Value = serde_json::from_str(line).unwrap();
            let q = v["q"].as_str().unwrap();
            let hits = search(&root.join("docs"), q, q).unwrap();
            let hit = hits["results"].as_array().unwrap().iter().any(|h| {
                v["gold"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|g| h["path"] == g[0] && (g[1].is_null() || h["heading"] == g[1]))
            });
            if hit {
                found += 1
            } else {
                missed.push(q.to_string())
            }
        }
        println!("{found} of {} in the top 8; missed: {missed:?}", gold.lines().count());
        assert!(found >= 47, "{found} of {} in the top 8; missed: {missed:?}", gold.lines().count());
    }
}

//! File tools inside one folder: every path is relative to the folder and may not leave it, through `..` or a link.
use std::io::{BufRead, BufReader};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;

/// Folders the tree and search skip: version control, dependencies and build output.
pub(super) const SKIP: &[&str] = &[".git", "node_modules", "target", "__pycache__", ".venv", "dist", "build"];
const READ_MAX_LINES: usize = 2000;
const FILE_MAX_BYTES: u64 = 2 << 20;
/// `read` pages through a file up to this size: it counts the lines of the whole file.
const PAGED_MAX_BYTES: u64 = 256 << 20;
/// How much of one line `read` shows beside others; a minified file is a single line. A line read alone gets the page.
const LINE_MAX: usize = 2000;
const SEARCH_MAX_HITS: usize = 200;
/// `search` looks into files up to this size, and names the text files it passed over.
const SEARCHED_MAX_BYTES: u64 = 32 << 20;
/// How often a search that waits for a file asks whether to go on.
const SEARCH_ASKS_EVERY: Duration = Duration::from_millis(50);
const BOM: &str = "\u{feff}";

/// `rel` inside `root`, refusing absolute paths, `..` and links that lead outside. `rel` need not exist yet.
pub fn resolve(root: &Path, rel: &str) -> Result<PathBuf, String> {
    resolve_with(root, rel, &basalt_common::realpath::real_path)
}

/// `resolve` with the path canonicalizer passed in (tests make it fail the way a WinFsp drive does).
///
/// On a volume Windows cannot canonicalize, `real_path` answers with the lexically normalized absolute path and
/// refuses links itself, so root and target are normalized the same way and the `starts_with` check below holds.
fn resolve_with(root: &Path, rel: &str, canon: &dyn Fn(&Path) -> std::io::Result<PathBuf>) -> Result<PathBuf, String> {
    let root = canon(root).map_err(|e| format!("{}: {e}", root.display()))?;
    let mut out = root.clone();
    for c in Path::new(rel).components() {
        match c {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            _ => return Err(format!("{rel}: use a path inside the folder, without .. or a leading /")),
        }
    }
    // the longest part that exists decides where a link really points
    let mut probe = out.clone();
    while !probe.exists() {
        if !probe.pop() {
            break;
        }
    }
    let real = canon(&probe).map_err(|e| format!("{rel}: {e}"))?;
    if !real.starts_with(&root) {
        return Err(format!("{rel}: leads outside the folder"));
    }
    Ok(out)
}

/// `path` relative to `root`, with forward slashes.
pub fn rel(root: &Path, path: &Path) -> String {
    let root = basalt_common::realpath::real_path(root).unwrap_or_else(|_| root.to_path_buf());
    let p = path.strip_prefix(&root).unwrap_or(path);
    p.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

fn text_of(path: &Path, rel: &str) -> Result<String, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("{rel}: {e}"))?;
    if meta.is_dir() {
        return Err(format!("{rel} is a folder"));
    }
    if meta.len() > FILE_MAX_BYTES {
        return Err(format!("{rel} is {} MB, too big to read whole", meta.len() >> 20));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("{rel}: {e}"))?;
    if bytes.contains(&0) {
        return Err(format!("{rel} is a binary file"));
    }
    String::from_utf8(bytes).map_err(|_| format!("{rel} is not UTF-8 text"))
}

/// A text file of the folder, whole (up to the size cap).
pub fn content(root: &Path, rel: &str) -> Result<String, String> {
    text_of(&resolve(root, rel)?, rel)
}

/// The largest file the files panel previews as an image.
pub const PREVIEW_MAX: u64 = 20 << 20;

/// A file's size and, up to `PREVIEW_MAX`, its bytes (for the files panel's image viewer).
pub fn bytes(root: &Path, rel: &str) -> Result<(u64, Option<Vec<u8>>), String> {
    let p = resolve(root, rel)?;
    let size = std::fs::metadata(&p).map_err(|e| format!("{rel}: {e}"))?.len();
    if size > PREVIEW_MAX {
        return Ok((size, None));
    }
    Ok((size, Some(std::fs::read(&p).map_err(|e| format!("{rel}: {e}"))?)))
}

/// The image type of a path by its extension, for the ones the viewer shows; None for anything else.
pub fn image_type(rel: &str) -> Option<&'static str> {
    let ext = Path::new(rel).extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "svg" => "image/svg+xml",
        _ => return None,
    })
}

/// A file line by line, keeping only the start of each: one of any size and shape takes little memory.
struct Lines<R> {
    from: R,
    /// A NUL byte went by: not a text file.
    nul: bool,
}

impl<R: BufRead> Lines<R> {
    fn new(from: R) -> Self {
        Lines { from, nul: false }
    }

    /// The next line without its ending: `line` gets its first `keep` bytes, the answer is its whole length. None at
    /// the end of the file.
    fn next(&mut self, line: &mut Vec<u8>, keep: usize) -> std::io::Result<Option<usize>> {
        line.clear();
        let (mut len, mut last, mut any) = (0, 0u8, false);
        loop {
            let buf = self.from.fill_buf()?;
            if buf.is_empty() {
                break;
            }
            any = true;
            let end = buf.iter().position(|b| *b == b'\n');
            let part = &buf[..end.unwrap_or(buf.len())];
            self.nul |= part.contains(&0);
            line.extend_from_slice(&part[..part.len().min(keep - line.len())]);
            len += part.len();
            last = part.last().copied().unwrap_or(last);
            let used = part.len() + usize::from(end.is_some());
            self.from.consume(used);
            if end.is_some() {
                if last == b'\r' {
                    line.truncate(len - 1);
                    len -= 1;
                }
                break;
            }
        }
        Ok(any.then_some(len))
    }
}

/// `line`, the first bytes of a line of `len`, as text; a character the cut split is dropped. None when it is not UTF-8.
fn shown(line: &[u8], len: usize) -> Option<&str> {
    match std::str::from_utf8(line) {
        Ok(t) => Some(t),
        Err(e) if line.len() < len && e.error_len().is_none() => std::str::from_utf8(&line[..e.valid_up_to()]).ok(),
        Err(_) => None,
    }
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Read {
    pub path: String,
    /// The lines asked for, each prefixed with its number and a tab.
    pub text: String,
    pub from: usize,
    pub lines: usize,
    pub total: usize,
    /// The first line left out because the page was full; None when everything asked for is there.
    pub next: Option<usize>,
}

/// Lines `from` (1-based) onward of a file in the folder, at most `limit` and as many as fit into `max` bytes.
pub fn read(root: &Path, rel: &str, from: usize, limit: Option<usize>, max: usize) -> Result<Read, String> {
    read_part(&resolve(root, rel)?, rel, from, limit, max)
}

/// `read` of any file, called `name` in the answer.
pub fn read_part(path: &Path, name: &str, from: usize, limit: Option<usize>, max: usize) -> Result<Read, String> {
    let said = |e: std::io::Error| format!("{name}: {e}");
    let meta = std::fs::metadata(path).map_err(said)?;
    if meta.is_dir() {
        return Err(format!("{name} is a folder"));
    }
    if meta.len() > PAGED_MAX_BYTES {
        return Err(format!("{name} is {} MB, too big to read: take the lines you need with run", meta.len() >> 20));
    }
    let mut lines = Lines::new(BufReader::with_capacity(64 << 10, std::fs::File::open(path).map_err(said)?));
    let max = max.min(crate::size::PAGE_MAX);
    let (from, asked) = (from.max(1), limit.unwrap_or(usize::MAX));
    let take = asked.min(READ_MAX_LINES);
    let keep = if take == 1 { max } else { LINE_MAX.min(max) };
    let mut r = Read { path: name.to_string(), text: String::new(), from, lines: 0, total: 0, next: None };
    let (mut line, mut full) = (Vec::new(), false);
    while let Some(len) = lines.next(&mut line, keep).map_err(said)? {
        if lines.nul {
            return Err(format!("{name} is a binary file"));
        }
        r.total += 1;
        if r.total < from || full {
            continue;
        }
        if r.lines == take {
            full = true;
            // the lines asked for are all here, unless more were asked for than one page has
            r.next = (asked > take).then_some(r.total);
            continue;
        }
        let text = shown(&line, len).ok_or_else(|| format!("{name} is not UTF-8 text"))?;
        let cut = match len - text.len() {
            0 => String::new(),
            more => format!(" [... {more} more bytes on this line]"),
        };
        let l = format!("{}\t{text}{cut}", r.total);
        if r.lines > 0 && r.text.len() + 1 + l.len() > max {
            (full, r.next) = (true, Some(r.total));
            continue;
        }
        if r.lines > 0 {
            r.text.push('\n');
        }
        r.text.push_str(&l);
        r.lines += 1;
    }
    if r.lines == 0 && r.total > 0 {
        return Err(format!("{name} has {} lines, so none from {from} on", r.total));
    }
    Ok(r)
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Entry {
    pub path: String,
    pub dir: bool,
}

/// Entries under `rel`, folders first, `depth` levels deep, skipping SKIP folders and hidden files.
pub fn tree(root: &Path, rel: &str, depth: usize) -> Result<Vec<Entry>, String> {
    let base = resolve(root, rel)?;
    let mut out = Vec::new();
    walk_tree(root, &base, depth, &mut out)?;
    Ok(out)
}

fn walk_tree(root: &Path, dir: &Path, depth: usize, out: &mut Vec<Entry>) -> Result<(), String> {
    let mut items: Vec<(bool, PathBuf)> = std::fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", rel(root, dir)))?
        .filter_map(|e| e.ok())
        .filter(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            !n.starts_with('.') && !SKIP.contains(&n.as_str())
        })
        .map(|e| (e.file_type().map(|t| t.is_dir()).unwrap_or(false), e.path()))
        .collect();
    items.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    for (is_dir, p) in items {
        out.push(Entry { path: rel(root, &p), dir: is_dir });
        if is_dir && depth > 1 {
            walk_tree(root, &p, depth - 1, out)?;
        }
    }
    Ok(())
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Hit {
    pub path: String,
    pub line: usize,
    pub text: String,
}

/// What a search found.
#[derive(Serialize, Debug, Default, PartialEq)]
pub struct Found {
    pub hits: Vec<Hit>,
    /// It stopped at SEARCH_MAX_HITS: there may be more.
    pub more: bool,
    /// Files too big to look into.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub passed: Vec<String>,
    /// It was ended early: how many files it had looked into, and of how many.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ended: Option<(usize, usize)>,
}

/// Asked while a search runs with how many files were looked into and how many there are (while they are still being
/// listed, none and those found so far); false ends the search with what it has.
pub type GoOn<'a> = &'a dyn Fn(usize, usize) -> bool;

/// Lines matching the regular expression `query`, or holding it as it stands when `literal` (case-insensitive), in text files under `rel`; at most SEARCH_MAX_HITS.
pub fn search(
    root: &Path,
    rel_dir: &str,
    query: &str,
    literal: bool,
    at_once: usize,
    go_on: GoOn,
) -> Result<Found, String> {
    let mut files = Vec::new();
    collect_files(&resolve(root, rel_dir)?, &mut files, go_on);
    files.sort();
    search_in(files, &|f| rel(root, f), query, literal, at_once, go_on)
}

/// `search` in these files, each with its `name` in the answer. They are looked into `at_once` at a time, since
/// opening one can take far longer than reading it (a virus scanner looks into it first); the
/// answer has them in their order.
pub fn search_in(
    files: Vec<PathBuf>,
    name: &dyn Fn(&Path) -> String,
    query: &str,
    literal: bool,
    at_once: usize,
    go_on: GoOn,
) -> Result<Found, String> {
    if query.trim().is_empty() {
        return Err("search for at least one character".into());
    }
    let text = if literal { regex::escape(query) } else { query.to_owned() };
    let q = regex::RegexBuilder::new(&text).case_insensitive(true).build().map_err(|e| {
        format!(
            "the query is not a valid regular expression; to find it as it stands, set literal to true
{e}"
        )
    })?;
    let files: Arc<[PathBuf]> = files.into();
    let (next, over) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicBool::new(false)));
    let (tx, rx) = mpsc::channel();
    for _ in 0..at_once.min(files.len()) {
        // a regex of its own: threads that share one wait for each other
        let (tx, q, files, next, over) = (tx.clone(), q.clone(), files.clone(), next.clone(), over.clone());
        std::thread::spawn(move || {
            while !over.load(Ordering::Relaxed) {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(f) = files.get(i) else { break };
                if tx.send((i, look_into(f, &q, &over))).is_err() {
                    break;
                }
            }
        });
    }
    drop(tx);
    let found = in_order(&files, name, &rx, go_on);
    // nobody waits for the threads: one that is still opening a file ends after it
    over.store(true, Ordering::Relaxed);
    Ok(found)
}

/// Put together what the threads of a search found, file by file in their order, until there is enough or `go_on` ends it.
fn in_order(
    files: &[PathBuf],
    name: &dyn Fn(&Path) -> String,
    rx: &mpsc::Receiver<(usize, Looked)>,
    go_on: GoOn,
) -> Found {
    let mut found = Found::default();
    // what came before its turn
    let mut early = std::collections::HashMap::new();
    for (i, f) in files.iter().enumerate() {
        let looked = loop {
            if !go_on(i, files.len()) {
                found.ended = Some((i, files.len()));
                return found;
            }
            if let Some(looked) = early.remove(&i) {
                break looked;
            }
            match rx.recv_timeout(SEARCH_ASKS_EVERY) {
                Ok((at, looked)) => {
                    early.insert(at, looked);
                }
                Err(RecvTimeoutError::Timeout) => {}
                // a thread broke off with this file
                Err(RecvTimeoutError::Disconnected) => break Looked::default(),
            }
        };
        if looked.too_big {
            found.passed.push(name(f));
        }
        if looked.lines.is_empty() {
            continue;
        }
        let path = name(f);
        for (line, text) in looked.lines {
            if found.hits.len() == SEARCH_MAX_HITS {
                found.more = true;
                return found;
            }
            found.hits.push(Hit { path: path.clone(), line, text });
        }
    }
    found
}

/// What one file holds: the matching lines, one more than a search shows at most.
#[derive(Default)]
struct Looked {
    lines: Vec<(usize, String)>,
    too_big: bool,
}

fn look_into(f: &Path, q: &regex::Regex, over: &AtomicBool) -> Looked {
    let mut found = Looked::default();
    let Ok(file) = std::fs::File::open(f) else { return found };
    let mut lines = Lines::new(BufReader::with_capacity(64 << 10, file));
    // a NUL at its start tells a binary file, however big it is
    if !lines.from.fill_buf().is_ok_and(|start| !start.contains(&0)) {
        return found;
    }
    if f.metadata().is_ok_and(|m| m.len() > SEARCHED_MAX_BYTES) {
        found.too_big = true;
        return found;
    }
    let (mut line, mut at) = (Vec::new(), 0);
    while let Ok(Some(_)) = lines.next(&mut line, FILE_MAX_BYTES as usize) {
        at += 1;
        if over.load(Ordering::Relaxed) || found.lines.len() > SEARCH_MAX_HITS {
            break;
        }
        let Ok(l) = std::str::from_utf8(&line) else { continue };
        if q.is_match(l.trim_end_matches(['\r', '\n'])) {
            found.lines.push((at, l.trim().chars().take(200).collect()));
        }
    }
    if lines.nul {
        found.lines.clear();
    }
    found
}

fn collect_files(dir: &Path, out: &mut Vec<PathBuf>, go_on: GoOn) {
    if dir.is_file() {
        out.push(dir.to_path_buf());
        return;
    }
    if !go_on(0, out.len()) {
        return;
    }
    for e in std::fs::read_dir(dir).into_iter().flatten().filter_map(|e| e.ok()) {
        let n = e.file_name().to_string_lossy().into_owned();
        if n.starts_with('.') || SKIP.contains(&n.as_str()) {
            continue;
        }
        match e.file_type() {
            Ok(t) if t.is_dir() => collect_files(&e.path(), out, go_on),
            Ok(t) if t.is_file() => out.push(e.path()),
            _ => {}
        }
    }
}

/// An edit worked out but not written: the new text and a unified diff to approve.
#[derive(Debug, PartialEq)]
pub struct Edit {
    pub path: PathBuf,
    pub rel: String,
    pub before: Option<String>,
    pub after: String,
    pub diff: String,
    pub added: usize,
    pub removed: usize,
}

/// Why an edit found no file: it says so, names the files of the same kind beside it (the model often half-remembers a
/// name), and says how to create one.
fn missing(path: &Path, rel: &str) -> String {
    let ext = path.extension();
    let mut near: Vec<String> = path
        .parent()
        .and_then(|d| std::fs::read_dir(d).ok())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_file() && e.path().extension() == ext)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    near.sort();
    near.truncate(5);
    let beside = if near.is_empty() { String::new() } else { format!(" Files like it there: {}.", near.join(", ")) };
    format!("{rel} does not exist.{beside} To create a file, use write.")
}

/// Where `old` is in `text`, as byte ranges. The model is shown lines without their endings, so CRLF and LF count as
/// the same.
fn places(text: &str, old: &str) -> Vec<std::ops::Range<usize>> {
    let flat = text.replace("\r\n", "\n");
    // where in `flat` a line ending lost its CR
    let cuts: Vec<usize> = text.match_indices("\r\n").enumerate().map(|(n, (at, _))| at - n).collect();
    let real = |at: usize| at + cuts.partition_point(|cut| *cut < at);
    let old = old.replace("\r\n", "\n");
    flat.match_indices(&old).map(|(at, _)| real(at)..real(at + old.len())).collect()
}

/// `new` with CRLF endings when the first line of `like` has one, else as it is.
fn endings_like(new: &str, like: &str) -> String {
    match like.split_once('\n') {
        Some((line, _)) if line.ends_with('\r') => new.replace("\r\n", "\n").replace('\n', "\r\n"),
        _ => new.to_string(),
    }
}

/// Plan a change to `rel_path`. With `old` (which must occur exactly once), replace it by `new`; with none, write
/// `new` as the whole file: a new one, or all of an existing one (the diff shows every line that changes). A file that
/// is there keeps its line endings and its byte order mark.
pub fn plan_edit(root: &Path, rel_path: &str, old: Option<&str>, new: &str) -> Result<Edit, String> {
    let path = resolve(root, rel_path)?;
    let (before, after) = match old {
        None if path.exists() => {
            let text = text_of(&path, rel_path)?;
            let mark = if text.starts_with(BOM) && !new.starts_with(BOM) { BOM } else { "" };
            let after = format!("{mark}{}", endings_like(new, &text));
            (Some(text), after)
        }
        None => (None, new.to_string()),
        Some(old) => {
            if !path.exists() {
                return Err(missing(&path, rel_path));
            }
            if old == new {
                return Err(format!("{rel_path} already says that: old and new are the same"));
            }
            if old.is_empty() {
                return Err(format!(
                    "old is empty: give the text to replace in {rel_path}. To write the whole file, use write."
                ));
            }
            let text = text_of(&path, rel_path)?;
            let found = places(&text, old);
            match found.as_slice() {
                [at] => {
                    let was = &text[at.clone()];
                    let new = endings_like(new, if was.contains('\n') { was } else { &text });
                    let after = format!("{}{new}{}", &text[..at.start], &text[at.end..]);
                    (Some(text), after)
                }
                [] => {
                    return Err(format!(
                        "old is not in {rel_path}: read the file and copy the text exactly, whitespace included"
                    ));
                }
                many => {
                    let line = |at: &std::ops::Range<usize>| (text[..at.start].matches('\n').count() + 1).to_string();
                    let at = many.iter().take(10).map(line).collect::<Vec<_>>().join(", ");
                    return Err(format!(
                        "old appears {} times in {rel_path}, at lines {at}: include more of the surrounding lines so it matches once",
                        many.len()
                    ));
                }
            }
        }
    };
    let d = similar::TextDiff::from_lines(before.as_deref().unwrap_or(""), &after);
    let (mut added, mut removed) = (0, 0);
    for c in d.iter_all_changes() {
        match c.tag() {
            similar::ChangeTag::Insert => added += 1,
            similar::ChangeTag::Delete => removed += 1,
            similar::ChangeTag::Equal => {}
        }
    }
    let diff =
        d.unified_diff().context_radius(3).header(&format!("a/{rel_path}"), &format!("b/{rel_path}")).to_string();
    Ok(Edit { path, rel: rel_path.to_string(), before, after, diff, added, removed })
}

/// Write a planned edit, if the file is still as it was when planned.
pub fn apply_edit(e: &Edit) -> Result<(), String> {
    let now = match std::fs::read_to_string(&e.path) {
        Ok(text) => Some(text),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => return Err(format!("{}: {err}", e.rel)),
    };
    if now != e.before {
        return Err(format!("{} changed since the edit was proposed: ask again", e.rel));
    }
    if let Some(dir) = e.path.parent() {
        std::fs::create_dir_all(dir).map_err(|err| format!("{}: {err}", e.rel))?;
    }
    write_project_file(e).map_err(|err| format!("{}: {err}", e.rel))
}

/// New files follow the workspace's normal creation policy. Replacements keep ordinary
/// permissions even when the current umask is stricter than the original author's.
fn write_project_file(e: &Edit) -> std::io::Result<()> {
    use std::io::Write;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    let mut builder = tempfile::Builder::new();
    builder.prefix(".basalt-");
    #[cfg(unix)]
    if e.before.is_none() {
        builder.permissions(std::fs::Permissions::from_mode(0o666));
    }
    let mut tmp = builder.tempfile_in(e.path.parent().unwrap_or(Path::new(".")))?;
    tmp.write_all(e.after.as_bytes())?;
    #[cfg(unix)]
    if e.before.is_some() {
        let mode = e.path.metadata()?.permissions().mode() & 0o777;
        tmp.as_file().set_permissions(std::fs::Permissions::from_mode(mode))?;
    }
    tmp.persist(&e.path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAX: usize = 64 << 10;

    fn search(root: &Path, rel_dir: &str, query: &str, literal: bool) -> Result<Found, String> {
        super::search(root, rel_dir, query, literal, 8, &|_, _| true)
    }

    fn folder() -> tempfile::TempDir {
        // On macOS /var is a symlink. The simulated WinFsp volume rejects symlink ancestors.
        let d = tempfile::tempdir_in(basalt_common::realpath::real_path(&std::env::temp_dir()).unwrap()).unwrap();
        std::fs::create_dir_all(d.path().join("src/charts")).unwrap();
        std::fs::create_dir_all(d.path().join("node_modules/x")).unwrap();
        std::fs::write(d.path().join("src/charts/bench.ts"), "const a = 1;\nlegend: top\nconst b = 2;\n").unwrap();
        std::fs::write(d.path().join("node_modules/x/i.js"), "legend").unwrap();
        std::fs::write(d.path().join("logo.png"), [0u8, 1, 2]).unwrap();
        d
    }

    #[test]
    fn paths_stay_inside_the_folder() {
        let d = folder();
        assert!(resolve(d.path(), "src/charts/bench.ts").is_ok());
        assert!(resolve(d.path(), "src/new/file.ts").is_ok());
        assert!(resolve(d.path(), "../etc/passwd").is_err());
        assert!(resolve(d.path(), "/etc/passwd").is_err());
        assert!(resolve(d.path(), "src/../../x").is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/etc", d.path().join("out")).unwrap();
            assert!(resolve(d.path(), "out/passwd").unwrap_err().contains("outside"));
        }
    }

    /// A canonicalizer that fails like a WinFsp drive, with the fallback on.
    fn winfsp(p: &Path) -> std::io::Result<PathBuf> {
        basalt_common::realpath::real_path_with(p, |_| Err(std::io::Error::from_raw_os_error(1005)), true)
    }

    #[test]
    fn paths_stay_inside_a_folder_the_volume_cannot_canonicalize() {
        let d = folder();
        let ok = resolve_with(d.path(), "src/charts/bench.ts", &winfsp).unwrap();
        assert_eq!(ok, d.path().join("src/charts/bench.ts"));
        assert!(resolve_with(d.path(), "src/new/file.ts", &winfsp).is_ok());
        assert!(resolve_with(d.path(), "../etc/passwd", &winfsp).is_err());
        assert!(resolve_with(d.path(), "src/../../x", &winfsp).is_err());
        // a root that is itself reached through dots still contains its files
        let dotted = d.path().join("src/..");
        assert!(resolve_with(&dotted, "logo.png", &winfsp).is_ok());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/etc", d.path().join("out")).unwrap();
            assert!(resolve_with(d.path(), "out/passwd", &winfsp).is_err());
            assert!(resolve_with(d.path(), "out", &winfsp).is_err());
        }
    }

    #[test]
    fn reads_numbered_lines_and_refuses_binaries() {
        let d = folder();
        let r = read(d.path(), "src/charts/bench.ts", 2, Some(1), MAX).unwrap();
        assert_eq!((r.text.as_str(), r.from, r.lines, r.total, r.next), ("2\tlegend: top", 2, 1, 3, None));
        assert!(read(d.path(), "logo.png", 1, None, MAX).unwrap_err().contains("binary"));
        assert!(read(d.path(), "src", 1, None, MAX).unwrap_err().contains("folder"));
        assert_eq!(
            read(d.path(), "src/charts/bench.ts", 9, None, MAX).unwrap_err(),
            "src/charts/bench.ts has 3 lines, so none from 9 on"
        );
        std::fs::write(d.path().join("latin.txt"), b"caf\xe9\n").unwrap();
        assert!(read(d.path(), "latin.txt", 1, None, MAX).unwrap_err().contains("not UTF-8"));
        std::fs::write(d.path().join("empty.txt"), "").unwrap();
        assert_eq!(read(d.path(), "empty.txt", 1, None, MAX).unwrap().total, 0);
    }

    #[test]
    fn a_large_file_is_read_in_pages_that_leave_nothing_out() {
        let d = folder();
        // over the 2 MB an edit takes, with Windows line endings and a last line without one
        let all: Vec<String> = (1..=2500).map(|i| format!("entry {i} caf\u{e9} {}", "x".repeat(i % 1800))).collect();
        std::fs::write(d.path().join("huge.log"), all.join("\r\n")).unwrap();
        let (mut from, mut got, mut pages) = (1, Vec::new(), 0);
        loop {
            let r = read(d.path(), "huge.log", from, Some(100_000), 100_000).unwrap();
            assert!(r.text.len() <= 100_000 && r.lines <= READ_MAX_LINES, "{} bytes", r.text.len());
            assert_eq!((r.from, r.total), (from, 2500));
            got.extend(r.text.lines().map(|l| l.split_once('\t').unwrap().1.to_string()));
            pages += 1;
            match r.next {
                Some(n) => from = n,
                None => break,
            }
        }
        assert!(got == all, "{} lines in {pages} pages", got.len());
        // no limit given means all of it: one page has 2,000 lines at most
        std::fs::write(d.path().join("short.txt"), "x\n".repeat(2001)).unwrap();
        assert_eq!(read(d.path(), "short.txt", 1, None, MAX).unwrap().next, Some(2001));
        // the lines asked for are there: nothing to go on with
        assert_eq!(read(d.path(), "huge.log", 2000, Some(5), MAX).unwrap().next, None);
    }

    #[test]
    fn a_very_long_line_is_cut_and_says_by_how_much() {
        let d = folder();
        std::fs::write(d.path().join("min.js"), format!("{}\nshort\n", "\u{e9}a".repeat(50_000))).unwrap();
        let r = read(d.path(), "min.js", 1, None, 10_000).unwrap();
        let (long, short) = r.text.split_once('\n').unwrap();
        assert!(long.len() < 2100 && long.ends_with("more bytes on this line]"), "{}", long.len());
        assert_eq!((short, r.lines, r.next), ("2\tshort", 2, None));
        // alone it gets the whole page
        let r = read(d.path(), "min.js", 1, Some(1), 10_000).unwrap();
        assert!((9_900..10_100).contains(&r.text.len()), "{}", r.text.len());
    }

    #[test]
    fn a_search_that_stops_early_says_so_and_large_files_are_searched_too() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("many.txt"), "Legend\n".repeat(201)).unwrap();
        let f = search(d.path(), "", "legend", false).unwrap();
        assert_eq!((f.hits.len(), f.more), (200, true));
        std::fs::write(d.path().join("many.txt"), "Legend\n".repeat(200)).unwrap();
        assert!(!search(d.path(), "", "legend", false).unwrap().more, "200 of 200 is all of them");
        std::fs::write(d.path().join("app.log"), "nothing here\n".repeat(170_000) + "one FAULT\n").unwrap();
        std::fs::write(d.path().join("blob.bin"), [b"fault\n".as_slice(), &[0; 9]].concat()).unwrap();
        let f = search(d.path(), "", "fault", false).unwrap();
        assert_eq!(f.hits, [Hit { path: "app.log".into(), line: 170_001, text: "one FAULT".into() }]);
        std::fs::write(d.path().join("dump.txt"), "x\n".repeat(64 << 10)).unwrap();
        let dump = std::fs::File::options().write(true).open(d.path().join("dump.txt")).unwrap();
        dump.set_len(SEARCHED_MAX_BYTES + 1).unwrap();
        assert_eq!(search(d.path(), "", "fault", false).unwrap().passed, ["dump.txt"]);
    }

    #[test]
    fn a_search_that_is_ended_keeps_what_it_found_and_says_how_far_it_was() {
        let d = tempfile::tempdir().unwrap();
        for name in ["a.txt", "b.txt", "c.txt"] {
            std::fs::write(d.path().join(name), "legend\n").unwrap();
        }
        let asked = std::cell::RefCell::new(vec![]);
        let two = |looked: usize, of: usize| {
            asked.borrow_mut().push((looked, of));
            looked < 2
        };
        let f = super::search(d.path(), "", "legend", false, 8, &two).unwrap();
        assert_eq!(f.hits.iter().map(|h| h.path.as_str()).collect::<Vec<_>>(), ["a.txt", "b.txt"]);
        assert_eq!(f.ended, Some((2, 3)));
        // while it waits for a file it asks again with the same numbers
        let mut asked = asked.into_inner();
        asked.dedup();
        assert_eq!(asked, [(0, 0), (0, 3), (1, 3), (2, 3)], "once while listing, then before each file");
        assert_eq!(search(d.path(), "", "legend", false).unwrap().ended, None);
    }

    #[test]
    fn a_search_of_many_files_answers_in_their_order_and_stops_at_its_most() {
        let d = tempfile::tempdir().unwrap();
        let name = |i: usize| format!("{i:03}.txt");
        for i in 0..SEARCH_MAX_HITS + 50 {
            // the first ones take longest, so that later ones are done before them
            let before = "nothing here\n".repeat(if i < 8 { 20_000 } else { 0 });
            std::fs::write(d.path().join(name(i)), before + "legend\n").unwrap();
        }
        let f = super::search(d.path(), "", "legend", false, 32, &|_, _| true).unwrap();
        let paths: Vec<_> = f.hits.iter().map(|h| h.path.clone()).collect();
        assert_eq!(paths, (0..SEARCH_MAX_HITS).map(name).collect::<Vec<_>>());
        assert!(f.more && f.ended.is_none());
        assert_eq!((f.hits[0].line, f.hits[8].line), (20_001, 1));
        let one = super::search(d.path(), "", "legend", false, 1, &|_, _| true).unwrap();
        assert_eq!(one, f, "one file at a time finds the same");
    }

    #[test]
    fn a_search_reads_its_query_as_a_regular_expression() {
        let d = tempfile::tempdir().unwrap();
        let text = "let ready = init();\nif (ready && loaded) {\n  draw(items[0]);\r\n}\nscene.background = FOG;\n";
        std::fs::write(d.path().join("a.js"), text).unwrap();
        let lines = |q: &str| search(d.path(), "", q, false).unwrap().hits.iter().map(|h| h.line).collect::<Vec<_>>();
        assert_eq!(lines("init|fog"), [1, 5]);
        assert_eq!(lines(r"draw\(|scene\."), [3, 5]);
        assert_eq!(lines("if.*loaded"), [2]);
        assert_eq!(lines("^let"), [1]);
        assert_eq!(lines(r"\);$"), [1, 3], "a line ends before its CR");
        assert_eq!(lines(r"items\[0\]"), [3]);
        assert_eq!(lines("ready && loaded"), [2], "&& is text");
        let e = search(d.path(), "", "draw(", false).unwrap_err();
        assert!(e.starts_with("the query is not a valid regular expression") && e.contains("unclosed group"), "{e}");
        let literal = |q: &str| search(d.path(), "", q, true).unwrap().hits.iter().map(|h| h.line).collect::<Vec<_>>();
        assert_eq!((literal("DRAW("), literal("items[0]"), literal("init|fog")), (vec![3], vec![3], vec![]));
    }

    #[test]
    fn tree_and_search_skip_dependencies() {
        let d = folder();
        let t = tree(d.path(), "", 3).unwrap();
        let names: Vec<&str> = t.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(names, ["src", "src/charts", "src/charts/bench.ts", "logo.png"]);
        let hits = search(d.path(), "", "LEGEND", false).unwrap().hits;
        assert_eq!(hits, vec![Hit { path: "src/charts/bench.ts".into(), line: 2, text: "legend: top".into() }]);
    }

    #[test]
    fn an_edit_of_a_missing_file_names_the_files_beside_it() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("pelican-on-a-bicycle.svg"), "<svg/>").unwrap();
        std::fs::write(d.path().join("notes.md"), "x").unwrap();
        let e = plan_edit(d.path(), "pelican-bicycle.svg", Some("<svg"), "<svg ").unwrap_err();
        assert_eq!(e, "pelican-bicycle.svg does not exist. Files like it there: pelican-on-a-bicycle.svg. To create a file, use write.");
    }

    #[test]
    fn edits_replace_once_and_say_what_to_do_when_they_cannot() {
        let d = folder();
        let f = "src/charts/bench.ts";
        let e = plan_edit(d.path(), f, Some("legend: top"), "legend: bottom").unwrap();
        assert_eq!((e.added, e.removed), (1, 1));
        assert!(e.diff.contains("-legend: top\n+legend: bottom"));
        let many = plan_edit(d.path(), f, Some("const"), "let").unwrap_err();
        assert!(
            many.contains("2 times") && many.contains("lines 1, 3") && many.contains("more of the surrounding lines")
        );
        let none = plan_edit(d.path(), f, Some("nope"), "x").unwrap_err();
        assert!(none.contains("copy the text exactly, whitespace included"));
        assert!(plan_edit(d.path(), f, Some("const"), "const").unwrap_err().contains("already says that"));
        assert!(plan_edit(d.path(), f, Some(""), "x").unwrap_err().contains("use write"));
        apply_edit(&e).unwrap();
        assert!(std::fs::read_to_string(d.path().join(f)).unwrap().contains("legend: bottom"));
        assert!(apply_edit(&e).unwrap_err().contains("changed since"));
    }

    #[test]
    #[cfg(unix)]
    fn project_writes_follow_umask_and_preserve_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let d = folder();
        let path = d.path().join("tool");
        let mode = |p: &Path| p.metadata().unwrap().permissions().mode() & 0o7777;
        let regular = d.path().join("regular");
        std::fs::write(&regular, "control").unwrap();
        apply_edit(&plan_edit(d.path(), "tool", None, "initial").unwrap()).unwrap();
        assert_eq!(mode(&path), mode(&regular));
        for mask in [0o755, 0o664, 0o600] {
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mask)).unwrap();
            apply_edit(&plan_edit(d.path(), "tool", None, "old").unwrap()).unwrap();
            assert_eq!(mode(&path), mask);
            apply_edit(&plan_edit(d.path(), "tool", Some("old"), "new").unwrap()).unwrap();
            assert_eq!(mode(&path), mask);
        }
        let token = d.path().join("token");
        basalt_common::util::write_private(&token, b"secret").unwrap();
        assert_eq!(mode(&token), 0o600);
    }

    #[test]
    fn a_write_creates_or_replaces_a_whole_file() {
        let d = folder();
        let n = plan_edit(d.path(), "src/new.ts", None, "x\n").unwrap();
        assert!(n.before.is_none());
        apply_edit(&n).unwrap();
        let whole = plan_edit(d.path(), "src/new.ts", None, "y\n").unwrap();
        assert!(whole.diff.contains("-x\n+y"));
        apply_edit(&whole).unwrap();
        assert_eq!(std::fs::read_to_string(d.path().join("src/new.ts")).unwrap(), "y\n");
    }

    #[test]
    fn a_file_with_windows_line_endings_is_edited_in_place_and_keeps_them() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("hours.ini");
        let bytes = || std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, "\u{feff}name=Caf\u{e9}\r\nopen=08:00\r\nclose=17:00\r\nopen=08:00\r\n").unwrap();
        // the text as `read` shows it, over two lines
        let e =
            plan_edit(d.path(), "hours.ini", Some("open=08:00\nclose=17:00"), "open=09:00\nlunch=12:00\nclose=14:00")
                .unwrap();
        assert_eq!((e.added, e.removed), (3, 2));
        apply_edit(&e).unwrap();
        assert_eq!(bytes(), "\u{feff}name=Caf\u{e9}\r\nopen=09:00\r\nlunch=12:00\r\nclose=14:00\r\nopen=08:00\r\n");
        // one line that becomes two, and a match that starts and ends on a line ending
        apply_edit(&plan_edit(d.path(), "hours.ini", Some("lunch=12:00"), "lunch=12:00\ntea=16:00").unwrap()).unwrap();
        apply_edit(&plan_edit(d.path(), "hours.ini", Some("\ntea=16:00\n"), "\n").unwrap()).unwrap();
        assert_eq!(bytes(), "\u{feff}name=Caf\u{e9}\r\nopen=09:00\r\nlunch=12:00\r\nclose=14:00\r\nopen=08:00\r\n");
        let many = plan_edit(d.path(), "hours.ini", Some("\nopen="), "x").unwrap_err();
        assert!(many.contains("2 times") && many.contains("lines 1, 4"), "{many}");
        // the whole file written again
        apply_edit(&plan_edit(d.path(), "hours.ini", None, "name=x\nopen=10:00\n").unwrap()).unwrap();
        assert_eq!(bytes(), "\u{feff}name=x\r\nopen=10:00\r\n");
    }

    #[test]
    fn an_edit_leaves_the_other_lines_of_a_mixed_file_alone() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("mixed.txt");
        std::fs::write(&path, "a\r\nb\nc\nd\r\n").unwrap();
        apply_edit(&plan_edit(d.path(), "mixed.txt", Some("b\nc"), "b\nx\nc").unwrap()).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "a\r\nb\nx\nc\nd\r\n");
    }
}

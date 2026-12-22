//! The Basalt config file the Manager owns: checked before every write, the previous text kept in history, a diff
//! for every change and a rollback to any kept version. The text is stored as written, so a hand edit round-trips.
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::Value;

use sha2::{Digest, Sha256};

use basalt_common::util::write_atomic;

/// Whoever writes the config file holds this while it checks a revision and writes, so the two are one step.
static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub fn writing() -> std::sync::MutexGuard<'static, ()> {
    WRITING.lock().unwrap_or_else(|e| e.into_inner())
}

/// The revision of a config file: a hash of its exact bytes, so a change by hand, of one space too, is another revision.
/// A file that is not there reads as the starting config and has that text's revision.
pub fn revision(text: &str) -> String {
    Sha256::digest(text.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// Why a write did not happen.
#[derive(Debug)]
pub enum WriteError {
    Problems(Vec<Problem>),
    /// The file is no longer the revision the write was based on.
    Changed,
}

/// The engine's own JSON with line comments: `//` outside a string runs to the end of the line.
pub fn strip_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let (mut in_str, mut esc) = (false, false);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if in_str {
            out.push(c);
            if esc {
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == '"' {
                in_str = false;
            }
        } else if c == '"' {
            in_str = true;
            out.push(c);
        } else if c == '/' && chars.peek() == Some(&'/') {
            while let Some(&n) = chars.peek() {
                if n == '\n' {
                    break;
                }
                chars.next();
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[derive(Debug, Serialize, Clone, PartialEq)]
pub struct Problem {
    /// Where: a JSON pointer, or "line N" for a syntax error.
    pub at: String,
    pub message: String,
}

/// Check a config text: JSON syntax, the engine's schema when known, and that every model file exists (relative paths
/// resolve against the config file's folder, as the engine resolves them).
pub fn check(text: &str, schema: Option<&Value>, config_dir: &Path) -> Vec<Problem> {
    let value: Value = match serde_json::from_str(&strip_comments(text)) {
        Ok(v) => v,
        Err(e) => return vec![Problem { at: format!("line {}", e.line()), message: "Invalid syntax".into() }],
    };
    let mut problems = Vec::new();
    if let Some(schema) = schema {
        match jsonschema::validator_for(schema) {
            Ok(v) => {
                for err in v.iter_errors(&value) {
                    problems.push(Problem { at: err.instance_path().to_string(), message: err.to_string() });
                }
            }
            Err(e) => problems.push(Problem { at: "schema".into(), message: e.to_string() }),
        }
    }
    if let Some(models) = value.get("models").and_then(Value::as_array) {
        for (i, m) in models.iter().enumerate() {
            if let Some(file) = m.get("model").and_then(Value::as_str) {
                let p = config_dir.join(file);
                if !p.exists() {
                    problems.push(Problem {
                        at: format!("/models/{i}/model"),
                        message: format!("{} does not exist", p.display()),
                    });
                }
            }
        }
    }
    problems
}

/// A unified diff from `old` to `new`, three lines of context.
pub fn diff(old: &str, new: &str) -> String {
    similar::TextDiff::from_lines(old, new).unified_diff().context_radius(3).header("current", "new").to_string()
}

#[derive(Debug, Serialize)]
pub struct Version {
    pub id: String,
    pub time: u64,
    pub size: u64,
}

pub struct Store {
    pub path: PathBuf,
    history: PathBuf,
}

impl Store {
    pub fn new(path: PathBuf, history: PathBuf) -> Self {
        Store { path, history }
    }

    pub fn dir(&self) -> PathBuf {
        self.path.parent().map(Path::to_path_buf).unwrap_or_default()
    }

    /// The file's text; an empty starting config when there is none yet.
    pub fn read(&self) -> Result<String, String> {
        match std::fs::read_to_string(&self.path) {
            Ok(t) => Ok(t),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(EMPTY.to_string()),
            Err(e) => Err(format!("{}: {e}", self.path.display())),
        }
    }

    /// The file's text and its revision, from one read.
    pub fn read_revision(&self) -> Result<(String, String), String> {
        let text = self.read()?;
        let revision = revision(&text);
        Ok((text, revision))
    }

    /// Check and write `text`; the current file goes to history first. Refuses a text with problems, and a text based
    /// on a revision that is no longer the file's. `base` is None only for a caller that cannot name one (an older
    /// Desktop, whose protocol did not): it writes over whatever is there, as it always did.
    pub fn write(&self, text: &str, schema: Option<&Value>, base: Option<&str>) -> Result<String, WriteError> {
        let problems = check(text, schema, &self.dir());
        if !problems.is_empty() {
            return Err(WriteError::Problems(problems));
        }
        let io = |m: String| WriteError::Problems(vec![Problem { at: "file".into(), message: m }]);
        let _one_at_a_time = writing();
        if let Some(base) = base {
            if base != self.read_revision().map_err(io)?.1 {
                return Err(WriteError::Changed);
            }
        }
        let id = self.keep_current().map_err(io)?;
        write_atomic(&self.path, text.as_bytes()).map_err(io)?;
        Ok(id)
    }

    /// Make a change to the file as it is: `make` is given the text and the new text comes back. A write that finds the
    /// file changed meanwhile (by hand, or by another writer) reads it again and makes the change on that, a few times.
    pub fn change(
        &self,
        schema: Option<&Value>,
        make: impl Fn(&str) -> Result<String, String>,
    ) -> Result<String, WriteError> {
        let problem = |at: &str, m: String| WriteError::Problems(vec![Problem { at: at.into(), message: m }]);
        for _ in 0..3 {
            let (current, base) = self.read_revision().map_err(|m| problem("file", m))?;
            let text = make(&current).map_err(|m| problem("", m))?;
            match self.write(&text, schema, Some(&base)) {
                Err(WriteError::Changed) => continue,
                done => return done,
            }
        }
        Err(WriteError::Changed)
    }

    /// Copy the current file into history; returns its id (the time in milliseconds), or "" when there is no file.
    fn keep_current(&self) -> Result<String, String> {
        let current = match std::fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(String::new()),
            Err(e) => return Err(format!("{}: {e}", self.path.display())),
        };
        std::fs::create_dir_all(&self.history).map_err(|e| format!("{}: {e}", self.history.display()))?;
        let mut ms =
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
        while self.history.join(format!("{ms}.json")).exists() {
            ms += 1;
        }
        let id = ms.to_string();
        write_atomic(&self.history.join(format!("{id}.json")), &current)?;
        Ok(id)
    }

    pub fn history(&self) -> Vec<Version> {
        let mut out: Vec<Version> = std::fs::read_dir(&self.history)
            .into_iter()
            .flatten()
            .filter_map(|e| e.ok())
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                let id = name.strip_suffix(".json")?.to_string();
                let ms: u64 = id.parse().ok()?;
                Some(Version { id, time: ms / 1000, size: e.metadata().map(|m| m.len()).unwrap_or(0) })
            })
            .collect();
        out.sort_by(|a, b| b.id.cmp(&a.id));
        out
    }

    pub fn version(&self, id: &str) -> Result<String, String> {
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) {
            return Err(format!("no config version {id}"));
        }
        std::fs::read_to_string(self.history.join(format!("{id}.json"))).map_err(|_| format!("no config version {id}"))
    }

    /// Restore a kept version. The file it replaces is kept too, so a rollback can be rolled back.
    pub fn rollback(&self, id: &str, schema: Option<&Value>, base: Option<&str>) -> Result<String, WriteError> {
        let text =
            self.version(id).map_err(|m| WriteError::Problems(vec![Problem { at: "history".into(), message: m }]))?;
        self.write(&text, schema, base)
    }
}

pub const EMPTY: &str = "{\n  \"version\": 2,\n  \"models\": []\n}\n";

#[cfg(test)]
mod tests {
    use super::*;

    fn schema() -> Value {
        serde_json::json!({
            "type": "object", "required": ["models"], "additionalProperties": false,
            "properties": {"version": {"type": "integer"}, "models": {"type": "array"}, "server": {"type": "object"}}
        })
    }

    #[test]
    fn comments_are_stripped_outside_strings() {
        let t = "{\n // note\n \"a\": \"http://x//y\" // tail\n}";
        let v: Value = serde_json::from_str(&strip_comments(t)).unwrap();
        assert_eq!(v["a"], "http://x//y");
    }

    #[test]
    fn check_names_syntax_schema_and_missing_files() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(check("{\n\"models\": [,]}", None, dir.path())[0].at, "line 2");
        assert_eq!(check("{\"a\": \"x\ty\"}", None, dir.path())[0].message, "Invalid syntax");
        let p = check(r#"{"models": [], "modles": 1}"#, Some(&schema()), dir.path());
        assert_eq!(p.len(), 1);
        assert!(p[0].message.contains("modles"));
        let p = check(r#"{"models": [{"model": "nope.basalt"}]}"#, Some(&schema()), dir.path());
        assert_eq!(p[0].at, "/models/0/model");
        std::fs::write(dir.path().join("yes.basalt"), b"").unwrap();
        assert!(check(r#"{"models": [{"model": "yes.basalt"}]}"#, Some(&schema()), dir.path()).is_empty());
    }

    #[test]
    fn writes_keep_history_and_roll_back() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("basalt_config.json"), dir.path().join("hist"));
        assert_eq!(store.read().unwrap(), EMPTY);
        let first = "{\"models\": [], \"version\": 2} // mine\n";
        assert_eq!(store.write(first, Some(&schema()), None).unwrap(), "");
        let second = "{\"models\": [], \"version\": 2, \"server\": {\"port\": 18080}}\n";
        let id = store.write(second, Some(&schema()), None).unwrap();
        assert_eq!(store.read().unwrap(), second);
        assert_eq!(store.version(&id).unwrap(), first);
        assert!(diff(first, second).contains("+{\"models\": [], \"version\": 2, \"server\""));
        store.rollback(&id, Some(&schema()), None).unwrap();
        assert_eq!(store.read().unwrap(), first, "rollback restores the text byte for byte");
        assert_eq!(store.history().len(), 2);
        assert!(store.write("{\"bad\": 1}", Some(&schema()), None).is_err());
        assert_eq!(store.read().unwrap(), first, "a refused write leaves the file alone");
        assert!(store.version("../x").is_err());
    }

    #[test]
    fn a_write_names_the_revision_it_is_based_on_and_a_hand_edit_is_never_written_over() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("basalt_config.json"), dir.path().join("hist"));
        let (text, start) = store.read_revision().unwrap();
        assert_eq!(text, EMPTY);
        assert_eq!(start, revision(EMPTY), "no file reads as the starting config");
        let mine = "{\"models\": []}\n";
        store.write(mine, Some(&schema()), Some(&start)).unwrap();
        let (_, saved) = store.read_revision().unwrap();
        assert_eq!(saved, revision(mine));
        // the same JSON with one space more is another revision
        std::fs::write(&store.path, "{\"models\": []} \n").unwrap();
        assert_ne!(store.read_revision().unwrap().1, saved);
        let refused = store.write("{\"models\": [], \"version\": 2}\n", Some(&schema()), Some(&saved));
        assert!(matches!(refused, Err(WriteError::Changed)));
        assert_eq!(std::fs::read_to_string(&store.path).unwrap(), "{\"models\": []} \n");
        assert!(store.history().is_empty(), "a refused write keeps nothing");
        // written on what is there now, it goes through and keeps the hand edit in history
        let (_, now) = store.read_revision().unwrap();
        store.write("{\"models\": [], \"version\": 2}\n", Some(&schema()), Some(&now)).unwrap();
        assert_eq!(store.history().len(), 1);
        let (_, after) = store.read_revision().unwrap();
        std::fs::write(&store.path, "{\"models\": [], \"by\": \"hand\"}\n").unwrap();
        let refused = store.rollback(&store.history()[0].id, Some(&schema()), Some(&after));
        assert!(matches!(refused, Err(WriteError::Changed)));
    }

    #[test]
    fn a_manager_side_change_is_made_again_on_the_file_a_hand_edit_left() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("basalt_config.json"), dir.path().join("hist"));
        std::fs::write(&store.path, "{\"models\": []}\n").unwrap();
        let tries = std::cell::Cell::new(0);
        let wrote = store.change(Some(&schema()), |current| {
            tries.set(tries.get() + 1);
            if tries.get() == 1 {
                // the user saves the file by hand while the change is being made
                std::fs::write(&store.path, "{\"models\": [], \"server\": {\"port\": 18080}}\n").unwrap();
            }
            let mut value: Value = serde_json::from_str(current).unwrap();
            value["version"] = serde_json::json!(2);
            Ok(serde_json::to_string(&value).unwrap() + "\n")
        });
        assert!(wrote.is_ok(), "{wrote:?}");
        assert_eq!(tries.get(), 2);
        let now: Value = serde_json::from_str(&std::fs::read_to_string(&store.path).unwrap()).unwrap();
        assert_eq!((now["version"].clone(), now["server"]["port"].clone()), (2.into(), 18080.into()));
        // a file that never settles is refused rather than written over
        let busy = store.change(Some(&schema()), |current| {
            std::fs::write(&store.path, format!("{current} ")).unwrap();
            Ok(current.to_owned())
        });
        assert!(matches!(busy, Err(WriteError::Changed)));
    }
}

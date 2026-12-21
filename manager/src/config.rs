//! The Basalt config file the Manager owns: checked before every write, the previous text kept in history, a diff
//! for every change and a rollback to any kept version. The text is stored as written, so a hand edit round-trips.
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::Value;

use basalt_common::util::write_atomic;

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

    /// Check and write `text`; the current file goes to history first. Refuses a text with problems.
    pub fn write(&self, text: &str, schema: Option<&Value>) -> Result<String, Vec<Problem>> {
        let problems = check(text, schema, &self.dir());
        if !problems.is_empty() {
            return Err(problems);
        }
        let io = |m: String| vec![Problem { at: "file".into(), message: m }];
        let id = self.keep_current().map_err(io)?;
        write_atomic(&self.path, text.as_bytes()).map_err(io)?;
        Ok(id)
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
    pub fn rollback(&self, id: &str, schema: Option<&Value>) -> Result<String, Vec<Problem>> {
        let text = self.version(id).map_err(|m| vec![Problem { at: "history".into(), message: m }])?;
        self.write(&text, schema)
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
        assert_eq!(store.write(first, Some(&schema())).unwrap(), "");
        let second = "{\"models\": [], \"version\": 2, \"server\": {\"port\": 18080}}\n";
        let id = store.write(second, Some(&schema())).unwrap();
        assert_eq!(store.read().unwrap(), second);
        assert_eq!(store.version(&id).unwrap(), first);
        assert!(diff(first, second).contains("+{\"models\": [], \"version\": 2, \"server\""));
        store.rollback(&id, Some(&schema())).unwrap();
        assert_eq!(store.read().unwrap(), first, "rollback restores the text byte for byte");
        assert_eq!(store.history().len(), 2);
        assert!(store.write("{\"bad\": 1}", Some(&schema())).is_err());
        assert_eq!(store.read().unwrap(), first, "a refused write leaves the file alone");
        assert!(store.version("../x").is_err());
    }
}

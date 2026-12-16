//! A change to one block of a Basalt config: a model entry, named by its pack file, or the top-level `engine` or
//! `server` block. What Salty's suggest_config tool proposes and what the app's Save to config applies. `target` names
//! the block, `alias` an entry's new alias, `changes` the keys to set (null removes one). Applying it rewrites that
//! block's text only: every other byte of the file, comment lines included, stays as it was.
use serde_json::{Map, Value};
use std::ops::Range;

/// The top-level blocks a suggestion may target besides the model entries; one that is missing is created.
pub const BLOCKS: [&str; 2] = ["engine", "server"];

/// The pack files the config's model entries name, each once, in config order: with [`BLOCKS`], every target.
pub fn files(models: &[Value]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for m in models {
        if let Some(f) = m["model"].as_str().filter(|f| !f.is_empty()) {
            if !out.iter().any(|x| x == f) {
                out.push(f.to_string());
            }
        }
    }
    out
}

/// An edit applied to a config file.
#[derive(Debug, PartialEq)]
pub struct Applied {
    /// The whole file with only the target block rewritten.
    pub text: String,
    /// The target block as it would read.
    pub block: Value,
    /// For an engine edit, the entries (alias, else pack file) that set one of the changed keys themselves; an entry's
    /// own value wins over the engine block, so the change does not reach them.
    pub own: Vec<String>,
}

/// Apply `edit` to the config file `source`. Refuses an edit with no target, a pack file no entry or several entries
/// use, an alias on the engine or server block, `model` or `alias` among an entry's changes, or no change at all.
pub fn apply(source: &str, edit: &Value) -> Result<Applied, String> {
    let target = edit["target"].as_str().unwrap_or("");
    if target.is_empty() {
        return Err("The suggestion names no target.".into());
    }
    let alias = match &edit["alias"] {
        Value::Null => None,
        Value::String(a) if !a.trim().is_empty() => Some(a.trim().to_string()),
        _ => return Err("The suggested alias is empty.".into()),
    };
    let empty = Map::new();
    let changes = match &edit["changes"] {
        Value::Null => &empty,
        Value::Object(c) => c,
        _ => return Err("The suggested changes are not a set of keys.".into()),
    };
    if alias.is_none() && changes.is_empty() {
        return Err("The suggestion changes nothing.".into());
    }
    let (text, cfg) = parse(source)?;
    let root = Scan::new(&text).root()?;
    let (old, at) = if BLOCKS.contains(&target) {
        if alias.is_some() {
            return Err(format!("Only a model entry has an alias; the {target} block takes changes only."));
        }
        let old = &cfg[target];
        if !old.is_null() && !old.is_object() {
            return Err(format!("The {target} block is not an object. Check the config."));
        }
        (old.clone(), root.member(target).map(|m| m.value.clone()))
    } else {
        if changes.contains_key("model") || changes.contains_key("alias") {
            return Err("A suggestion cannot change an entry's model file, and renames go in its alias.".into());
        }
        let models = match &cfg["models"] {
            Value::Array(m) => m.as_slice(),
            Value::Null => &[],
            _ => return Err("The config's models is not a list. Check the config.".into()),
        };
        let found: Vec<usize> =
            models.iter().enumerate().filter(|(_, m)| m["model"] == target).map(|(i, _)| i).collect();
        let i = match found[..] {
            [i] => i,
            [] => return Err(format!("The config has no model with the file “{target}”.")),
            _ => {
                return Err(format!("{} entries use the file “{target}”. Edit the config to choose one.", found.len()));
            }
        };
        if !models[i].is_object() {
            return Err(format!("The entry for “{target}” is not an object. Check the config."));
        }
        let span = root.member("models").and_then(|m| Scan::new(&text).elements(m.value.start).ok()?.get(i).cloned());
        (models[i].clone(), Some(span.ok_or("The config's models list could not be read. Check the config.")?))
    };
    let mut new = old.as_object().cloned().unwrap_or_default();
    if let Some(a) = alias {
        new.insert("alias".into(), Value::String(a));
    }
    for (key, value) in changes {
        if value.is_null() {
            new.remove(key);
        } else {
            new.insert(key.clone(), value.clone());
        }
    }
    let new = Value::Object(new);
    // a missing block reads as an empty one: removing a key it does not have changes nothing
    if new == old || (old.is_null() && new == Value::Object(Map::new())) {
        return Err(format!("The suggestion changes nothing: the {} already reads so.", what(target)));
    }
    let text = match at {
        Some(span) => {
            let multi = text[span.clone()].contains('\n');
            format!("{}{}{}", &text[..span.start], render(&new, indent(&text, span.start), multi), &text[span.end..])
        }
        None => insert(&text, &root, target, &new),
    };
    let own = match target {
        "engine" => cfg["models"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|m| changes.keys().any(|k| !m[k].is_null()))
            .map(|m| m["alias"].as_str().or(m["model"].as_str()).unwrap_or("").to_string())
            .filter(|n| !n.is_empty())
            .collect(),
        _ => Vec::new(),
    };
    Ok(Applied { text, block: new, own })
}

/// How the tool result and the card name a target's block: "engine block", "entry for Qwen4.basalt".
pub fn what(target: &str) -> String {
    if BLOCKS.contains(&target) {
        format!("{target} block")
    } else {
        format!("entry for {}", target.rsplit(['/', '\\']).next().unwrap_or(target))
    }
}

/// The file as JSON, its whole-line `//` comments left out (as the engine reads it); an empty file is an empty object,
/// written after its comments.
fn parse(source: &str) -> Result<(String, Value), String> {
    let body = source.lines().filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
    if body.trim().is_empty() {
        let mut text = source.to_string();
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str("{}\n");
        return Ok((text, Value::Object(Map::new())));
    }
    let v: Value = serde_json::from_str(&body).map_err(|e| format!("The config file is not valid JSON: {e}"))?;
    if !v.is_object() {
        return Err("The config file is not a JSON object.".into());
    }
    Ok((source.to_string(), v))
}

/// The leading whitespace of the line holding byte `at`.
fn indent(text: &str, at: usize) -> &str {
    let start = text[..at].rfind('\n').map_or(0, |n| n + 1);
    let line = &text[start..];
    &line[..line.len() - line.trim_start().len()]
}

/// A block as the file writes it: pretty, its later lines at the indent of the line it starts on, or on one line
/// when the value it replaces was.
fn render(v: &Value, indent: &str, multi: bool) -> String {
    if multi {
        serde_json::to_string_pretty(v).unwrap_or_default().replace('\n', &format!("\n{indent}"))
    } else {
        one_line(v)
    }
}

fn one_line(v: &Value) -> String {
    match v {
        Value::Object(m) if !m.is_empty() => {
            let items: Vec<String> =
                m.iter().map(|(k, x)| format!("{}: {}", Value::from(k.as_str()), one_line(x))).collect();
            format!("{{ {} }}", items.join(", "))
        }
        Value::Array(a) if !a.is_empty() => format!("[{}]", a.iter().map(one_line).collect::<Vec<_>>().join(", ")),
        x => x.to_string(),
    }
}

/// A new top-level block: engine before the models list, server after it, as the docs write a config; with no models,
/// after the last member.
fn insert(text: &str, root: &Object, target: &str, v: &Value) -> String {
    let multi = text[root.span.clone()].contains('\n');
    let key = Value::from(target);
    match (target, root.member("models"), root.members.last()) {
        ("engine", Some(m), _) => {
            let ind = indent(text, m.key);
            let sep = if multi { format!("\n{ind}") } else { " ".into() };
            format!("{}{key}: {},{sep}{}", &text[..m.key], render(v, ind, multi), &text[m.key..])
        }
        (_, Some(m), _) | (_, None, Some(m)) => {
            let ind = indent(text, m.key);
            let sep = if multi { format!("\n{ind}") } else { " ".into() };
            let at = m.value.end;
            format!("{},{sep}{key}: {}{}", &text[..at], render(v, ind, multi), &text[at..])
        }
        (_, None, None) => {
            let outer = indent(text, root.span.start);
            let ind = format!("{outer}  ");
            let at = root.span.start + 1;
            format!("{}\n{ind}{key}: {}\n{outer}{}", &text[..at], render(v, &ind, true), &text[root.span.end - 1..])
        }
    }
}

/// One `"key": value` of an object: where its key starts and its value's bytes.
#[derive(Clone, Debug)]
struct Member {
    name: String,
    key: usize,
    value: Range<usize>,
}

/// An object's members in file order and its own bytes, braces included.
struct Object {
    members: Vec<Member>,
    span: Range<usize>,
}

impl Object {
    /// The member the engine reads: the last one with that key, as a JSON parser keeps.
    fn member(&self, name: &str) -> Option<&Member> {
        self.members.iter().rev().find(|m| m.name == name)
    }
}

/// Byte positions in JSON text that may hold `//` comment lines: just enough to find one value and replace it. The
/// text has already parsed as JSON, so the scan only has to keep strings apart from structure.
struct Scan<'a> {
    src: &'a str,
    s: &'a [u8],
    i: usize,
}

impl<'a> Scan<'a> {
    fn new(src: &'a str) -> Self {
        Scan { src, s: src.as_bytes(), i: 0 }
    }

    fn bad(&self) -> String {
        "The config file could not be read. Check the config.".into()
    }

    fn skip(&mut self) {
        loop {
            while self.i < self.s.len() && self.s[self.i].is_ascii_whitespace() {
                self.i += 1;
            }
            if !self.s[self.i..].starts_with(b"//") {
                return;
            }
            while self.i < self.s.len() && self.s[self.i] != b'\n' {
                self.i += 1;
            }
        }
    }

    fn expect(&mut self, c: u8) -> Result<(), String> {
        self.skip();
        if self.s.get(self.i) != Some(&c) {
            return Err(self.bad());
        }
        self.i += 1;
        Ok(())
    }

    fn string(&mut self) -> Result<(), String> {
        self.expect(b'"')?;
        while self.i < self.s.len() {
            match self.s[self.i] {
                b'\\' => self.i += 2,
                b'"' => {
                    self.i += 1;
                    return Ok(());
                }
                _ => self.i += 1,
            }
        }
        Err(self.bad())
    }

    /// Skip one value; answers its bytes.
    fn value(&mut self) -> Result<Range<usize>, String> {
        self.skip();
        let start = self.i;
        match self.s.get(self.i) {
            None => return Err(self.bad()),
            Some(b'"') => self.string()?,
            Some(b'{' | b'[') => {
                let mut depth = 0usize;
                loop {
                    self.skip();
                    match self.s.get(self.i) {
                        None => return Err(self.bad()),
                        Some(b'"') => self.string()?,
                        Some(b'{' | b'[') => {
                            depth += 1;
                            self.i += 1;
                        }
                        Some(b'}' | b']') => {
                            depth -= 1;
                            self.i += 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        Some(_) => self.i += 1,
                    }
                }
            }
            Some(_) => {
                while self.i < self.s.len()
                    && !matches!(self.s[self.i], b',' | b'}' | b']')
                    && !self.s[self.i].is_ascii_whitespace()
                {
                    self.i += 1;
                }
            }
        }
        Ok(start..self.i)
    }

    /// The object the file holds.
    fn root(mut self) -> Result<Object, String> {
        self.skip();
        let start = self.i;
        self.expect(b'{')?;
        let mut members = Vec::new();
        loop {
            self.skip();
            if self.s.get(self.i) == Some(&b'}') {
                self.i += 1;
                return Ok(Object { members, span: start..self.i });
            }
            let key = self.i;
            self.string()?;
            let name: String = serde_json::from_str(&self.src[key..self.i]).map_err(|_| self.bad())?;
            self.expect(b':')?;
            let value = self.value()?;
            members.push(Member { name, key, value });
            self.skip();
            if self.s.get(self.i) == Some(&b',') {
                self.i += 1;
            }
        }
    }

    /// The bytes of each element of the array at `start`.
    fn elements(mut self, start: usize) -> Result<Vec<Range<usize>>, String> {
        self.i = start;
        self.expect(b'[')?;
        let mut out = Vec::new();
        loop {
            self.skip();
            if self.s.get(self.i) == Some(&b']') {
                return Ok(out);
            }
            out.push(self.value()?);
            self.skip();
            if self.s.get(self.i) == Some(&b',') {
                self.i += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A config as the docs write one, with a comment line and entries on one line each.
    const SRC: &str = r#"// managed by Basalt Desktop
{
  "version": 2,
  "engine": {
    "conversation-cache-disk-mib": 32768
  },
  "models": [
    { "alias": "qwen4", "model": "/m/Qwen4.basalt", "max-context": 262144, "kv": "fp8", "idle-sleep": 60 },
    { "alias": "coder", "model": "/m/Coder.basalt" },
    { "alias": "a", "model": "/m/Shared.basalt" },
    { "alias": "b", "model": "/m/Shared.basalt" }
  ]
}
"#;

    fn ok(src: &str, edit: Value) -> Applied {
        apply(src, &edit).unwrap_or_else(|e| panic!("{edit}: {e}"))
    }

    fn cfg(text: &str) -> Value {
        parse(text).unwrap().1
    }

    #[test]
    fn files_are_the_entries_packs_once_each() {
        let models = cfg(SRC)["models"].as_array().unwrap().clone();
        assert_eq!(files(&models), ["/m/Qwen4.basalt", "/m/Coder.basalt", "/m/Shared.basalt"]);
        assert!(files(&[json!({"alias": "x"})]).is_empty());
    }

    #[test]
    fn a_rename_lands_on_the_entry_with_that_file_and_only_its_line_changes() {
        let edit = json!({"target": "/m/Qwen4.basalt", "alias": "Qwen4-35B-A3B", "changes": {"max-context": 1048576, "kv": "int8", "idle-sleep": null}});
        let a = ok(SRC, edit);
        let want = json!({"alias": "Qwen4-35B-A3B", "model": "/m/Qwen4.basalt", "max-context": 1048576, "kv": "int8"});
        assert_eq!(a.block, want);
        assert_eq!(cfg(&a.text)["models"][0], want);
        let before: Vec<&str> = SRC.lines().collect();
        let after: Vec<&str> = a.text.lines().collect();
        assert_eq!(before.len(), after.len());
        let changed: Vec<usize> = (0..before.len()).filter(|&i| before[i] != after[i]).collect();
        assert_eq!(changed, [7]);
        let line = after[7].trim().trim_end_matches(',');
        assert!(line.starts_with("{ \"") && line.ends_with(" }"), "{line}");
        assert_eq!(serde_json::from_str::<Value>(line).unwrap(), want);
        assert!(a.own.is_empty());
    }

    #[test]
    fn an_engine_edit_rewrites_the_engine_block_alone_and_names_entries_with_their_own_value() {
        let a = ok(SRC, json!({"target": "engine", "changes": {"idle-sleep": 300}}));
        assert_eq!(a.block, json!({"conversation-cache-disk-mib": 32768, "idle-sleep": 300}));
        let want = SRC.replace(
            "\"engine\": {\n    \"conversation-cache-disk-mib\": 32768\n  }",
            "\"engine\": {\n    \"conversation-cache-disk-mib\": 32768,\n    \"idle-sleep\": 300\n  }",
        );
        assert_eq!(a.text, want);
        assert_eq!(a.own, ["qwen4"]);
    }

    #[test]
    fn a_missing_block_is_created_where_the_docs_put_it() {
        let a = ok(SRC, json!({"target": "server", "changes": {"port": 8080}}));
        assert_eq!(a.block, json!({"port": 8080}));
        assert_eq!(a.text, SRC.replace("\n  ]\n}", "\n  ],\n  \"server\": {\n    \"port\": 8080\n  }\n}"));
        // engine goes before the models list
        let src = "{\n  \"version\": 2,\n  \"models\": []\n}\n";
        let a = ok(src, json!({"target": "engine", "changes": {"idle-sleep": 300}}));
        assert_eq!(
            a.text,
            "{\n  \"version\": 2,\n  \"engine\": {\n    \"idle-sleep\": 300\n  },\n  \"models\": []\n}\n"
        );
        // a one-line file stays on one line; an empty object and an empty file get the block
        let a = ok(r#"{"models":[{"alias":"q","model":"/q"}]}"#, json!({"target": "server", "changes": {"port": 1}}));
        assert_eq!(a.text, r#"{"models":[{"alias":"q","model":"/q"}], "server": { "port": 1 }}"#);
        assert!(cfg(&a.text).is_object());
        let a = ok("{}", json!({"target": "engine", "changes": {"kv": "int8"}}));
        assert_eq!(a.text, "{\n  \"engine\": {\n    \"kv\": \"int8\"\n  }\n}");
        let a = ok("// managed\n", json!({"target": "server", "changes": {"port": 1}}));
        assert_eq!(a.text, "// managed\n{\n  \"server\": {\n    \"port\": 1\n  }\n}\n");
    }

    #[test]
    fn null_removes_a_key_and_other_keys_stay() {
        let a = ok(SRC, json!({"target": "/m/Qwen4.basalt", "changes": {"kv": null, "gpu": "0"}}));
        assert_eq!(
            a.block,
            json!({"alias": "qwen4", "model": "/m/Qwen4.basalt", "max-context": 262144, "idle-sleep": 60, "gpu": "0"})
        );
        let a = ok(SRC, json!({"target": "engine", "changes": {"conversation-cache-disk-mib": null}}));
        assert_eq!(a.block, json!({}));
        assert_eq!(cfg(&a.text)["engine"], json!({}));
        assert_eq!(cfg(&a.text)["models"], cfg(SRC)["models"]);
    }

    #[test]
    fn unknown_shared_empty_and_misplaced_edits_are_refused() {
        for edit in [
            json!({"target": "/m/Other.basalt", "alias": "x"}),
            json!({"target": "models", "changes": {"x": 1}}),
            json!({"target": "version", "changes": {"x": 1}}),
            json!({"target": "/m/Shared.basalt", "changes": {"gpu": "1"}}),
            json!({"target": "/m/Qwen4.basalt"}),
            json!({"target": "/m/Qwen4.basalt", "changes": {}}),
            json!({"target": "/m/Qwen4.basalt", "alias": " "}),
            json!({"target": "/m/Qwen4.basalt", "changes": {"model": "/m/Coder.basalt"}}),
            json!({"target": "/m/Qwen4.basalt", "changes": {"alias": "x"}}),
            json!({"target": "/m/Qwen4.basalt", "changes": [1]}),
            json!({"target": "/m/Qwen4.basalt", "changes": {"kv": "fp8"}}),
            json!({"target": "engine", "alias": "x", "changes": {"kv": "int8"}}),
            json!({"target": "server", "changes": {"port": null}}),
            json!({"model": "/m/Qwen4.basalt", "changes": {"gpu": "1"}}),
        ] {
            assert!(apply(SRC, &edit).is_err(), "{edit}");
        }
        assert_eq!(
            apply(SRC, &json!({"target": "/m/Shared.basalt", "alias": "c"})),
            Err("2 entries use the file “/m/Shared.basalt”. Edit the config to choose one.".into())
        );
        assert_eq!(
            apply(SRC, &json!({"target": "server", "alias": "c", "changes": {"port": 1}})),
            Err("Only a model entry has an alias; the server block takes changes only.".into())
        );
        assert!(apply(r#"{"engine": 3}"#, &json!({"target": "engine", "changes": {"x": 1}})).is_err());
    }

    #[test]
    fn strings_with_braces_and_comment_marks_do_not_confuse_the_scan() {
        let src = "{\n  \"server\": {\"host\": \"a//b}\\\"{\"},\n  \"engine\": {\"x\": [1, {\"y\": \"]\"}]}\n}\n";
        let a = ok(src, json!({"target": "engine", "changes": {"z": 2}}));
        let want = "{\n  \"server\": {\"host\": \"a//b}\\\"{\"},\n  \"engine\": { \"x\": [1, { \"y\": \"]\" }], \"z\": 2 }\n}\n";
        assert_eq!(a.text, want);
        assert_eq!(cfg(&a.text)["server"]["host"], "a//b}\"{");
    }
}

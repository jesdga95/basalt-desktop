//! A change to one block of a Basalt config: a model entry, named by its pack file, or the top-level `engine` or
//! `server` block. What Salty's suggest_config tool proposes and what the app's Save to config applies. `target` names
//! the block, `alias` an entry's new alias, `changes` the keys to set (null removes one). Applying it rewrites that
//! block's text only: every other byte of the file, comment lines included, stays as it was.
use serde_json::{Map, Value};
use std::ops::Range;

/// The top-level blocks a suggestion may target besides the model entries; one that is missing is created.
pub const BLOCKS: [&str; 2] = ["engine", "server"];

/// The target of an added model: the models list itself.
pub const MODELS: &str = "models";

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
    if changes.keys().any(|k| BY_HAND_KEYS.contains(&config_name(k).as_str())) {
        return Err(BY_HAND.into());
    }
    let action = edit["action"].as_str().unwrap_or("");
    let pack = edit["pack"].as_str().map(str::trim).filter(|p| !p.is_empty());
    let moved = match (action, pack) {
        ("" | "change", None) if edit["pack"].is_null() => None,
        ("" | "change", _) => {
            return Err("The pack file is only for adding a model or moving an entry to another pack.".into())
        }
        ("add" | "move", None) => return Err(format!("A model to {action} needs its pack file in pack.")),
        ("add", Some(_)) if target != MODELS => return Err(format!("A model is added with the target “{MODELS}”.")),
        ("add", Some(p)) => return add(source, p, alias, changes),
        ("move", Some(p)) => Some(p),
        ("remove", _) => return remove(source, target),
        (other, _) => return Err(format!("There is no action “{other}”: use add, remove or move, or none to change.")),
    };
    if alias.is_none() && changes.is_empty() && moved.is_none() {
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
        if names(changes, "model") || names(changes, "alias") {
            return Err("A suggestion cannot change an entry's model file, and renames go in its alias.".into());
        }
        let models = match &cfg["models"] {
            Value::Array(m) => m.as_slice(),
            Value::Null => &[],
            _ => return Err("The config's models is not a list. Check the config.".into()),
        };
        let i = find_entry(models, target)?;
        if !models[i].is_object() {
            return Err(format!("The entry for “{target}” is not an object. Check the config."));
        }
        let span = root.member("models").and_then(|m| Scan::new(&text).elements(m.value.start).ok()?.get(i).cloned());
        (models[i].clone(), Some(span.ok_or("The config's models list could not be read. Check the config.")?))
    };
    let mut new = old.as_object().cloned().unwrap_or_default();
    if let Some(p) = moved {
        if BLOCKS.contains(&target) {
            return Err(format!("Only a model entry moves to another pack, not the {target} block."));
        }
        new.insert("model".into(), Value::String(p.to_string()));
    }
    if let Some(a) = alias {
        new.insert("alias".into(), Value::String(a));
    }
    for (key, value) in changes {
        set(&mut new, key, value);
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
            .filter(|m| {
                m.as_object().is_some_and(|o| o.iter().any(|(k, v)| !v.is_null() && names(changes, &config_name(k))))
            })
            .map(|m| m["alias"].as_str().or(m["model"].as_str()).unwrap_or("").to_string())
            .filter(|n| !n.is_empty())
            .collect(),
        _ => Vec::new(),
    };
    Ok(Applied { text, block: new, own })
}

/// What the tool answers to a key the user sets by hand.
pub const BY_HAND: &str =
    "Salty does not set api-key, host, allowed-host, cors-origin or vision-exe: they are set by hand in the Config editor (Settings).";
const BY_HAND_KEYS: [&str; 6] = ["api-key", "api-key-file", "host", "allowed-host", "cors-origin", "vision-exe"];

/// A config key as the engine reads its name: trimmed, in lower case, "_" as "-", a leading "--" dropped.
pub fn config_name(key: &str) -> String {
    let k = key.trim().to_ascii_lowercase().replace('_', "-");
    k.strip_prefix("--").map(str::to_string).unwrap_or(k)
}

/// Whether a config key holds an API key's value.
pub fn is_secret(key: &str) -> bool {
    config_name(key) == "api-key"
}

/// Whether `text` names an API key (not its file), as a comment line may.
fn mentions_secret(text: &str) -> bool {
    let t = text.to_ascii_lowercase().replace('_', "-");
    t.match_indices("api-key").any(|(i, _)| !t[i + 7..].starts_with("-file"))
}

/// `key` set in `m` under the spelling the block already has, replacing every spelling of it; null removes them.
fn set(m: &mut Map<String, Value>, key: &str, value: &Value) {
    let name = config_name(key);
    let same: Vec<String> = m.keys().filter(|k| config_name(k) == name).cloned().collect();
    let spelling = same.first().cloned().unwrap_or_else(|| key.to_string());
    for k in &same {
        m.remove(k);
    }
    if !value.is_null() {
        m.insert(spelling, value.clone());
    }
}

/// Whether `changes` has a key reading as `name`.
fn names(changes: &Map<String, Value>, name: &str) -> bool {
    changes.keys().any(|k| config_name(k) == name)
}

/// The text shown where a key's value is kept from the model.
pub const HIDDEN: &str = "(hidden)";

/// What stands where hide_keys stopped reading.
pub const UNREADABLE: &str = "(the rest of the file can't be read)";

/// The config text with the value of every API key left out, the rest as written; comment lines that name one are
/// left out whole. Where the text can no longer be read, the rest is left out too.
pub fn hide_keys(text: &str) -> String {
    let (b, mut sc, mut out, mut at) = (text.as_bytes(), Scan::new(text), String::new(), 0);
    let stop = |out: &mut String, at: usize, from: usize| {
        out.push_str(&text[at..from]);
        out.push_str(&format!("\n{UNREADABLE}\n"));
    };
    while sc.i < b.len() {
        match b[sc.i] {
            b'"' => {
                let start = sc.i;
                if sc.string().is_err() {
                    stop(&mut out, at, start);
                    return out;
                }
                let end = sc.i;
                let key: String = serde_json::from_str(&text[start..end]).unwrap_or_default();
                sc.skip();
                if b.get(sc.i) == Some(&b':') && is_secret(&key) {
                    sc.i += 1;
                    sc.skip();
                    let Ok(v) = sc.value() else {
                        stop(&mut out, at, start);
                        return out;
                    };
                    out.push_str(&text[at..v.start]);
                    out.push_str(&format!("\"{HIDDEN}\""));
                    at = v.end;
                }
            }
            b'/' if b.get(sc.i + 1) == Some(&b'/') => {
                let start = sc.i;
                while sc.i < b.len() && b[sc.i] != b'\n' {
                    sc.i += 1;
                }
                if mentions_secret(&text[start..sc.i]) {
                    out.push_str(&text[at..start]);
                    out.push_str(&format!("// {HIDDEN}"));
                    at = sc.i;
                }
            }
            _ => sc.i += 1,
        }
    }
    out.push_str(&text[at..]);
    out
}

/// A config value with the value of every API key left out.
pub fn hide_secrets(v: &Value) -> Value {
    match v {
        Value::Object(m) => Value::Object(
            m.iter()
                .map(|(k, x)| (k.clone(), if is_secret(k) { Value::String(HIDDEN.into()) } else { hide_secrets(x) }))
                .collect(),
        ),
        Value::Array(a) => Value::Array(a.iter().map(hide_secrets).collect()),
        x => x.clone(),
    }
}

/// The one entry whose pack file is `target`.
fn find_entry(models: &[Value], target: &str) -> Result<usize, String> {
    let found: Vec<usize> = models.iter().enumerate().filter(|(_, m)| m["model"] == target).map(|(i, _)| i).collect();
    match found[..] {
        [i] => Ok(i),
        [] => Err(format!("The config has no model with the file “{target}”.")),
        _ => Err(format!("{} entries use the file “{target}”. Edit the config to choose one.", found.len())),
    }
}

fn models_of(cfg: &Value) -> Result<&[Value], String> {
    match &cfg["models"] {
        Value::Array(m) => Ok(m),
        Value::Null => Ok(&[]),
        _ => Err("The config's models is not a list. Check the config.".into()),
    }
}

/// An alias for a pack file: its name without the extension, in lower case with dashes.
fn alias_of(pack: &str) -> String {
    let name = pack.rsplit(['/', '\\']).next().unwrap_or(pack);
    let stem = name.strip_suffix(".basalt").unwrap_or(name);
    let mut out = String::new();
    for c in stem.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out.trim_end_matches('-');
    if out.is_empty() {
        "model".into()
    } else {
        out.into()
    }
}

/// A new model entry for the pack file `pack`, put after the last entry in the style of the file.
fn add(source: &str, pack: &str, alias: Option<String>, changes: &Map<String, Value>) -> Result<Applied, String> {
    if names(changes, "model") || names(changes, "alias") {
        return Err("The model file goes in pack and the name in alias, not in changes.".into());
    }
    let (text, cfg) = parse(source)?;
    let root = Scan::new(&text).root()?;
    let models = models_of(&cfg)?;
    let taken = |a: &str| models.iter().any(|m| m["alias"] == a);
    let alias = match alias {
        Some(a) if taken(&a) => return Err(format!("The config already has a model called “{a}”.")),
        Some(a) => a,
        None => {
            let base = alias_of(pack);
            let mut a = base.clone();
            for n in 2.. {
                if !taken(&a) {
                    break;
                }
                a = format!("{base}-{n}");
            }
            a
        }
    };
    let mut entry = Map::new();
    entry.insert("alias".into(), Value::String(alias));
    entry.insert("model".into(), Value::String(pack.to_string()));
    for (k, v) in changes {
        set(&mut entry, k, v);
    }
    let entry = Value::Object(entry);
    let out = match root.member("models") {
        None => insert(&text, &root, "models", &Value::Array(vec![entry.clone()])),
        Some(m) => {
            let els = Scan::new(&text)
                .elements(m.value.start)
                .map_err(|_| "The config's models list could not be read. Check the config.".to_string())?;
            match els.last() {
                None => {
                    let multi = text[root.span.clone()].contains('\n');
                    let ind = indent(&text, m.key);
                    let list = render(&Value::Array(vec![entry.clone()]), ind, multi);
                    format!("{}{list}{}", &text[..m.value.start], &text[m.value.end..])
                }
                Some(last) => {
                    let ind = indent(&text, last.start);
                    let sep = if text[m.value.clone()].contains('\n') { format!("\n{ind}") } else { " ".into() };
                    let one = render(&entry, ind, text[last.clone()].contains('\n'));
                    format!("{},{sep}{one}{}", &text[..last.end], &text[last.end..])
                }
            }
        }
    };
    Ok(Applied { text: out, block: entry, own: Vec::new() })
}

/// The entry whose pack file is `target` taken out of the models list, with its comma.
fn remove(source: &str, target: &str) -> Result<Applied, String> {
    if BLOCKS.contains(&target) {
        return Err(format!("Only a model entry is removed, not the {target} block."));
    }
    let (text, cfg) = parse(source)?;
    let root = Scan::new(&text).root()?;
    let models = models_of(&cfg)?;
    let i = find_entry(models, target)?;
    let bad = || "The config's models list could not be read. Check the config.".to_string();
    let m = root.member("models").ok_or_else(bad)?;
    let els = Scan::new(&text).elements(m.value.start).map_err(|_| bad())?;
    let b = text.as_bytes();
    let (from, to) = if els.len() == 1 {
        (m.value.start, m.value.end)
    } else if i + 1 < els.len() {
        // through the comma and the white space up to the next entry
        let mut e = els[i].end;
        while b[e].is_ascii_whitespace() {
            e += 1;
        }
        if b[e] == b',' {
            e += 1;
        }
        while b[e].is_ascii_whitespace() {
            e += 1;
        }
        (els[i].start, e)
    } else {
        (els[i - 1].end, els[i].end)
    };
    let mid = if els.len() == 1 { "[]" } else { "" };
    let out = format!("{}{mid}{}", &text[..from], &text[to..]);
    Ok(Applied { text: out, block: serde_json::json!({"remove": models[i]}), own: Vec::new() })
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

    #[test]
    fn a_model_is_added_after_the_last_entry_in_the_files_own_style() {
        let a = ok(
            SRC,
            json!({"action": "add", "target": "models", "pack": "/m/New-Model_7B.basalt", "alias": "fresh", "changes": {"max-context": 4096}}),
        );
        let want = json!({"alias": "fresh", "model": "/m/New-Model_7B.basalt", "max-context": 4096});
        assert_eq!(a.block, want);
        assert_eq!(
            a.text,
            SRC.replace(
                "{ \"alias\": \"b\", \"model\": \"/m/Shared.basalt\" }\n",
                &format!("{{ \"alias\": \"b\", \"model\": \"/m/Shared.basalt\" }},\n    {}\n", one_line(&want))
            )
        );
        assert_eq!(cfg(&a.text)["models"][4], want);
        // no alias: one from the file name, made unique
        let a = ok(SRC, json!({"action": "add", "target": "models", "pack": "/m/New-Model_7B.basalt"}));
        assert_eq!(a.block, json!({"alias": "new-model-7b", "model": "/m/New-Model_7B.basalt"}));
        let a = ok(SRC, json!({"action": "add", "target": "models", "pack": "/m/Coder.basalt"}));
        assert_eq!(a.block["alias"], "coder-2");
        // an empty list, no list, an empty file
        let a = ok(
            "{\n  \"models\": []\n}\n",
            json!({"action": "add", "target": "models", "pack": "/m/a.basalt", "alias": "a"}),
        );
        assert_eq!(cfg(&a.text)["models"], json!([{"alias": "a", "model": "/m/a.basalt"}]));
        let a = ok(
            "{\n  \"server\": {\"port\": 1}\n}\n",
            json!({"action": "add", "target": "models", "pack": "/m/a.basalt", "alias": "a"}),
        );
        assert_eq!(cfg(&a.text)["models"], json!([{"alias": "a", "model": "/m/a.basalt"}]));
        assert_eq!(cfg(&a.text)["server"], json!({"port": 1}));
        let a = ok("{}", json!({"action": "add", "target": "models", "pack": "/m/a.basalt", "alias": "a"}));
        assert_eq!(cfg(&a.text)["models"][0]["alias"], "a");
    }

    #[test]
    fn a_model_that_cannot_be_added_is_refused() {
        for edit in [
            json!({"action": "add", "target": "models"}),
            json!({"action": "add", "target": "models", "pack": " "}),
            json!({"action": "add", "target": "models", "pack": "/m/x.basalt", "alias": "qwen4"}),
            json!({"action": "add", "target": "models", "pack": "/m/x.basalt", "changes": {"model": "/y"}}),
            json!({"action": "add", "target": "engine", "pack": "/m/x.basalt"}),
            json!({"action": "add", "target": "/m/Qwen4.basalt", "pack": "/m/x.basalt"}),
            json!({"action": "rename", "target": "/m/Qwen4.basalt", "alias": "x"}),
            json!({"target": "/m/Qwen4.basalt", "pack": "/m/x.basalt"}),
        ] {
            assert!(apply(SRC, &edit).is_err(), "{edit}");
        }
    }

    #[test]
    fn an_entry_is_removed_with_its_comma_and_nothing_else() {
        let remove = |src: &str, file: &str| apply(src, &json!({"action": "remove", "target": file})).unwrap();
        let a = remove(SRC, "/m/Qwen4.basalt");
        assert_eq!(a.block, json!({"remove": cfg(SRC)["models"][0]}));
        assert_eq!(a.text, SRC.replace("    { \"alias\": \"qwen4\", \"model\": \"/m/Qwen4.basalt\", \"max-context\": 262144, \"kv\": \"fp8\", \"idle-sleep\": 60 },\n", ""));
        let a = remove(SRC, "/m/Coder.basalt");
        assert_eq!(a.text, SRC.replace("    { \"alias\": \"coder\", \"model\": \"/m/Coder.basalt\" },\n", ""));
        let two = "{\n  \"models\": [\n    { \"alias\": \"a\", \"model\": \"/a\" },\n    { \"alias\": \"b\", \"model\": \"/b\" }\n  ]\n}\n";
        let a = remove(two, "/b");
        assert_eq!(a.text, "{\n  \"models\": [\n    { \"alias\": \"a\", \"model\": \"/a\" }\n  ]\n}\n");
        let a = remove(&a.text, "/a");
        assert_eq!(a.text, "{\n  \"models\": []\n}\n");
        assert_eq!(
            remove(r#"{"models":[{"alias":"a","model":"/a"},{"alias":"b","model":"/b"}]}"#, "/a").text,
            r#"{"models":[{"alias":"b","model":"/b"}]}"#
        );
        for edit in [
            json!({"action": "remove", "target": "/m/Other.basalt"}),
            json!({"action": "remove", "target": "/m/Shared.basalt"}),
            json!({"action": "remove", "target": "engine"}),
        ] {
            assert!(apply(SRC, &edit).is_err(), "{edit}");
        }
    }

    #[test]
    fn an_entry_moves_to_another_pack_and_keeps_its_settings() {
        let a = ok(SRC, json!({"action": "move", "target": "/m/Qwen4.basalt", "pack": "/m/Qwen5.basalt"}));
        let want =
            json!({"alias": "qwen4", "model": "/m/Qwen5.basalt", "max-context": 262144, "kv": "fp8", "idle-sleep": 60});
        assert_eq!(a.block, want);
        assert_eq!(cfg(&a.text)["models"][0], want);
        assert_eq!(cfg(&a.text)["models"][1], cfg(SRC)["models"][1]);
        let a = ok(
            SRC,
            json!({"action": "move", "target": "/m/Coder.basalt", "pack": "/m/C2.basalt", "alias": "coder2", "changes": {"kv": "int8"}}),
        );
        assert_eq!(a.block, json!({"alias": "coder2", "model": "/m/C2.basalt", "kv": "int8"}));
        for edit in [
            json!({"action": "move", "target": "/m/Qwen4.basalt"}),
            json!({"action": "move", "target": "/m/Qwen4.basalt", "pack": "/m/Qwen4.basalt"}),
            json!({"action": "move", "target": "/m/Shared.basalt", "pack": "/m/x"}),
            json!({"action": "move", "target": "engine", "pack": "/m/x"}),
        ] {
            assert!(apply(SRC, &edit).is_err(), "{edit}");
        }
    }

    #[test]
    fn keys_the_user_sets_by_hand_are_declined_with_where_to_set_them() {
        for key in ["api-key", "api-key-file", "host", "allowed-host", "cors-origin", "vision-exe"] {
            for edit in [
                json!({"target": "server", "changes": {key: "x"}}),
                json!({"target": "engine", "changes": {key: null}}),
                json!({"target": "/m/Qwen4.basalt", "changes": {key: "x"}}),
                json!({"action": "add", "target": "models", "pack": "/m/n.basalt", "changes": {key: "x"}}),
                json!({"action": "move", "target": "/m/Qwen4.basalt", "pack": "/m/n.basalt", "changes": {key: "x"}}),
            ] {
                assert_eq!(apply(SRC, &edit), Err(BY_HAND.into()), "{edit}");
            }
        }
        assert!(BY_HAND.contains("Config editor") && BY_HAND.matches('.').count() == 1);
    }

    #[test]
    fn api_key_values_are_left_out_wherever_they_are() {
        let src = "// k\n{\n  \"server\": { \"api-key\": \"sk-1\", \"port\": 1 },\n  \"models\": [{ \"alias\": \"a\", \"model\": \"/a\", \"api_key\": [\"sk-2\", \"sk-3\"] }],\n  \"note\": \"api-key sk-4 // x\", \"api-key-file\": \"/k\"\n}\n";
        let t = hide_keys(src);
        assert!(!t.contains("sk-1") && !t.contains("sk-2") && !t.contains("sk-3"), "{t}");
        assert!(
            t.contains("\"port\": 1") && t.contains("sk-4") && t.contains("\"/k\"") && t.starts_with("// k\n{"),
            "{t}"
        );
        assert_eq!(cfg(&t)["server"], json!({"api-key": HIDDEN, "port": 1}));
        let v = hide_secrets(&cfg(src));
        assert_eq!(v["models"][0]["api_key"], HIDDEN);
        assert_eq!(v["server"]["port"], 1);
        assert_eq!(hide_keys(SRC), SRC);
    }

    #[test]
    fn keys_read_by_the_engines_name_rule() {
        assert_eq!(config_name(" --API_Key "), "api-key");
        for key in ["vision_exe", "Host", "--api-key", " ALLOWED_HOST", "--Cors-Origin", "api_key_file"] {
            assert_eq!(apply(SRC, &json!({"target": "server", "changes": {key: "x"}})), Err(BY_HAND.into()), "{key}");
        }
        // whole names: a key that only starts like one is not held back
        assert!(apply(SRC, &json!({"target": "server", "changes": {"hostname": "x"}})).is_ok());
        for k in ["Model", "--alias", " ALIAS"] {
            let add = json!({"action": "add", "target": "models", "pack": "/m/n.basalt", "changes": {k: "x"}});
            assert!(apply(SRC, &add).is_err(), "{k}");
            assert!(apply(SRC, &json!({"target": "/m/Coder.basalt", "changes": {k: "x"}})).is_err(), "{k}");
        }
        // a change to a key the block has under another spelling replaces it
        let a = ok(SRC, json!({"target": "/m/Qwen4.basalt", "changes": {"Max_Context": 1, "--KV": null}}));
        assert_eq!(a.block, json!({"alias": "qwen4", "model": "/m/Qwen4.basalt", "max-context": 1, "idle-sleep": 60}));
        let src = r#"{"engine": {"idle_sleep": 5}, "models": [{"alias": "a", "model": "/a", "idle-sleep": 1}]}"#;
        let a = ok(src, json!({"target": "engine", "changes": {"idle-sleep": 9}}));
        assert_eq!(a.block, json!({"idle_sleep": 9}));
        assert_eq!(a.own, ["a"]);
        let a = ok(
            SRC,
            json!({"action": "add", "target": "models", "pack": "/m/n.basalt", "changes": {"kv": "a", "--KV": "b"}}),
        );
        assert_eq!(a.block.as_object().unwrap().keys().filter(|k| config_name(k) == "kv").count(), 1);
    }

    #[test]
    fn hide_keys_does_not_fail_open() {
        let t = hide_keys("{\n  \"port\": 1,\n  \"api-key\": \"sk-1\",\n  \"x\": \"oops sk-2\n}\n");
        assert!(!t.contains("sk-1") && !t.contains("sk-2") && !t.contains("oops"), "{t}");
        assert!(t.starts_with("{\n  \"port\": 1,") && t.trim_end().ends_with(UNREADABLE), "{t}");
        // a value cut off after the key
        let t = hide_keys("{\"a\": 1, \"--API_KEY\": {\"x\": [\"sk-3\"");
        assert!(!t.contains("sk-3") && t.contains(UNREADABLE), "{t}");
        // commented-out lines are hidden too, whatever the spelling
        let t =
            hide_keys("{\n  // \"api-key\": \"sk-4\",\n  //--api_key=sk-5\n  // api-key-file: /k\n  \"port\": 1\n}\n");
        assert!(!t.contains("sk-4") && !t.contains("sk-5") && t.contains("/k") && t.contains("\"port\": 1"), "{t}");
        assert!(is_secret("--Api_Key") && !is_secret("api-key-file") && !is_secret("api-keys"));
    }
}

//! Model entries in `basalt_config.json`: `{"models": [{"alias": ..., "model": ..., <keys>}]}`.
//! A port of `app/src/renderer/entry.ts`: whole-line `//` comments are dropped before parsing.

use serde_json::{json, Map, Value};

fn strip_comments(text: &str) -> String {
    text.lines().filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n")
}

fn parse(text: &str) -> Result<Map<String, Value>, String> {
    let trimmed = strip_comments(text);
    let v: Value =
        serde_json::from_str(if trimmed.trim().is_empty() { "{}" } else { &trimmed }).map_err(|e| e.to_string())?;
    let Value::Object(mut obj) = v else {
        return Err("The config file is not a JSON object.".into());
    };
    let models = obj
        .get("models")
        .and_then(|m| m.as_array())
        .map(|a| a.iter().filter(|m| m.is_object()).cloned().collect())
        .unwrap_or_default();
    obj.insert("models".into(), Value::Array(models));
    Ok(obj)
}

fn print(obj: &Map<String, Value>) -> String {
    format!("{}\n", serde_json::to_string_pretty(&Value::Object(obj.clone())).unwrap_or_default())
}

fn models_of(obj: &mut Map<String, Value>) -> Vec<Map<String, Value>> {
    obj.get("models")
        .and_then(|m| m.as_array())
        .map(|a| a.iter().filter_map(|m| m.as_object().cloned()).collect())
        .unwrap_or_default()
}

fn set_models(obj: &mut Map<String, Value>, models: Vec<Map<String, Value>>) {
    obj.insert("models".into(), Value::Array(models.into_iter().map(Value::Object).collect()));
}

/** Apply an entry by alias: its keys replace the entry's, a null value removes the key; a new alias needs a model. */
pub fn apply_entry(text: &str, entry: &Value) -> Result<String, String> {
    let mut obj = parse(text)?;
    let mut models = models_of(&mut obj);
    let alias = entry["alias"].as_str().unwrap_or_default().to_string();
    if let Some(at) = models.iter().position(|m| m.get("alias").and_then(|a| a.as_str()) == Some(alias.as_str())) {
        let mut next = models[at].clone();
        if let Some(entry_obj) = entry.as_object() {
            for (k, v) in entry_obj {
                if v.is_null() {
                    next.remove(k);
                } else {
                    next.insert(k.clone(), v.clone());
                }
            }
        }
        models[at] = next;
    } else {
        if !entry["model"].is_string() {
            return Err(format!("The config has no model \"{alias}\", and the suggestion names no model file to add."));
        }
        let mut clean = Map::new();
        if let Some(entry_obj) = entry.as_object() {
            for (k, v) in entry_obj {
                if !v.is_null() {
                    clean.insert(k.clone(), v.clone());
                }
            }
        }
        models.push(clean);
    }
    set_models(&mut obj, models);
    Ok(print(&obj))
}

/** Add a pack as a new entry, unless an entry already uses that file. */
pub fn add_pack(text: &str, model: &str, alias: &str) -> Result<String, String> {
    let mut obj = parse(text)?;
    let mut models = models_of(&mut obj);
    if !models.iter().any(|m| m.get("model").and_then(|v| v.as_str()) == Some(model)) {
        models.push(json!({"model": model, "alias": alias}).as_object().unwrap().clone());
    }
    set_models(&mut obj, models);
    Ok(print(&obj))
}

/** The entry that loads this model file, if the config parses and has one. */
pub fn entry_for(text: &str, model_path: &str) -> Option<Value> {
    let mut obj = parse(text).ok()?;
    let models = models_of(&mut obj);
    models
        .iter()
        .find(|m| m.get("model").and_then(|v| v.as_str()) == Some(model_path))
        .map(|m| Value::Object(m.clone()))
}

/** The loaded model's config alias from its catalog id, as the Models page reckons it. */
pub fn alias_of(id: &str) -> String {
    let first = id.to_ascii_lowercase().split(['-', '.']).next().unwrap_or_default().to_string();
    let cleaned: String = first.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    if cleaned.is_empty() {
        "model".into()
    } else {
        cleaned
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apply_adds_and_replaces() {
        let text = "{\n  // a comment\n  \"models\": []\n}\n";
        let out = apply_entry(text, &json!({"alias": "qwen", "model": "/m/q.basalt", "ctx": 4096})).unwrap();
        assert!(out.contains("\"alias\": \"qwen\""));
        let out2 = apply_entry(&out, &json!({"alias": "qwen", "ctx": null})).unwrap();
        assert!(!out2.contains("ctx"));
        let out3 = add_pack(&out2, "/m/q.basalt", "other").unwrap();
        assert_eq!(out3.matches("/m/q.basalt").count(), 1);
    }
}

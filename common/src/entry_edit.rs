//! A change to one model entry of a Basalt config, named by the entry's pack file: what Salty's suggest_config tool
//! proposes and what the app's Save to config applies. `model` is the pack file, `alias` an optional new alias,
//! `changes` the keys to set (null removes one).
use serde_json::{Map, Value};

/// The pack files the config's model entries name, each once, in config order.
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

/// Apply `edit` to the one entry whose pack file is its `model`; answers that entry's index. Refuses an edit that
/// names no file, a file no entry or several entries use, `model` or `alias` among the changes, or no change at all.
pub fn apply(models: &mut [Value], edit: &Value) -> Result<usize, String> {
    let file = edit["model"].as_str().unwrap_or("");
    if file.is_empty() {
        return Err("The suggestion names no model file.".into());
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
    if changes.contains_key("model") || changes.contains_key("alias") {
        return Err("A suggestion cannot change an entry's model file, and renames go in its alias.".into());
    }
    if alias.is_none() && changes.is_empty() {
        return Err("The suggestion changes nothing.".into());
    }
    let found: Vec<usize> = models.iter().enumerate().filter(|(_, m)| m["model"] == file).map(|(i, _)| i).collect();
    let i = match found[..] {
        [i] => i,
        [] => return Err(format!("The config has no model with the file “{file}”.")),
        _ => return Err(format!("{} entries use the file “{file}”. Edit the config to choose one.", found.len())),
    };
    let Some(dest) = models[i].as_object_mut() else {
        return Err(format!("The entry for “{file}” is not an object. Check the config."));
    };
    if let Some(a) = alias {
        dest.insert("alias".into(), Value::String(a));
    }
    for (key, value) in changes {
        if value.is_null() {
            dest.remove(key);
        } else {
            dest.insert(key.clone(), value.clone());
        }
    }
    Ok(i)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn models() -> Vec<Value> {
        json!([
            {"alias": "qwen4", "model": "/m/Qwen4.basalt", "max-context": 262144, "kv": "fp8"},
            {"alias": "coder", "model": "/m/Coder.basalt"},
            {"alias": "a", "model": "/m/Shared.basalt"},
            {"alias": "b", "model": "/m/Shared.basalt"},
        ])
        .as_array()
        .unwrap()
        .clone()
    }

    #[test]
    fn files_are_the_entries_packs_once_each() {
        assert_eq!(files(&models()), ["/m/Qwen4.basalt", "/m/Coder.basalt", "/m/Shared.basalt"]);
        assert!(files(&[json!({"alias": "x"})]).is_empty());
    }

    #[test]
    fn a_rename_lands_on_the_entry_with_that_file() {
        let mut m = models();
        let edit = json!({"model": "/m/Qwen4.basalt", "alias": "Qwen4-35B-A3B", "changes": {"max-context": 1048576, "kv": "int8"}});
        assert_eq!(apply(&mut m, &edit), Ok(0));
        assert_eq!(
            m[0],
            json!({"alias": "Qwen4-35B-A3B", "model": "/m/Qwen4.basalt", "max-context": 1048576, "kv": "int8"})
        );
        assert_eq!(m[1], models()[1]);
    }

    #[test]
    fn null_removes_a_key_and_other_keys_stay() {
        let mut m = models();
        assert_eq!(apply(&mut m, &json!({"model": "/m/Qwen4.basalt", "changes": {"kv": null, "gpu": "0"}})), Ok(0));
        assert_eq!(m[0], json!({"alias": "qwen4", "model": "/m/Qwen4.basalt", "max-context": 262144, "gpu": "0"}));
    }

    #[test]
    fn unknown_shared_and_empty_edits_are_refused() {
        let mut m = models();
        let before = m.clone();
        for edit in [
            json!({"model": "/m/Other.basalt", "alias": "x"}),
            json!({"model": "/m/Shared.basalt", "changes": {"gpu": "1"}}),
            json!({"model": "/m/Qwen4.basalt"}),
            json!({"model": "/m/Qwen4.basalt", "changes": {}}),
            json!({"model": "/m/Qwen4.basalt", "alias": " "}),
            json!({"model": "/m/Qwen4.basalt", "changes": {"model": "/m/Coder.basalt"}}),
            json!({"model": "/m/Qwen4.basalt", "changes": {"alias": "x"}}),
            json!({"model": "/m/Qwen4.basalt", "changes": [1]}),
            json!({"alias": "qwen4", "changes": {"gpu": "1"}}),
        ] {
            assert!(apply(&mut m, &edit).is_err(), "{edit}");
        }
        assert_eq!(m, before);
        assert_eq!(
            apply(&mut m, &json!({"model": "/m/Shared.basalt", "alias": "c"})),
            Err("2 entries use the file “/m/Shared.basalt”. Edit the config to choose one.".into())
        );
    }
}

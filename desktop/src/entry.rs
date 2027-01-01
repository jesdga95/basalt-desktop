// Suggestions are data for the checked config editor. Displaying a reply never applies it.
use crate::state::{ServerTab, State, text};
use serde_json::{Value, json};

#[cfg(debug_assertions)]
thread_local! {
    /// How many times this thread read a config as JSON: a page that is only drawn again reads none.
    pub static PARSED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn parse(source: &str) -> Result<Value, String> {
    #[cfg(debug_assertions)]
    PARSED.with(|n| n.set(n.get() + 1));
    let body = source.lines().filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
    if body.trim().is_empty() {
        return Ok(json!({}));
    }
    let v: Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    if !v.is_object() {
        return Err("The config file is not a JSON object.".into());
    }
    Ok(v)
}
pub fn config(source: &str) -> Result<Value, String> {
    let mut cfg = parse(source)?;
    if cfg["models"].is_null() {
        cfg["models"] = json!([])
    }
    if !cfg["models"].is_array() {
        return Err("The config needs a models array.".into());
    }
    Ok(cfg)
}
/// A config change Salty offers: a whole config or one model entry from a reply's code block (earlier chats), or a
/// suggest_config call, which names its block (`target`: an entry's pack file, `engine` or `server`), an entry's
/// `alias` and the `changes`.
#[derive(Debug, PartialEq)]
pub enum Suggestion {
    Config(String),
    Entry(Value),
    Edit(Value),
}
pub fn suggestion(source: &str) -> Option<Suggestion> {
    if serde_json::from_str::<Value>(source).is_ok_and(|v| v["models"].is_array()) {
        return Some(Suggestion::Config(source.into()));
    }
    let v = parse(source).ok()?;
    let entry = match v["models"].as_array().map(Vec::as_slice) {
        Some([one]) => one,
        _ => &v,
    };
    (!text(&entry["alias"]).is_empty()).then(|| Suggestion::Entry(entry.clone()))
}
pub fn apply_entry(source: &str, entry: &Value) -> Result<String, String> {
    let mut cfg = config(source)?;
    let models = cfg["models"].as_array_mut().unwrap();
    let alias = text(&entry["alias"]);
    if alias.is_empty() {
        return Err("The model entry needs an alias.".into());
    }
    let path = text(&entry["model"]);
    let mut aliases = models.iter().enumerate().filter_map(|(i, v)| (v["alias"] == alias).then_some(i));
    let mut paths =
        models.iter().enumerate().filter_map(|(i, v)| (!path.is_empty() && v["model"] == path).then_some(i));
    let named = aliases.next();
    let file = paths.next();
    if aliases.next().is_some() || (named.is_none() && paths.next().is_some()) {
        return Err("Several entries match this model. Edit the config to choose one.".into());
    }
    let i = match (named, file) {
        (Some(i), Some(_)) if models[i]["model"] != path => {
            return Err(format!("The alias “{alias}” and the model file match different entries. Check the config."));
        }
        (Some(i), _) | (None, Some(i)) => i,
        (None, None) if path.is_empty() => {
            return Err(format!("The config has no model “{alias}”, and the suggestion names no model file to add."));
        }
        (None, None) => {
            models.push(json!({}));
            models.len() - 1
        }
    };
    let dest = models[i].as_object_mut().unwrap();
    for (key, value) in entry.as_object().unwrap() {
        if value.is_null() {
            dest.remove(key);
        } else {
            dest.insert(key.clone(), value.clone());
        }
    }
    Ok(format!("{cfg:#}\n"))
}
/// A suggest_config call applied to the config: only its target block is rewritten, the rest of the file stays as
/// written.
pub fn apply_edit(source: &str, edit: &Value) -> Result<String, String> {
    Ok(basalt_common::entry_edit::apply(source, edit)?.text)
}
pub fn short_alias(id: &str) -> String {
    let alias = id
        .split(['-', '.'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
        .replace(|c: char| !c.is_ascii_alphanumeric(), "");
    if alias.is_empty() { "model".into() } else { alias }
}
fn slug(name: &str) -> String {
    let mut base = String::new();
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() || ch == '.' {
            base.push(ch.to_ascii_lowercase())
        } else if !base.is_empty() && !base.ends_with('-') {
            base.push('-')
        }
    }
    if base.ends_with('-') {
        base.pop();
    }
    if base.is_empty() { "model".into() } else { base }
}
pub(crate) fn pack_draft(source: &str, file: &Value) -> Result<String, String> {
    let mut cfg = config(source)?;
    let path = text(&file["path"]);
    if path.is_empty() {
        return Err("Choose a model file.".into());
    }
    let models = cfg["models"].as_array_mut().unwrap();
    if !models.iter().any(|v| v["model"] == path) {
        let taken = |name: &str| models.iter().any(|m| m["alias"] == name);
        let id = text(&file["model"]);
        let name = file["name"].as_str().unwrap_or_else(|| text(&file["file"]));
        let base = if !id.is_empty() && !taken(&short_alias(id)) {
            short_alias(id)
        } else if !id.is_empty() {
            slug(id)
        } else {
            slug(name.to_ascii_lowercase().trim_end_matches(".basalt"))
        };
        let mut alias = base.clone();
        for n in 2.. {
            if !taken(&alias) {
                break;
            }
            alias = format!("{base}-{n}");
        }
        let mut entry = file["entry"].as_object().cloned().unwrap_or_default();
        entry.insert("model".into(), json!(path));
        entry.insert("alias".into(), json!(alias));
        models.push(Value::Object(entry));
    }
    Ok(format!("{cfg:#}\n"))
}
/// A plan or a setup is of the pack's own file. One without a file name comes from a Manager that knows one version of
/// each model.
fn of_file(of: &Value, pack: &Value) -> bool {
    of["file"].is_null() || of["file"] == pack["file"]
}
/// The entry of the config `source` that loads the pack at `path`.
pub(crate) fn entry_of(source: &str, path: &str) -> Option<Value> {
    config(source).ok()?.get("models")?.as_array()?.iter().find(|v| v["model"] == path).cloned()
}
/// Adds the pack to any config text with the settings its first entry got, as long as nobody added it meanwhile.
pub(crate) fn remake_pack(file: &Value, added: &Value, name: &str) -> crate::server::settings_config::Remake {
    let mut file = file.clone();
    let mut settings = added.as_object().cloned().unwrap_or_default();
    settings.remove("alias");
    settings.remove("model");
    file["entry"] = Value::Object(settings);
    let (path, name) = (text(&file["path"]).to_owned(), name.to_owned());
    std::rc::Rc::new(move |s: &State, source: &str| {
        if entry_of(source, &path).is_some() {
            return Err(format!("{name} is already in the config."));
        }
        s.new_pack_draft(source, &file)
    })
}
impl State {
    /// This pack's plan: the one just asked for it, else its row's when that is of this file. A model's versions share
    /// one row, and a plan of another version holds that version's own context and settings.
    pub(crate) fn pack_plan(&self, file: &Value) -> Option<&Value> {
        let id = text(&file["model"]);
        if let Some((_, plan)) = self.plans.asked.as_ref().filter(|(path, _)| file["path"] == path.as_str()) {
            return Some(plan);
        }
        self.plans.answers.get(id).filter(|p| of_file(p, file) && (p["from"] == "stub" || self.is_row_pack(file)))
    }
    fn plan_at(&self, path: &str) -> Option<&Value> {
        let packs = crate::state::list(&self.models["local"]);
        packs.iter().find(|pack| !path.is_empty() && pack["path"] == path).and_then(|pack| self.pack_plan(pack))
    }
    pub fn pack_fails_fit(&self, path: &str) -> bool {
        self.plan_at(path)
            .is_some_and(|plan| crate::fit::rejected(plan) && basalt_common::packs::in_use(plan).is_none())
    }
    /// The fit checks are still running and the pack at `path` has no plan yet: its row says Queued or Measuring.
    pub fn pack_fit_pending(&self, path: &str) -> bool {
        let packs = crate::state::list(&self.models["local"]);
        self.plans.checking.is_some()
            && packs.iter().any(|pack| !path.is_empty() && pack["path"] == path && self.pack_plan(pack).is_none())
    }
    /// The cards that would hold the pack at `path`, which its own settings give one too small for it.
    pub fn pack_fits_on_more(&self, path: &str) -> Option<usize> {
        self.plan_at(path).and_then(crate::fit::fits_on_more)
    }
    /// The pack is the one its model's row shows and plans.
    fn is_row_pack(&self, file: &Value) -> bool {
        self.local_pack(text(&file["model"])).is_some_and(|local| local["path"] == file["path"])
    }
    /// The pack has no plan, or its last one failed, but the Manager can make one: a catalog model's file in its
    /// inventory.
    pub(crate) fn unplanned(&self, file: &Value) -> bool {
        let id = text(&file["model"]);
        !id.is_empty()
            && !self.pack_plan(file).is_some_and(|a| a["memory"].is_object() || !a["update"].is_null())
            && !self.ambiguous_legacy_pack(id)
            && crate::state::list(&self.models["local"]).iter().any(|p| p["model"] == id && p["path"] == file["path"])
    }
    /// Run `then` once the pack itself has the engine's plan, asking for it first when it has none, so a new entry gets
    /// the context that fits (`new_pack_draft`). A pack the Manager cannot plan goes on at once. The plan can take a
    /// while: `then` reads the config as it is by then, and a pack that already waits is not asked for again.
    pub(crate) fn with_plan(&mut self, file: &Value, then: impl FnOnce(&mut State) + 'static) {
        let path = text(&file["path"]).to_owned();
        if self.plans.adding.contains(&path) {
            return;
        }
        if !self.unplanned(file) {
            return then(self);
        }
        let pack = file.clone();
        let body = json!({"model":file["model"],"pack":path});
        self.plans.adding.insert(path.clone());
        self.request("manager:request", json!(["POST", "/m/v1/models/fit", body]), move |s, r| {
            s.plans.adding.remove(&path);
            if let Ok(plan) = r
                && plan["memory"].is_object()
            {
                if s.is_row_pack(&pack) {
                    s.plans.answers.insert(text(&pack["model"]).to_owned(), plan.clone());
                }
                s.plans.asked = Some((path, plan));
            }
            then(s);
            s.plans.asked = None;
        });
    }
    /// New entries use the same setup as the measured row: the recommended setup's, else the context the
    /// engine's plan fits (fit.rs `at_longest` in the Manager). Only a pack the Manager cannot plan gets the engine
    /// default, written out.
    pub(crate) fn new_pack_draft(&self, source: &str, file: &Value) -> Result<String, String> {
        let mut pack = file.clone();
        let id = text(&file["model"]);
        let model = self.catalog(id);
        let plan = self.pack_plan(file);
        let measured = plan.filter(|p| matches!(p["memory"]["verdict"].as_str(), Some("fits" | "ram")));
        let setup = crate::state::list(&self.setup.choices["setups"])
            .iter()
            .find(|v| v["model"] == id && of_file(v, file) && v["fit"] != "no" && v["entry"].is_object());
        let mut entry = measured
            .and_then(|p| p["entry"].as_object())
            .or_else(|| setup.filter(|_| !plan.is_some_and(crate::fit::rejected))?.get("entry")?.as_object())
            .cloned()
            .unwrap_or_default();
        let context = entry
            .get("max-context")
            .and_then(Value::as_u64)
            .or_else(|| measured.and_then(|p| p["memory"]["context"].as_u64()))
            .filter(|&n| n >= 1024)
            .unwrap_or(crate::fit::DEFAULT_CONTEXT);
        let max = model["maxContext"].as_u64().filter(|&n| n >= 1024).unwrap_or(u64::MAX);
        entry.insert("max-context".into(), json!(context.min(max)));
        if let Some(explicit) = file["entry"].as_object() {
            entry.extend(explicit.clone());
        }
        pack["entry"] = Value::Object(entry);
        pack_draft(source, &pack)
    }

    /// Add the pack to the config just read, `cfg`. When its plan has to come first, the entry goes into the config as
    /// it is once the plan is here: a PUT replaces the whole file, so a draft from before would undo changes made since.
    pub(crate) fn register_pack(&mut self, cfg: &Value, file: &Value) {
        let Some(source) = cfg["text"].as_str() else {
            self.error = "Could not read the current config. Open Settings to check it.".into();
            return;
        };
        let known = match config(source) {
            Ok(c) => crate::state::list(&c["models"]).iter().any(|m| m["model"] == file["path"]),
            Err(e) => {
                self.error = e;
                return;
            }
        };
        if !known && self.unplanned(file) {
            self.modal = None;
            self.accept_config(cfg.clone());
            let pack = file.clone();
            self.with_plan(file, move |s| s.write_pack(&s.config.clone(), &pack));
        } else {
            self.write_pack(cfg, file);
        }
    }
    fn write_pack(&mut self, cfg: &Value, file: &Value) {
        if entry_of(text(&cfg["text"]), text(&file["path"])).is_some() {
            self.modal = None;
            self.accept_config(cfg.clone());
            self.notice = format!("{} is already in the config.", text(&file["name"]));
            self.inventory();
            return;
        }
        if self.put_pack(cfg, file) {
            self.modal = None;
        }
    }
    /// Add a pack that just downloaded to the config just read, `cfg`, as an import adds it. One that is in the config
    /// by then is left as it is, and nothing the person has open closes.
    pub(crate) fn add_download(&mut self, cfg: &Value, file: &Value) {
        let Some(source) = cfg["text"].as_str() else {
            self.error = "Could not read the current config. Open Settings to check it.".into();
            return;
        };
        if let Err(e) = config(source) {
            self.error = e;
            return;
        }
        self.accept_config(cfg.clone());
        let path = text(&file["path"]).to_owned();
        if entry_of(source, &path).is_some() {
            return;
        }
        let pack = file.clone();
        self.with_plan(file, move |s| {
            let cfg = s.config.clone();
            if entry_of(text(&cfg["text"]), &path).is_none() {
                s.put_pack(&cfg, &pack);
            }
        });
    }
    /// Write the pack's new entry into `cfg`, which has none for it: whether the write was sent.
    fn put_pack(&mut self, cfg: &Value, file: &Value) -> bool {
        let draft = match self.new_pack_draft(text(&cfg["text"]), file) {
            Ok(v) => v,
            Err(e) => {
                self.error = e;
                return false;
            }
        };
        let path = text(&file["path"]).to_owned();
        let name = text(&file["name"]).to_owned();
        let Some(added) = entry_of(&draft, &path) else {
            self.error = "The pack could not be added.".into();
            return false;
        };
        let context = crate::fit::context(crate::state::number(&added["max-context"]));
        let make = remake_pack(file, &added, &name);
        self.put_change(cfg["revision"].clone(), draft, make, move |s, draft, reply| {
            // the alias of the entry as written: another entry may have taken the one it was first given
            let alias = entry_of(&draft, &path).map(|e| text(&e["alias"]).to_owned()).unwrap_or_default();
            s.notice = format!("Added {name} as {alias} with {context} context.");
            s.config_written(draft, reply);
            s.refresh_config();
            s.inventory();
        });
        true
    }
    pub fn add_pack(&mut self, file: &Value) {
        let pack = file.clone();
        self.with_plan(file, move |s| match s.new_pack_draft(text(&s.config["text"]), &pack) {
            Ok(draft) => s.edit_config(draft),
            Err(e) => s.error = e,
        });
    }
    pub fn review(&mut self, suggestion: &Suggestion) {
        let draft = match suggestion {
            Suggestion::Config(source) => source.clone(),
            Suggestion::Entry(entry) => match apply_entry(text(&self.config["text"]), entry) {
                Ok(draft) => draft,
                Err(e) => {
                    self.error = e;
                    return;
                }
            },
            Suggestion::Edit(edit) => match apply_edit(text(&self.config["text"]), edit) {
                Ok(draft) => draft,
                Err(e) => {
                    self.error = e;
                    return;
                }
            },
        };
        self.open_tab(ServerTab::Config);
        self.edit_config(draft);
        if !matches!(suggestion, Suggestion::Config(_)) {
            self.check_config();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn entry_replaces_only_named_keys() {
        let src = r#"// managed
{"engine":{"port":8},"models":[{"alias":"a","model":"f","k":1,"other":3}]}"#;
        let result = apply_entry(src, &json!({"alias":"a","k":null,"other":4})).unwrap();
        assert_eq!(
            parse(&result).unwrap(),
            json!({"engine":{"port":8},"models":[{"alias":"a","model":"f","other":4}]})
        );
        assert!(apply_entry(src, &json!({"alias":"b","k":4})).is_err());
        assert!(apply_entry("[]", &json!({"alias":"a"})).is_err());
    }
    #[test]
    fn salty_renames_a_unique_pack_in_place_and_keeps_other_settings() {
        let path = "/models/Qwen4-35B-A3B-NVFP4.basalt";
        let mut s = State::default();
        s.config = json!({"text":json!({"models":[{"alias":"qwen4","model":path,"gpu":"0","max-context":262144}]}).to_string()});
        s.review(&Suggestion::Entry(json!({"alias":"Qwen4-35B-A3B","model":path,"max-context":1048576})));
        let draft = parse(s.field("config")).unwrap();
        assert_eq!(draft["models"], json!([{"alias":"Qwen4-35B-A3B","model":path,"gpu":"0","max-context":1048576}]));
        assert_eq!(s.modal.as_deref(), Some("config-review"));
        assert!(!s.outbox.iter().any(|r| r["args"][0] == "PUT"));
    }
    #[test]
    fn a_config_tool_rename_lands_on_the_entry_with_its_file() {
        let path = "/models/Qwen4-35B-A3B-NVFP4.basalt";
        let mut s = State::default();
        s.config = json!({"text":"// managed\n".to_string() + &json!({"models":[{"alias":"coder","model":"/models/c.basalt"},{"alias":"qwen4","model":path,"gpu":"0","max-context":262144,"kv":"fp8"}]}).to_string()});
        let edit =
            json!({"target":path,"alias":"Qwen4-35B-A3B","changes":{"max-context":1048576,"kv":"int8","gpu":null}});
        s.review(&Suggestion::Edit(edit));
        let draft = parse(s.field("config")).unwrap();
        assert_eq!(
            draft["models"],
            json!([{"alias":"coder","model":"/models/c.basalt"},{"alias":"Qwen4-35B-A3B","model":path,"max-context":1048576,"kv":"int8"}])
        );
        assert_eq!(s.modal.as_deref(), Some("config-review"));
        assert!(!s.outbox.iter().any(|r| r["args"][0] == "PUT"));
        let shared = r#"{"models":[{"alias":"a","model":"/two"},{"alias":"b","model":"/two"}]}"#;
        assert!(apply_edit(shared, &json!({"target":"/two","alias":"c"})).is_err());
        assert!(apply_edit(shared, &json!({"target":"/three","alias":"c"})).is_err());
    }
    #[test]
    fn config_tool_adds_removes_and_moves_entries_through_the_same_review() {
        let src = json!({"models":[{"alias":"coder","model":"/m/c.basalt"},{"alias":"qwen4","model":"/m/q.basalt","kv":"fp8"}]}).to_string();
        let review = |edit: Value| {
            let mut s = State::default();
            s.config = json!({"text": src});
            s.review(&Suggestion::Edit(edit));
            assert_eq!(s.modal.as_deref(), Some("config-review"));
            assert!(!s.outbox.iter().any(|r| r["args"][0] == "PUT"));
            parse(s.field("config")).unwrap()["models"].clone()
        };
        let added = review(json!({"action":"add","target":"models","pack":"/m/n.basalt","alias":"n"}));
        assert_eq!(added[2], json!({"alias":"n","model":"/m/n.basalt"}));
        assert_eq!(added.as_array().unwrap().len(), 3);
        assert_eq!(
            review(json!({"action":"remove","target":"/m/c.basalt"})),
            json!([{"alias":"qwen4","model":"/m/q.basalt","kv":"fp8"}])
        );
        let moved = review(json!({"action":"move","target":"/m/q.basalt","pack":"/m/q2.basalt"}));
        assert_eq!(moved[1], json!({"alias":"qwen4","model":"/m/q2.basalt","kv":"fp8"}));
    }
    #[test]
    fn earlier_reply_blocks_still_read_as_entries_by_alias() {
        let block = "{\"alias\": \"Qwen4-35B-A3B\", \"max-context\": 1048576, \"kv\": \"int8\"}";
        let Some(Suggestion::Entry(entry)) = suggestion(block) else { panic!() };
        let src = r#"{"models":[{"alias":"qwen4","model":"/q.basalt"}]}"#;
        // a renaming block without the file still finds no entry: no guess at the only model
        assert!(apply_entry(src, &entry).is_err());
        let Some(Suggestion::Entry(entry)) = suggestion("{\"alias\": \"qwen4\", \"kv\": \"int8\"}") else { panic!() };
        assert_eq!(parse(&apply_entry(src, &entry).unwrap()).unwrap()["models"][0]["kv"], "int8");
    }
    #[test]
    fn model_suggestions_reject_conflicts_and_require_an_alias_for_shared_files() {
        let src =
            r#"{"models":[{"alias":"a","model":"/one"},{"alias":"b","model":"/two"},{"alias":"c","model":"/two"}]}"#;
        assert!(apply_entry(src, &json!({"alias":"a","model":"/two"})).is_err());
        assert!(apply_entry(src, &json!({"alias":"d","model":"/two"})).is_err());
        let edit = apply_entry(src, &json!({"alias":"c","model":"/two","gpu":"1"})).unwrap();
        assert_eq!(parse(&edit).unwrap()["models"][2]["gpu"], "1");
        let added = apply_entry(src, &json!({"alias":"d","model":"/three"})).unwrap();
        assert_eq!(parse(&added).unwrap()["models"].as_array().unwrap().len(), 4);
    }
    #[test]
    fn whole_config_is_distinct_from_a_single_suggestion() {
        let code = r#"{"models":[{"alias":"a"}]}"#;
        assert!(matches!(suggestion(code), Some(Suggestion::Config(_))));
        assert!(matches!(suggestion(&format!("// config\n{code}")), Some(Suggestion::Entry(_))));
        assert!(suggestion(r#"{"model":"test"}"#).is_none());
    }
    #[test]
    fn pack_names_are_unique_and_duplicate_paths_are_ignored() {
        let f = json!({"path":"one","file":"My model.basalt"});
        let one = pack_draft("", &f).unwrap();
        assert_eq!(pack_draft(&one, &f).unwrap(), one);
        let two = pack_draft(&one, &json!({"path":"two","file":"My model.basalt"})).unwrap();
        assert_eq!(parse(&two).unwrap()["models"][1]["alias"], "my-model-2");
    }
    fn unplanned_pack() -> (State, Value) {
        let mut s = State::default();
        let pack = json!({"model":"gemma","path":"/m/Gemma.basalt","name":"Gemma"});
        s.models = json!({"local":[pack],"catalog":{"models":[{"id":"gemma","maxContext":131072}]}});
        (s, pack)
    }
    fn planned(s: &mut State) {
        let id = s.outbox.iter().find(|q| q["args"][1] == "/m/v1/models/fit").unwrap()["id"].clone();
        let plan = json!({"memory":{"verdict":"fits","context":65536},"entry":{"max-context":65536}});
        s.receive(json!({"id":id,"reply":{"ok":true,"value":plan}}));
    }
    fn count(s: &State, method: &str, route: &str) -> usize {
        s.outbox.iter().filter(|q| q["args"][0] == method && q["args"][1] == route).count()
    }
    #[test]
    fn a_config_changed_while_the_plan_runs_is_kept() {
        let (mut s, pack) = unplanned_pack();
        s.register_pack(&json!({"text":r#"{"engine":{"port":1},"models":[]}"#}), &pack);
        // a second pick of the same file waits for the same plan
        s.register_pack(&json!({"text":r#"{"engine":{"port":1},"models":[]}"#}), &pack);
        assert_eq!(count(&s, "POST", "/m/v1/models/fit"), 1);
        assert_eq!(count(&s, "PUT", "/m/v1/config"), 0);
        // another client writes the config, and the stream says so
        s.receive(json!({"event":"stream:message","data":{"type":"config"}}));
        let id = s.outbox.iter().rev().find(|q| q["args"][1] == "/m/v1/config").unwrap()["id"].clone();
        let now = r#"{"engine":{"port":2},"models":[{"alias":"new","model":"/m/New.basalt"}]}"#;
        s.receive(json!({"id":id,"reply":{"ok":true,"value":{"text":now}}}));
        planned(&mut s);
        assert_eq!(count(&s, "PUT", "/m/v1/config"), 1);
        let put = s.outbox.iter().find(|q| q["args"][0] == "PUT").unwrap();
        assert_eq!(
            parse(text(&put["args"][2]["text"])).unwrap(),
            json!({"engine":{"port":2},"models":[{"alias":"new","model":"/m/New.basalt"},
                {"alias":"gemma","model":"/m/Gemma.basalt","max-context":65536}]})
        );
    }
    #[test]
    fn a_pack_whose_row_failed_to_plan_is_planned_again_before_it_is_added() {
        let (mut s, pack) = unplanned_pack();
        s.plans.answers.insert("gemma".into(), json!({"error":"timed out"}));
        s.register_pack(&json!({"text":r#"{"models":[]}"#}), &pack);
        assert_eq!(count(&s, "PUT", "/m/v1/config"), 0);
        planned(&mut s);
        let put = s.outbox.iter().find(|q| q["args"][0] == "PUT").unwrap();
        assert_eq!(parse(text(&put["args"][2]["text"])).unwrap()["models"][0]["max-context"], 65536);
    }
    /// Two versions of one model here; the row's plan is of the first.
    fn two_versions() -> (State, Value, Value) {
        let mut s = State::default();
        let pack = |q: &str| json!({"model":"fn","path":format!("/m/FN-{q}.basalt"),"file":format!("FN-{q}.basalt"),"name":"FN"});
        let (one, two) = (pack("Q1"), pack("Q8"));
        s.models = json!({"configured":{},"local":[one, two],"catalog":{"models":[
            {"id":"fn","maxContext":262144,"packs":["FN-Q1.basalt","FN-Q8.basalt"]}]}});
        s.config = json!({"text":r#"{"models":[]}"#});
        s.plans.answers.insert(
            "fn".into(),
            json!({"file":"FN-Q1.basalt","from":"here",
            "memory":{"verdict":"fits","context":262144},"entry":{"kv":"int8","max-context":262144}}),
        );
        s.setup.choices = json!({"setups":[{"model":"fn","file":"FN-Q1.basalt","fit":"vram","entry":{"kv":"int8","max-context":262144}}]});
        (s, one, two)
    }
    fn written(s: &State) -> Value {
        let put = s.outbox.iter().rev().find(|q| q["args"][0] == "PUT").expect("a config write");
        parse(text(&put["args"][2]["text"])).unwrap()["models"].clone()
    }
    #[test]
    fn a_second_version_is_planned_by_its_own_file_and_gets_its_own_context() {
        type Add = fn(&mut State, &Value);
        let ways: [Add; 2] = [|s, p| s.use_pack(p), |s, p| s.register_pack(&s.config.clone(), p)];
        for add in ways {
            let (mut s, _, two) = two_versions();
            add(&mut s, &two);
            add(&mut s, &two);
            assert_eq!(count(&s, "POST", "/m/v1/models/fit"), 1, "asked once, though the row has the other's plan");
            assert_eq!(s.outbox.last().unwrap()["args"][2], json!({"model":"fn","pack":"/m/FN-Q8.basalt"}));
            assert_eq!(count(&s, "PUT", "/m/v1/config"), 0);
            let id = s.outbox.last().unwrap()["id"].clone();
            s.receive(json!({"id":id,"reply":{"ok":true,"value":{"file":"FN-Q8.basalt","from":"here",
                "memory":{"verdict":"ram","context":32768},"entry":{"max-context":32768}}}}));
            assert_eq!(written(&s), json!([{"alias":"fn","model":"/m/FN-Q8.basalt","max-context":32768}]));
            assert_eq!(s.plans.answers["fn"]["file"], "FN-Q1.basalt", "the row keeps the plan of its own version");
        }
        // a second version that cannot be planned takes the engine's default, not the first one's settings
        let (mut s, _, two) = two_versions();
        s.use_pack(&two);
        let id = s.outbox.last().unwrap()["id"].clone();
        s.receive(json!({"id":id,"reply":{"ok":false,"error":"timed out"}}));
        assert_eq!(written(&s), json!([{"alias":"fn","model":"/m/FN-Q8.basalt","max-context":8192}]));
    }
    #[test]
    fn the_rows_own_version_is_added_from_the_rows_plan() {
        let (mut s, one, _) = two_versions();
        s.use_pack(&one);
        assert_eq!(count(&s, "POST", "/m/v1/models/fit"), 0);
        assert_eq!(written(&s)[0]["max-context"], 262144);
    }
    #[test]
    fn a_pack_added_elsewhere_while_its_plan_runs_is_not_added_again() {
        let (mut s, pack) = unplanned_pack();
        s.register_pack(&json!({"text":r#"{"models":[]}"#}), &pack);
        s.config = json!({"text":r#"{"models":[{"alias":"g","model":"/m/Gemma.basalt"}]}"#});
        planned(&mut s);
        assert_eq!(count(&s, "PUT", "/m/v1/config"), 0);
        assert_eq!(s.notice, "Gemma is already in the config.");
    }
    #[test]
    fn a_pack_or_version_written_while_the_file_changed_is_written_again_to_the_file_as_it_is_now() {
        let refuse = |s: &mut State| {
            let id = s.outbox.last().unwrap()["id"].clone();
            s.receive(json!({"id":id,"reply":{"ok":false,"error":basalt_common::CONFIG_CHANGED}}));
            let read = s.outbox.last().unwrap().clone();
            assert_eq!(read["args"], json!(["GET", "/m/v1/config"]));
            let by_hand = r#"{"engine":{"port":9},"models":[{"alias":"fn","model":"/m/FN-Q1.basalt","kv":"fp16"}]}"#;
            s.receive(json!({"id":read["id"],"reply":{"ok":true,"value":{"text":by_hand,"revision":"r2"}}}));
            let put = s.outbox.last().unwrap().clone();
            assert_eq!((&put["args"][0], &put["args"][2]["revision"]), (&json!("PUT"), &json!("r2")));
            parse(text(&put["args"][2]["text"])).unwrap()
        };
        // a pack picked for the config: the entry the plan gave goes into the file as it is now
        let (mut s, _, two) = two_versions();
        s.config["revision"] = json!("r1");
        s.register_pack(&s.config.clone(), &two);
        let id = s.outbox.last().unwrap()["id"].clone();
        s.receive(json!({"id":id,"reply":{"ok":true,"value":{"file":"FN-Q8.basalt","from":"here",
            "memory":{"verdict":"ram","context":32768},"entry":{"max-context":32768}}}}));
        assert_eq!(s.outbox.last().unwrap()["args"][2]["revision"], "r1");
        let cfg = refuse(&mut s);
        assert_eq!(cfg["engine"]["port"], 9);
        assert_eq!(cfg["models"][1], json!({"alias":"fn-2","model":"/m/FN-Q8.basalt","max-context":32768}));
        // another version of a model that is in the config: its entry is pointed at the pack, whatever else changed
        let (mut s, _, two) = two_versions();
        s.config =
            json!({"text":r#"{"models":[{"alias":"fn","model":"/m/FN-Q1.basalt","kv":"int8"}]}"#,"revision":"r1"});
        s.use_version(&two);
        let id = s.outbox.last().unwrap()["id"].clone();
        s.receive(json!({"id":id,"reply":{"memory":{"verdict":"fits","context":262144}}}));
        assert_eq!(s.outbox.last().unwrap()["args"][2]["revision"], "r1");
        let cfg = refuse(&mut s);
        assert_eq!(cfg["engine"]["port"], 9);
        assert_eq!(cfg["models"][0]["model"], "/m/FN-Q8.basalt");
        assert_eq!(cfg["models"][0]["kv"], "fp16", "settings by hand stay");
    }
}

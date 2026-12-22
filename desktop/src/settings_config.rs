// Inline drafts have their own validation lifetime, separate from the Salty review dialog.
use crate::state::*;
use serde_json::{Value, json};

/// Shown when the file changed on disk under an edit in the Settings editor. Discard loads the new version.
pub(crate) const CHANGED_UNDER_EDITOR: &str =
    "The server config changed on disk; your edits are kept, and Discard loads the new version.";

/// The body of a config write: the text, and the revision of the file it was made from when the Manager gave one (an
/// older Manager gives none, and ignores a field it does not know).
pub(crate) fn config_body(text: &str, revision: &Value) -> Value {
    let mut body = json!({"text": text});
    if revision.is_string() {
        body["revision"] = revision.clone();
    }
    body
}

/// The Manager refused a write because the file is no longer the revision it was made from.
pub(crate) fn config_changed(error: &str) -> bool {
    error == basalt_common::CONFIG_CHANGED
}

/// Makes the change again on the config text it is given.
pub(crate) type Remake = std::rc::Rc<dyn Fn(&State, &str) -> Result<String, String>>;
/// What runs once the write went through: the text written and the Manager's reply.
type Written = Box<dyn FnOnce(&mut State, String, &Value)>;

impl State {
    /// Write one change to the config. `draft` is the change made on the config of `revision`; `make` makes it again on
    /// any other text. A write the Manager refuses because the file changed meanwhile reads the file and writes the
    /// change made on that, once; `done` runs with the text and the reply of the write that went through, `failed`
    /// when it did not (the error is in `error`).
    pub(crate) fn put_change(
        &mut self,
        revision: Value,
        draft: String,
        make: Remake,
        done: impl FnOnce(&mut State, String, &Value) + 'static,
    ) {
        self.put_change_or(revision, draft, make, done, |_| {});
    }

    pub(crate) fn put_change_or(
        &mut self,
        revision: Value,
        draft: String,
        make: Remake,
        done: impl FnOnce(&mut State, String, &Value) + 'static,
        failed: impl FnOnce(&mut State) + 'static,
    ) {
        self.put_once(revision, draft, make, Box::new(done), Box::new(failed), true);
    }

    fn put_once(
        &mut self,
        revision: Value,
        draft: String,
        make: Remake,
        done: Written,
        failed: Box<dyn FnOnce(&mut State)>,
        retry: bool,
    ) {
        let args = json!(["PUT", "/m/v1/config", config_body(&draft, &revision)]);
        self.request("manager:request", args, move |s, result| match result {
            Ok(reply) => done(s, draft, &reply),
            Err(e) if retry && config_changed(&e) => {
                s.request("manager:request", json!(["GET", "/m/v1/config"]), move |s, result| match result {
                    Ok(config) => {
                        s.accept_config(config.clone());
                        match make(s, text(&config["text"])) {
                            Ok(draft) => s.put_once(config["revision"].clone(), draft, make, done, failed, false),
                            Err(e) => {
                                s.error = e;
                                failed(s);
                            }
                        }
                    }
                    Err(e) => {
                        s.error = e;
                        failed(s);
                    }
                });
            }
            Err(e) => {
                if config_changed(&e) {
                    s.refresh_config();
                    s.error = "The config file changed on disk again, so nothing was saved. Try once more.".into();
                } else {
                    s.error = e;
                }
                failed(s);
            }
        });
    }

    // Manager notifications and the save response can arrive in either order.
    // A read started before a confirmed write must never restore the old file.
    pub(crate) fn refresh_config(&mut self) {
        self.config_read_generation += 1;
        let generation = self.config_read_generation;
        self.request("manager:request", json!(["GET", "/m/v1/config"]), move |s, result| {
            if s.config_read_generation != generation {
                return;
            }
            match result {
                Ok(config) => {
                    s.accept_config(config);
                    if s.shows_config() && s.data("draft-base") == &s.config["text"] {
                        s.validate_settings_draft();
                    }
                }
                Err(error) => {
                    s.error = error;
                    s.plans.config_ready = false;
                    s.invalidate_fit(false);
                    return;
                }
            }
            if s.page == Page::Models {
                s.plans.config_ready = true;
                s.resume_fit();
            }
        });
    }

    pub(crate) fn config_written(&mut self, source: String, reply: &Value) {
        self.config_read_generation += 1;
        let mut config = self.config.clone();
        config["text"] = Value::String(source);
        config["revision"] = reply["revision"].clone();
        config["valid"] = json!(true);
        config["problems"] = json!([]);
        self.accept_config(config);
    }

    pub(crate) fn accept_config(&mut self, config: Value) {
        if self.config["text"] != config["text"] {
            self.invalidate_fit(false);
        }
        self.config = config;
        let Some(base) = self.data("draft-base").as_str() else { return };
        let draft = self.field("settings-draft");
        let saved = text(&self.config["text"]);
        if draft == base || draft == saved {
            self.discard_settings_draft();
        } else if self.shows_config() && base != saved {
            self.error = CHANGED_UNDER_EDITOR.into();
        }
    }

    pub fn refresh_settings_storage(&mut self) {
        const STORAGE: &str = "/m/v1/storage";
        if !self.shows_storage() || self.data("reading-storage") == true {
            return;
        }
        self.cache.insert("reading-storage".into(), json!(true));
        self.request("manager:request", json!(["GET", STORAGE]), |s, reply| {
            s.cache.remove("reading-storage");
            if s.shows_storage()
                && let Ok(storage) = reply
            {
                s.cache.insert(STORAGE.into(), storage);
            }
        });
    }
    pub fn discard_settings_draft(&mut self) {
        self.settings_revision();
        self.cache.insert("draft-base".into(), json!(text(&self.config["text"])));
        self.fields.insert("settings-draft", text(&self.config["text"]).into());
        self.cache.remove("settings-checked");
        self.cache.remove("settings-checking");
        self.cache.insert("settings-check".into(), self.config.clone());
    }

    pub fn settings_revision(&mut self) -> u64 {
        let revision = self.data("settings-revision").as_u64().unwrap_or_default().wrapping_add(1);
        self.cache.insert("settings-revision".into(), json!(revision));
        self.cache.remove("settings-checked");
        self.cache.remove("settings-check");
        self.cache.insert("settings-checking".into(), json!(true));
        revision
    }

    pub fn settings_syntax_ok(&mut self) -> bool {
        let cleaned = self
            .field("settings-draft")
            .split('\n')
            .map(|l| if l.trim_start().starts_with("//") { "" } else { l })
            .collect::<Vec<_>>()
            .join("\n");
        if let Err(e) = serde_json::from_str::<Value>(&cleaned) {
            self.cache.remove("settings-checking");
            self.cache.insert("settings-check".into(), json!({"syntax":"Invalid syntax","line":e.line().max(1)}));
            return false;
        }
        true
    }
    pub fn validate_settings_draft(&mut self) {
        if !self.shows_config() {
            return;
        }
        let revision = self.settings_revision();
        if self.settings_syntax_ok() {
            self.check_settings_revision(revision);
        }
    }
    pub fn check_settings_revision(&mut self, revision: u64) {
        if !self.shows_config() || self.data("settings-revision") != revision || self.data("settings-checking") != true
        {
            return;
        }
        let draft = self.field("settings-draft").to_owned();
        self.request("manager:request", json!(["POST","/m/v1/config/check",{"text":draft}]), move |s, result| {
            if !s.shows_config() || s.data("settings-revision") != revision || draft != s.field("settings-draft") {
                return;
            }
            s.cache.remove("settings-checking");
            match result {
                Ok(check) => {
                    s.cache.insert("settings-check".into(), check);
                    s.cache.insert("settings-checked".into(), json!(draft));
                }
                Err(message) => {
                    s.cache.insert("settings-check".into(), json!({"error":message}));
                }
            }
        });
    }

    pub fn can_save_settings(&self) -> bool {
        let draft = self.field("settings-draft");
        self.shows_config()
            && self.modal.is_none()
            && self.data("settings-viewing") != true
            && self.data("engine-busy") != true
            && self.data("config-busy") != true
            && self.data("draft-base") == &self.config["text"]
            && self.config["text"].as_str().is_some_and(|saved| saved != draft)
            && self.data("settings-checked").as_str() == Some(draft)
            && self.data("settings-check")["valid"] == true
    }

    pub fn save_settings_draft(&mut self) {
        if self.can_save_settings() {
            self.write_config(
                json!(["PUT", "/m/v1/config", config_body(self.field("settings-draft"), &self.config["revision"])]),
                self.server["state"] == "running",
            );
        }
    }
}

impl State {
    pub fn setting_value(&self, key: &str) -> u64 {
        match key {
            "settings-keep" => self.data("/m/v1/settings")["engine_keep"].as_u64().unwrap_or(3),
            "settings-port" => self.sharing()["share_port"].as_u64().unwrap_or_default(),
            _ => self.draft_cache().ok().and_then(|cfg| cfg["engine"][key].as_u64()).unwrap_or_default(),
        }
    }
    pub fn draft_cache(&self) -> Result<Value, String> {
        let cfg = crate::entry::config(self.field("settings-draft"))?;
        if !cfg["engine"].is_null() && !cfg["engine"].is_object() {
            return Err("The engine settings must be a JSON object.".into());
        }
        Ok(cfg)
    }
    pub fn revert_setting(&mut self, key: &'static str) {
        self.cache.remove(&format!("typing-{key}"));
        self.cache.remove(&format!("error-{key}"));
        self.fields.insert(key, self.setting_value(key).to_string());
    }
    pub fn commit_setting(&mut self, key: &'static str) {
        if !self.shows_number(key) || self.modal.is_some() || self.data(&format!("typing-{key}")) != true {
            return;
        }
        let (min, max, why) = match key {
            "settings-keep" => (0, 50, "From 0 to 50"),
            "settings-port" => (1024, 65535, "From 1024 to 65535"),
            "conversation-cache-mib" | "conversation-cache-disk-mib" => (0, 10_000_000, "A number of MiB, or 0"),
            _ => return,
        };
        let parsed = self.field(key).trim().replace([',', '_', ' '], "").parse::<u64>();
        let Some(n) = parsed.ok().filter(|v| (min..=max).contains(v)) else {
            self.cache.insert(format!("error-{key}"), json!(why));
            return;
        };
        if n == self.setting_value(key) {
            self.revert_setting(key);
            return;
        }
        match key {
            "settings-keep" if self.data("/m/v1/settings").is_object() => {
                self.patch_preferences(json!({"engine_keep":n}))
            }
            "settings-port" => self.update_share_port(n as u32),
            "settings-keep" => return,
            _ => {
                let Ok(mut cfg) = self.draft_cache() else {
                    self.cache.insert(format!("error-{key}"), json!("Check the config before editing the limit."));
                    return;
                };
                crate::cache_settings::set_limit(&mut cfg, key, n);
                self.fields.insert("settings-draft", format!("{cfg:#}\n"));
                self.validate_settings_draft();
            }
        }
        self.cache.remove(&format!("typing-{key}"));
        self.fields.insert(key, n.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn settings_storage_refresh_is_single_flight_and_ignores_late_replies() {
        let mut s = State::default();
        s.page = Page::Engine;
        s.server_tab = ServerTab::Config;
        s.refresh_settings_storage();
        s.refresh_settings_storage();
        assert_eq!(s.outbox.len(), 1);
        assert_eq!(s.outbox[0]["args"], json!(["GET", "/m/v1/storage"]));
        s.page = Page::Chat;
        s.receive(json!({"id":1,"reply":{"ok":true,"value":{"drives":[]}}}));
        assert!(s.data("/m/v1/storage").is_null());
        s.refresh_settings_storage();
        assert_eq!(s.outbox.len(), 1);
    }

    #[test]
    fn concurrent_config_changes_preserve_unsaved_edits_and_block_writes() {
        let mut s = State::default();
        s.page = Page::Engine;
        s.server_tab = ServerTab::Config;
        s.config = json!({"text":"{}"});
        s.discard_settings_draft();
        let draft = r#"{"models":[]}"#;
        s.fields.insert("settings-draft", draft.into());
        s.validate_settings_draft();
        s.receive(json!({"id":1,"reply":{"ok":true,"value":{"valid":true}}}));
        assert!(s.can_save_settings());
        s.receive(json!({"event":"stream:message","data":{"type":"config"}}));
        s.receive(json!({"id":2,"reply":{"ok":true,"value":{"text":"{\"version\":2}"}}}));
        assert_eq!(s.field("settings-draft"), draft);
        assert_eq!(s.data("draft-base"), "{}");
        assert!(!s.can_save_settings());
        assert!(s.error.contains("server config changed"));
    }

    #[test]
    fn inline_config_checks_ignore_stale_replies_and_guard_writes() {
        let mut s = State::default();
        s.page = Page::Engine;
        s.server_tab = ServerTab::Config;
        s.config = json!({"text":"{}"});
        s.discard_settings_draft();
        s.fields.insert("settings-draft", "{\n bad}".into());
        s.validate_settings_draft();
        assert_eq!(s.data("settings-check")["line"], 2);
        assert_eq!(s.data("settings-check")["syntax"], "Invalid syntax");
        assert!(s.outbox.is_empty());
        for draft in ["{}", "// comment\n{\"models\":[]}"] {
            s.fields.insert("settings-draft", draft.into());
            s.validate_settings_draft();
        }
        let ids: Vec<_> = s.outbox.iter().map(|v| v["id"].clone()).collect();
        for (i, id) in ids.into_iter().enumerate() {
            s.receive(json!({"id":id,"reply":{"ok":true,"value":{"valid":true}}}));
            assert_eq!(s.can_save_settings(), i == 1);
        }
        s.save_settings_draft();
        s.save_settings_draft();
        assert_eq!(s.outbox.len(), 3);
        assert_eq!(s.outbox.last().unwrap()["args"], json!(["PUT","/m/v1/config",{"text":s.field("settings-draft")}]));
    }

    #[test]
    fn settings_numbers_validate_and_only_stage_config_limits() {
        let mut s = State::default();
        s.page = Page::Engine;
        s.server_tab = ServerTab::Config;
        s.config = json!({"text":"{\"models\":[]}"});
        s.discard_settings_draft();
        s.cache.insert("/m/v1/settings".into(), json!({"engine_keep":3}));
        let edit = |s: &mut State, key: &'static str, t: &str| {
            if key == "settings-keep" {
                s.server_tab = ServerTab::Versions
            } else {
                s.server_tab = ServerTab::Config
            };
            s.fields.insert(key, t.into());
            s.cache.insert(format!("typing-{key}"), json!(true));
            s.commit_setting(key);
        };
        edit(&mut s, "settings-keep", "51");
        assert_eq!(s.data("error-settings-keep"), "From 0 to 50");
        s.revert_setting("settings-keep");
        assert_eq!(s.field("settings-keep"), "3");
        assert!(s.outbox.is_empty());
        edit(&mut s, "conversation-cache-mib", "1,024");
        assert_eq!(s.draft_cache().unwrap()["engine"]["conversation-cache-mib"], 1024);
        assert_eq!(s.outbox.len(), 1);
        assert_eq!(s.outbox[0]["args"][1], "/m/v1/config/check");
        edit(&mut s, "settings-keep", "5");
        assert_eq!(s.outbox[1]["args"], json!(["PATCH","/m/v1/settings",{"engine_keep":5}]));
    }

    #[test]
    fn a_save_names_the_revision_it_was_made_from_and_a_refusal_keeps_the_edit() {
        let mut s = State::default();
        s.page = Page::Engine;
        s.server_tab = ServerTab::Config;
        s.config = json!({"text":"{}","revision":"r1"});
        s.discard_settings_draft();
        let draft = r#"{"models":[]}"#;
        s.fields.insert("settings-draft", draft.into());
        s.validate_settings_draft();
        s.receive(json!({"id":1,"reply":{"ok":true,"value":{"valid":true}}}));
        s.save_settings_draft();
        let put = s.outbox.last().unwrap().clone();
        assert_eq!(put["args"], json!(["PUT","/m/v1/config",{"text":draft,"revision":"r1"}]));
        // the file was saved by hand while the editor was open
        s.receive(json!({"id":put["id"],"reply":{"ok":false,"error":basalt_common::CONFIG_CHANGED}}));
        assert_eq!(
            s.error,
            "The server config changed on disk; your edits are kept, and Discard loads the new version."
        );
        assert_eq!(s.field("settings-draft"), draft);
        let read = s.outbox.last().unwrap().clone();
        assert_eq!(read["args"], json!(["GET", "/m/v1/config"]));
        s.receive(json!({"id":read["id"],"reply":{"ok":true,"value":{"text":"{\"version\":2}","revision":"r2"}}}));
        assert_eq!(s.field("settings-draft"), draft, "the edit is kept");
        assert!(!s.can_save_settings(), "and is not saved over the new file");
        assert!(s.error.contains("server config changed"));
        s.discard_settings_draft();
        assert_eq!(s.field("settings-draft"), "{\"version\":2}", "Discard loads the new version");
    }
}

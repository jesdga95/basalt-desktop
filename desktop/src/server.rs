use crate::state::*;
use serde_json::json;

#[path = "settings_config.rs"]
pub(crate) mod settings_config;
/// What the engine's refusal to unload a model or put it to sleep is called on screen: it answers a request.
pub(crate) const ANSWERING: &str = "The model is answering a request. Try again when the reply ends.";
/// What a model that did not load is called on screen: plain words, and where the reason is.
pub(crate) fn load_failed(name: &str) -> String {
    format!("{name} did not load. The Log on the Engine page says why.")
}

impl State {
    pub fn refresh_models(&mut self) {
        self.stop_plans();
        self.plans.inventory_ready = false;
        self.plans.config_ready = false;
        self.inventory();
        self.get("/m/v1/recommend", |s, v| s.setup.choices = v);
        self.fetch("/m/v1/speeds");
        self.refresh_config();
        self.get("/m/v1/hardware", |s, v| s.fit_hardware(v));
    }
    pub fn refresh_engine(&mut self) {
        self.get("/m/v1/engine", |s, v| s.engine = v);
        self.inventory();
        self.get("/m/v1/hardware", |s, v| s.hardware = v);
        self.refresh_doctor();
        self.fetch("/m/v1/machine");
        self.load_versions(false);
        self.fetch("/m/v1/settings");
    }
    pub fn refresh_doctor(&mut self) {
        const ROUTE: &str = "/m/v1/engine/doctor";
        if self.data("doctor-busy") == true {
            return;
        }
        self.cache.remove("doctor-error");
        self.cache.insert("doctor-busy".into(), json!(true));
        self.request("manager:request", json!(["GET", ROUTE]), |s, r| {
            s.cache.remove("doctor-busy");
            match r {
                Ok(v) => {
                    s.cache.insert(ROUTE.into(), v);
                }
                Err(msg) => {
                    s.cache.insert("doctor-error".into(), json!(msg));
                }
            }
        });
    }
    pub fn load_versions(&mut self, refresh: bool) {
        const RELEASES: &str = "/m/v1/engine/releases";
        if self.data("versions-loading") == true {
            return;
        }
        if self.error.starts_with("Could not refresh versions.") {
            self.error.clear();
        }
        self.cache.insert("versions-loading".into(), json!(true));
        let route = if refresh { "/m/v1/engine/releases?refresh=true" } else { RELEASES };
        self.request("manager:request", json!(["GET", route]), move |s, reply| {
            s.cache.remove("versions-loading");
            match reply {
                Ok(list) if list.is_array() => {
                    s.cache.insert(RELEASES.into(), list);
                    if refresh && s.page == Page::Engine {
                        s.notice = "Versions refreshed.".into();
                    }
                }
                other if s.page == Page::Engine => {
                    let reason = other.err().unwrap_or_else(|| "The Manager returned an invalid list.".into());
                    // nobody asked for the check that comes with the page: it says once that it failed, and nothing
                    // when GitHub only wants a pause
                    let limit = reason.starts_with(basalt_common::util::GITHUB_LIMIT);
                    if refresh || !limit && !s.versions_warned {
                        s.error = format!("Could not refresh versions. {reason}");
                    }
                    s.versions_warned |= !limit;
                }
                _ => {}
            }
        });
    }
    pub fn refresh_settings(&mut self) {
        self.get("/m/v1/hardware", |s, v| s.hardware = v);
        self.refresh_share();
        self.refresh_settings_storage();
        for route in ["settings", "devices", "machine"] {
            self.fetch(&format!("/m/v1/{route}"))
        }
    }
    pub(crate) fn refresh_config_tab(&mut self) {
        self.fetch("/m/v1/config/history");
        self.refresh_settings_storage();
        self.cache.remove("settings-viewing");
        if self.data("draft-base").is_null() {
            self.discard_settings_draft();
        }
        self.refresh_config();
    }
    pub fn server_op(&mut self, op: &str) {
        self.server_op_for(op, None)
    }
    pub(crate) fn server_op_for(&mut self, op: &str, model: Option<&str>) {
        if self.data("engine-busy") == true {
            return;
        }
        if op != "load" || self.recovery.as_ref().is_some_and(|r| Some(r.target.as_str()) != model) {
            self.recovery = None;
        }
        let route = format!("/m/v1/server/{op}");
        let args = match (op, model) {
            ("stop" | "start", None) => {
                self.cache.insert("engine-power".into(), json!(op));
                if op == "start" && self.starts_empty() {
                    json!(["POST", route, {"lazy": true}])
                } else {
                    json!(["POST", route])
                }
            }
            // The unversioned engine load routes operate on the last used model.
            ("load" | "unload", Some(id)) => json!(["POST",format!("/v1/{op}"),{"model":id}]),
            ("load", None) => json!(["POST", route, {}]),
            ("unload" | "wake" | "sleep", id) => json!(["POST",route,{"model":id.unwrap_or_else(|| self.model())}]),
            _ => {
                self.error = "Unknown engine action.".into();
                return;
            }
        };
        // a load started from the models list keeps its menu open to show the load
        if op != "load" {
            self.modal = None;
        }
        self.cache.insert("engine-busy".into(), json!(true));
        let loading = if op == "load" { model.map(str::to_owned) } else { None };
        let rest = matches!(op, "unload" | "sleep");
        self.request("manager:request", args, move |s, r| {
            s.cache.remove("engine-busy");
            let power = s.cache.remove("engine-power");
            if r.as_ref().is_err_and(|e| !e.contains(" did not load: ")) {
                s.recovery = None;
            }
            if r.is_err() {
                s.cache.remove("want-model");
                s.cache.remove("loading-model");
            }
            match r {
                Ok(v) if power.is_some() && v["state"].is_string() => {
                    let empty = list(&v["command"]).iter().any(|a| a == "--lazy");
                    s.cache.insert(crate::use_model::STARTED_EMPTY.into(), json!(empty));
                    // A stream event can already have advanced beyond the start reply.
                    if !(v["state"] == "starting" && s.server["state"] == "running") {
                        s.server = v;
                    }
                }
                // The engine's reason is a list of its flags; the person is told in words where to read it. Any other
                // error (no connection, a refusal by the Manager) is not in the log and is shown as it is.
                Err(e) => {
                    s.error = match &loading {
                        Some(id) if e.contains(" did not load: ") => load_failed(&s.display_name(id, "")),
                        _ if rest && e.to_lowercase().contains("request is running or queued") => ANSWERING.into(),
                        _ => e,
                    }
                }
                _ => {}
            }
            s.drive_model();
            s.get("/m/v1/server", |s, v| {
                s.server = v;
                s.drive_model();
            });
        });
    }
    pub fn switch_version(&mut self, tag: &str) {
        if self.switching() {
            return;
        }
        let installed = list(&self.engine["installed"]).iter().any(|v| v["tag"] == tag);
        self.cache.insert("switch-tag".into(), json!(tag));
        self.cache.remove("fit-version");
        if installed {
            let tag = tag.to_owned();
            self.get(&format!("/m/v1/engine/fit?tag={}", encode(&tag)), move |s, v| {
                if s.data("switch-tag") == &tag && s.page == Page::Engine && s.modal.is_none() {
                    s.cache.insert("fit-version".into(), v);
                    s.modal = Some("switch".into())
                }
            });
        } else {
            self.modal = Some("switch".into())
        }
    }
    pub fn edit_config(&mut self, draft: String) {
        self.cache.remove("salty-config");
        self.fields.insert("config", draft);
        self.cache.remove("check");
        self.cache.remove("checked-text");
        self.revise_config();
    }
    pub fn check_config(&mut self) {
        let draft = self.field("config").to_owned();
        let revision = self.data("config-revision").as_u64().unwrap_or_default() + 1;
        self.cache.insert("config-revision".into(), json!(revision));
        self.cache.remove("check");
        self.cache.remove("checked-text");
        self.modal = Some("config-review".into());
        self.focus = None;
        self.error.clear();
        self.request("manager:request", json!(["POST","/m/v1/config/check",{"text":draft}]), move |s, reply| {
            if s.modal.as_deref() != Some("config-review")
                || s.data("config-revision") != revision
                || s.field("config") != draft
            {
                return;
            }
            match reply {
                Ok(v) => {
                    s.cache.insert("check".into(), v);
                    s.cache.insert("checked-text".into(), json!(draft));
                }
                Err(e) => {
                    s.cache.insert("check".into(), json!({"error":e}));
                }
            }
        });
    }
    pub fn revise_config(&mut self) {
        self.error.clear();
        self.modal = Some("config".into());
        self.focus = Some("config");
    }
    pub fn can_save_config(&self) -> bool {
        let check = self.data("check");
        self.modal.as_deref() == Some("config-review")
            && check["valid"] == true
            && !text(&check["diff"]).is_empty()
            && self.data("checked-text").as_str() == Some(self.field("config"))
    }
    pub fn save_config(&mut self) {
        if !self.can_save_config() {
            self.error = "Check the current config before saving.".into();
            return;
        }
        // written over the file the diff on screen was against
        let body = crate::server::settings_config::config_body(self.field("config"), &self.data("check")["revision"]);
        let args = json!(["PUT", "/m/v1/config", body]);
        self.write_config(args, self.server["state"] == "running");
    }
    /// Stop the engine and start it again with the model `with`, or with the one that is loaded now when it is empty.
    pub(crate) fn restart_engine(&mut self, with: &str) {
        let back = if with.is_empty() { self.model() } else { with }.to_owned();
        let before = self.sole_model();
        self.cache.insert("engine-busy".into(), json!(true));
        self.request("manager:request", json!(["POST", "/m/v1/server/stop"]), move |s, r| {
            s.cache.remove("engine-busy");
            match r {
                Ok(_) => {
                    s.keep_model(&back);
                    s.remember_before(before);
                    s.server_op("start")
                }
                Err(e) => {
                    s.error = format!("Config saved, but the engine could not stop. {e}");
                    s.get("/m/v1/server", |s, v| s.server = v)
                }
            }
        });
    }
    fn write_config(&mut self, args: serde_json::Value, restart: bool) {
        if self.data("config-busy") == true || self.data("engine-busy") == true {
            return;
        }
        let modal = self.modal.clone();
        let submitted = args[2]["text"].as_str().map(str::to_owned);
        self.cache.insert("config-busy".into(), json!(true));
        self.error.clear();
        self.request("manager:request", args, move |s, r| {
            s.cache.remove("config-busy");
            let reply = match r {
                Ok(reply) => reply,
                Err(e) => {
                    if crate::server::settings_config::config_changed(&e) {
                        s.config_refused(modal.as_deref());
                    } else {
                        s.error = e;
                    }
                    return;
                }
            };
            s.invalidate_fit(false);
            if s.modal == modal {
                s.modal = None;
            }
            s.notice =
                if modal.as_deref() == Some("rollback") { "Restored the saved config." } else { "Config saved." }
                    .into();
            if let Some(source) = submitted {
                s.config_written(source, &reply);
            }
            s.cache.remove("settings-viewing");
            s.refresh_config();
            s.fetch("/m/v1/config/history");
            if restart {
                s.restart_engine("")
            }
        });
    }
    /// A save or rollback the Manager refused because the file changed on disk since it was read. Nothing is lost: the
    /// edit stays where it is, and the file is read again so the next check or save is of what is there now.
    fn config_refused(&mut self, modal: Option<&str>) {
        self.refresh_config();
        match modal {
            Some("config-review") => {
                self.cache.insert(
                    "check".into(),
                    json!({"error":"The config file changed on disk, so nothing was saved; Try again checks your edit against the new file."}),
                );
                self.cache.remove("checked-text");
            }
            Some("rollback") => {
                self.modal = None;
                self.error =
                    "The config file changed on disk, so nothing was restored. Check the changes and try again.".into();
                let id = text(self.data("rollback-id")).to_owned();
                self.view_save(&id);
            }
            _ => self.error = crate::server::settings_config::CHANGED_UNDER_EDITOR.into(),
        }
    }
    pub fn view_save(&mut self, id: &str) {
        if !self.shows_config() || id.is_empty() {
            return;
        }
        self.cache.insert("view-save".into(), json!(id));
        let id = id.to_owned();
        self.get(&format!("/m/v1/config/history/{}", encode(&id)), move |s, v| {
            if s.shows_config() && s.modal.is_none() && s.data("view-save") == &id && v["id"] == id {
                s.cache.insert("saved".into(), v);
                s.cache.insert("settings-viewing".into(), json!(true));
            }
        });
    }
    pub fn ask_rollback(&mut self) {
        if !self.shows_config()
            || self.modal.is_some()
            || self.data("settings-viewing") != true
            || text(&self.data("saved")["diff"]).is_empty()
        {
            return;
        }
        self.cache.insert("rollback-id".into(), self.data("saved")["id"].clone());
        self.modal = Some("rollback".into());
    }
    pub fn rollback(&mut self) {
        let id = text(self.data("rollback-id"));
        if self.modal.as_deref() != Some("rollback")
            || !self.shows_config()
            || id.is_empty()
            || self.data("saved")["id"] != id
        {
            return;
        }
        let mut body = json!({"id":id});
        if self.data("saved")["revision"].is_string() {
            body["revision"] = self.data("saved")["revision"].clone();
        }
        self.write_config(json!(["POST", "/m/v1/config/rollback", body]), false);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_model_that_does_not_load_says_so_in_words_not_in_engine_flags() {
        let mut s = State::default();
        s.server = json!({"state":"running"});
        s.frame = json!({"models":[{"id":"gemma","status":{"value":"unloaded"}}]});
        s.ask_engine_for("load", Some("gemma"));
        let reason = "gemma did not load: --max-context 65536 needs 3435 MiB; lower --max-context or use --kv fp8";
        s.receive(json!({"id":s.outbox[0]["id"],"reply":{"ok":false,"error":reason}}));
        assert_eq!(s.error, "gemma did not load. The Log on the Engine page says why.");
        assert!(!s.error.contains("--"));
    }
    /// The engine words its refusal for an API client. Unload answers with a message and sleep with a reason, which
    /// arrives with a capital.
    #[test]
    fn a_refusal_to_unload_or_sleep_while_answering_is_said_in_words() {
        for (op, reason) in [("unload", "a request is running or queued"), ("sleep", "A request is running or queued.")]
        {
            let mut s = State::default();
            s.server = json!({"state":"running"});
            s.frame = json!({"models":[{"id":"gemma","status":{"value":"loaded"}}]});
            s.ask_engine_for(op, Some("gemma"));
            s.confirm_engine();
            s.receive(json!({"id":s.outbox[0]["id"],"reply":{"ok":false,"error":reason}}));
            assert_eq!(s.error, "The model is answering a request. Try again when the reply ends.");
        }
    }
    #[test]
    fn a_load_that_never_reached_the_engine_keeps_its_own_reason() {
        for reason in ["the engine is not running: start it from the Engine page", "The Manager disconnected."] {
            let mut s = State::default();
            s.server = json!({"state":"running"});
            s.frame = json!({"models":[{"id":"gemma","status":{"value":"unloaded"}}]});
            s.ask_engine_for("load", Some("gemma"));
            s.receive(json!({"id":s.outbox[0]["id"],"reply":{"ok":false,"error":reason}}));
            assert_eq!(s.error, reason);
        }
    }
    #[test]
    fn config_validation_is_tied_to_exact_draft() {
        let mut s = State::default();
        s.edit_config("{}".into());
        s.check_config();
        s.fields.insert("config", "bad".into());
        s.receive(json!({"id":1,"reply":{"ok":true,"value":{"valid":true,"diff":"+{}"}}}));
        s.save_config();
        assert_eq!(s.outbox.len(), 1);
        assert!(!s.error.is_empty());
    }
    #[test]
    fn edits_and_newer_reviews_supersede_old_results_even_for_the_same_text() {
        let mut s = State::default();
        s.edit_config("{}".into());
        s.check_config();
        s.revise_config();
        s.check_config();
        s.receive(json!({"id":2,"reply":{"ok":true,"value":{"valid":true,"diff":""}}}));
        s.receive(json!({"id":1,"reply":{"ok":true,"value":{"valid":true,"diff":"+{}"}}}));
        assert_eq!(s.data("check")["diff"], "");
        assert!(!s.can_save_config());
        s.save_config();
        assert_eq!(s.outbox.len(), 2);
        s.check_config();
        s.modal = None;
        s.receive(json!({"id":3,"reply":{"ok":false,"error":"late"}}));
        assert!(s.data("check").is_null());
        assert!(s.error.is_empty());
    }

    #[test]
    fn a_whole_suggestion_opens_the_editor_before_review() {
        let mut s = State::default();
        let body = r#"{"models":[]}"#;
        s.review(&crate::entry::Suggestion::Config(body.into()));
        assert_eq!(s.modal.as_deref(), Some("config"));
        assert_eq!(s.focus, Some("config"));
        assert_eq!(s.field("config"), body);
        assert!(s.outbox.iter().all(|r| r["args"][0] == "GET"));
    }

    #[test]
    fn adding_a_pack_never_overwrites_the_open_config() {
        let mut s = State::default();
        s.config = json!({"text":"{\"models\":[],\"engine\":{\"port\":7}}"});
        s.add_pack(&json!({"path":"/packs/q.basalt","file":"q.basalt"}));
        assert!(s.field("config").contains("port"));
        assert!(s.outbox.is_empty());
    }

    #[test]
    fn rollback_requires_the_reviewed_save_and_ignores_double_submit() {
        let mut s = State::default();
        s.page = Page::Engine;
        s.server_tab = ServerTab::Config;
        s.view_save("1");
        s.view_save("2");
        s.receive(json!({"id":1,"reply":{"ok":true,"value":{"id":"1","diff":"older"}}}));
        assert!(s.modal.is_none());
        s.receive(json!({"id":2,"reply":{"ok":true,"value":{"id":"2","diff":"newer"}}}));
        s.rollback();
        assert_eq!(s.outbox.len(), 2);
        s.ask_rollback();
        s.rollback();
        s.rollback();
        assert_eq!(s.outbox.len(), 3);
        assert_eq!(s.outbox[2]["args"], json!(["POST","/m/v1/config/rollback",{"id":"2"}]));
        s.receive(json!({"id":3,"reply":{"ok":false,"error":"refused"}}));
        assert_eq!(s.error, "refused");
        assert_eq!(s.modal.as_deref(), Some("rollback"));
    }
    #[test]
    fn failed_stop_after_save_does_not_send_start() {
        let mut s = State::default();
        s.server = json!({"state":"running"});
        s.edit_config("{}".into());
        s.check_config();
        s.receive(json!({"id":1,"reply":{"ok":true,"value":{"valid":true,"diff":"+{}"}}}));
        s.save_config();
        s.receive(json!({"id":2,"reply":{"ok":true,"value":{}}}));
        let stop = s.outbox.last().unwrap();
        assert_eq!(stop["args"][1], "/m/v1/server/stop");
        s.receive(json!({"id":stop["id"],"reply":{"ok":false,"error":"busy"}}));
        assert!(s.error.contains("busy"));
        assert!(s.outbox.iter().all(|v| v["args"][1] != "/m/v1/server/start"));
    }
    #[test]
    fn a_refused_save_from_the_review_keeps_the_edit_and_offers_a_check_against_the_new_file() {
        let mut s = State::default();
        s.config = json!({"text":"{}","revision":"r1"});
        s.edit_config("{\"models\":[]}".into());
        s.check_config();
        s.receive(json!({"id":1,"reply":{"ok":true,"value":{"valid":true,"diff":"+x","revision":"r7"}}}));
        s.save_config();
        let put = s.outbox.last().unwrap().clone();
        assert_eq!(put["args"][2], json!({"text":"{\"models\":[]}","revision":"r7"}), "the file the diff was against");
        s.receive(json!({"id":put["id"],"reply":{"ok":false,"error":basalt_common::CONFIG_CHANGED}}));
        assert_eq!(s.field("config"), "{\"models\":[]}");
        assert_eq!(s.modal.as_deref(), Some("config-review"));
        assert_eq!(
            s.data("check")["error"],
            "The config file changed on disk, so nothing was saved; Try again checks your edit against the new file."
        );
        assert!(!s.can_save_config());
        s.check_config();
        assert_eq!(s.outbox.last().unwrap()["args"][1], "/m/v1/config/check");
    }
    #[test]
    fn a_refused_rollback_closes_its_question_and_shows_the_saved_version_against_the_new_file() {
        let mut s = State::default();
        s.page = Page::Engine;
        s.server_tab = ServerTab::Config;
        s.view_save("2");
        s.receive(json!({"id":1,"reply":{"ok":true,"value":{"id":"2","diff":"newer","revision":"r1"}}}));
        s.ask_rollback();
        s.rollback();
        let post = s.outbox.last().unwrap().clone();
        assert_eq!(post["args"], json!(["POST","/m/v1/config/rollback",{"id":"2","revision":"r1"}]));
        s.receive(json!({"id":post["id"],"reply":{"ok":false,"error":basalt_common::CONFIG_CHANGED}}));
        assert!(s.modal.is_none());
        assert_eq!(
            s.error,
            "The config file changed on disk, so nothing was restored. Check the changes and try again."
        );
        assert!(s.outbox.iter().any(|q| q["args"] == json!(["GET", "/m/v1/config/history/2"])));
    }
}

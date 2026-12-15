use crate::state::*;
use serde_json::json;

#[path = "settings_config.rs"]
mod settings_config;
impl State {
    pub fn refresh_models(&mut self) {
        self.plans.inventory_ready = false;
        self.plans.config_ready = false;
        self.inventory();
        self.get("/m/v1/recommend", |s, v| s.setup.choices = v);
        self.fetch("/m/v1/speeds");
        self.request("manager:request", json!(["GET", "/m/v1/config"]), |s, r| {
            match r {
                Ok(v) => s.config = v,
                Err(e) => s.error = e,
            }
            s.plans.config_ready = true;
            s.plan_models();
        });
        self.get("/m/v1/hardware", |s, v| s.hardware = v);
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
                    s.error = format!("Could not refresh versions. {reason}");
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
        self.get("/m/v1/config", |s, v| {
            let clean = s.data("draft-base").as_str() == Some(s.field("settings-draft"));
            s.config = v;
            if s.shows_config() {
                if clean || s.field("settings-draft") == text(&s.config["text"]) {
                    s.discard_settings_draft();
                }
                if s.data("draft-base").as_str() != Some(text(&s.config["text"])) {
                    s.error =
                        "The server config changed. Copy your edits before discarding this draft to reload.".into();
                } else {
                    s.validate_settings_draft()
                }
            }
        });
    }
    pub fn server_op(&mut self, op: &str) {
        self.server_op_for(op, None)
    }
    pub(crate) fn server_op_for(&mut self, op: &str, model: Option<&str>) {
        if self.data("engine-busy") == true {
            return;
        }
        let route = format!("/m/v1/server/{op}");
        let args = match (op, model) {
            ("stop" | "start", None) => {
                self.cache.insert("engine-power".into(), json!(op));
                json!(["POST", route])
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
        self.modal = None;
        self.cache.insert("engine-busy".into(), json!(true));
        self.request("manager:request", args, |s, r| {
            s.cache.remove("engine-busy");
            let power = s.cache.remove("engine-power");
            match r {
                Ok(v) if power.is_some() && v["state"].is_string() => {
                    // A stream event can already have advanced beyond the start reply.
                    if !(v["state"] == "starting" && s.server["state"] == "running") {
                        s.server = v;
                    }
                }
                Err(e) => s.error = e,
                _ => {}
            }
            s.get("/m/v1/server", |s, v| s.server = v);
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
        let args = json!(["PUT","/m/v1/config",{"text":self.field("config")}]);
        self.write_config(args, self.server["state"] == "running");
    }
    pub(crate) fn restart_engine(&mut self) {
        self.cache.insert("engine-busy".into(), json!(true));
        self.request("manager:request", json!(["POST", "/m/v1/server/stop"]), |s, r| {
            s.cache.remove("engine-busy");
            match r {
                Ok(_) => s.server_op("start"),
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
            if let Err(e) = r {
                s.error = e;
                return;
            }
            s.plans.answers.clear();
            if s.modal == modal {
                s.modal = None;
            }
            s.notice =
                if modal.as_deref() == Some("rollback") { "Restored the saved config." } else { "Config saved." }
                    .into();
            s.get("/m/v1/config", move |s, v| {
                let reload = s.field("settings-draft") == text(&s.config["text"])
                    || submitted.as_deref().is_none_or(|t| t == s.field("settings-draft"));
                s.config = v;
                if reload && s.data("draft-base").is_string() {
                    s.cache.remove("settings-viewing");
                    s.discard_settings_draft();
                }
            });
            s.fetch("/m/v1/config/history");
            if restart {
                s.restart_engine()
            }
        });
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
        self.write_config(json!(["POST","/m/v1/config/rollback",{"id":id}]), false);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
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
}

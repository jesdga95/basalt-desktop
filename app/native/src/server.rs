use crate::state::*;
use serde_json::json;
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
        self.fetch("/m/v1/engine/doctor");
        self.fetch("/m/v1/engine/releases");
    }
    pub fn refresh_settings(&mut self) {
        for route in ["settings", "devices", "storage", "machine", "share", "config/history"] {
            self.fetch(&format!("/m/v1/{route}"))
        }
        self.inventory();
        self.get("/m/v1/config", |s, v| s.config = v);
        self.get("/m/v1/engine", |s, v| s.engine = v);
    }
    pub fn server_op(&mut self, op: &str) {
        if self.data("engine-busy") == true {
            return;
        }
        let route = format!("/m/v1/server/{op}");
        let args = match op {
            "stop" | "start" => json!(["POST", route]),
            "load" => json!(["POST", route, {}]),
            "unload" | "wake" | "sleep" => json!(["POST",route,{"model":self.model()}]),
            _ => {
                self.error = "Unknown engine action.".into();
                return;
            }
        };
        self.modal = None;
        self.cache.insert("engine-busy".into(), json!(true));
        self.request("manager:request", args, |s, r| {
            s.cache.remove("engine-busy");
            if let Err(e) = r {
                s.error = e;
            }
            s.get("/m/v1/server", |s, v| s.server = v);
        });
    }
    pub fn switch_version(&mut self, tag: &str) {
        if self.switching() {
            return;
        }
        self.cache.remove(&format!("job/switch-{tag}"));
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
        self.fields.insert("config", draft);
        self.cache.remove("check");
        self.modal = Some("config".into());
        self.focus = Some("config")
    }
    pub fn check_config(&mut self) {
        let draft = self.field("config").to_owned();
        self.post("/m/v1/config/check", json!({"text":draft}), move |s, v| {
            if s.field("config") == draft {
                s.cache.insert("check".into(), v);
                s.cache.insert("checked-text".into(), json!(draft));
            }
        })
    }
    pub fn save_config(&mut self) {
        if self.data("check")["valid"] != true || text(self.data("checked-text")) != self.field("config") {
            self.error = "Check the current config before saving.".into();
            return;
        }
        let args = json!(["PUT","/m/v1/config",{"text":self.field("config")}]);
        self.call("manager:request", args, |s, _| {
            s.modal = None;
            s.notice = "Config saved.".into();
            s.get("/m/v1/config", |s, v| s.config = v);
            s.fetch("/m/v1/config/history")
        });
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
        s.receive(json!({"id":1,"reply":{"ok":true,"value":{"valid":true}}}));
        s.save_config();
        assert_eq!(s.outbox.len(), 1);
        assert!(!s.error.is_empty());
    }
    #[test]
    fn adding_a_pack_never_overwrites_the_open_config() {
        let mut s = State::default();
        s.config = json!({"text":"{\"models\":[],\"engine\":{\"port\":7}}"});
        s.add_pack(&json!({"path":"/packs/q.basalt","file":"q.basalt"}));
        assert!(s.field("config").contains("port"));
        assert!(s.outbox.is_empty());
    }
}

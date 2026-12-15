use crate::state::*;
use serde_json::{Value as V, json};
impl State {
    pub fn refresh_models(&mut self) {
        self.get("/m/v1/models", |s, v| s.models = v);
        self.get("/m/v1/recommend", |s, v| s.setup.choices = v);
        self.fetch("/m/v1/speeds");
        self.get("/m/v1/config", |s, v| s.config = v);
        self.get("/m/v1/hardware", |s, v| s.hardware = v);
    }
    pub fn refresh_engine(&mut self) {
        self.get("/m/v1/engine", |s, v| s.engine = v);
        self.get("/m/v1/models", |s, v| s.models = v);
        self.get("/m/v1/hardware", |s, v| s.hardware = v);
        self.fetch("/m/v1/engine/doctor");
        self.fetch("/m/v1/engine/releases");
    }
    pub fn refresh_settings(&mut self) {
        for route in ["settings", "devices", "storage", "machine", "share", "config/history"] {
            self.fetch(&format!("/m/v1/{route}"))
        }
        self.get("/m/v1/models", |s, v| s.models = v);
        self.get("/m/v1/config", |s, v| s.config = v);
        self.get("/m/v1/engine", |s, v| s.engine = v);
    }
    pub fn server_op(&mut self, op: &str) {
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
        self.call("manager:request", args, |s, _| s.get("/m/v1/server", |s, v| s.server = v));
    }
    pub fn switch_version(&mut self, tag: &str) {
        let installed = list(&self.engine["installed"]).iter().any(|v| v["tag"] == tag);
        self.cache.insert("switch-tag".into(), json!(tag));
        self.cache.remove("fit-version");
        if installed {
            let tag = tag.to_owned();
            self.get(&format!("/m/v1/engine/fit?tag={}", encode(&tag)), move |s, v| {
                if s.data("switch-tag") == &tag {
                    s.cache.insert("fit-version".into(), v);
                    s.modal = Some("switch".into())
                }
            });
        } else {
            self.modal = Some("switch".into())
        }
    }
    pub fn download_options(&mut self, id: String) {
        let repo = text(&self.catalog(&id)["repo"]).to_owned();
        if repo.is_empty() {
            self.error = "No download repository is listed for this model.".into();
            return;
        }
        self.modal = Some("download".into());
        self.cache.insert("download-id".into(), json!(id));
        self.cache.remove("packs");
        self.get(&format!("/m/v1/models/files?repo={}", encode(&repo)), move |s, v| {
            if s.data("download-id") == &id {
                s.cache.insert("packs".into(), v);
            }
        });
    }
    pub fn download(&mut self, file: &str) {
        let repo = text(&self.catalog(text(self.data("download-id")))["repo"]);
        let body = json!({"repo":repo,"file":file});
        self.modal = None;
        self.post("/m/v1/models/download", body, |s, _| s.refresh_models());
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
    pub fn add_pack(&mut self, file: &V) {
        let path = text(&file["path"]);
        let draft = text(&self.config["text"])
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut cfg = if draft.trim().is_empty() {
            json!({})
        } else {
            match serde_json::from_str::<V>(&draft) {
                Ok(v) if v.is_object() => v,
                _ => {
                    self.error = "Fix the config JSON before adding a model.".into();
                    return;
                }
            }
        };
        if cfg["models"].is_null() {
            cfg["models"] = json!([])
        }
        let Some(models) = cfg["models"].as_array_mut() else {
            self.error = "The config needs a models array.".into();
            return;
        };
        if !models.iter().any(|v| v["model"] == path) {
            let stem = text(&file["file"]).split('.').next().unwrap_or_default().to_ascii_lowercase();
            let alias = stem.replace(|c: char| !c.is_ascii_alphanumeric(), "-");
            models.push(json!({"model":path,"alias":alias}));
        }
        self.edit_config(format!("{cfg:#}\n"));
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

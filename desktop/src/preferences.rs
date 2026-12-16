use crate::state::*;
use serde_json::{Value as V, json};

const SETTINGS: &str = "/m/v1/settings";
const DEVICES: &str = "/m/v1/devices";

#[derive(Clone, Debug, PartialEq)]
pub enum Removal {
    Device(V),
    Server(V),
    Pack(V),
}
impl Removal {
    fn on_page(&self, s: &State) -> bool {
        s.tab() == if matches!(self, Self::Pack(_)) { ServerTab::Storage } else { ServerTab::Connections }
    }
    fn available(&self, s: &State) -> bool {
        match self {
            Self::Device(d) => !text(&d["id"]).is_empty() && list(s.data(DEVICES)).contains(d),
            Self::Server(m) => !text(&m["id"]).is_empty() && list(&s.machines).contains(m),
            Self::Pack(p) => {
                p["writable"] == true
                    && !text(&p["file"]).is_empty()
                    && !text(&p["path"]).is_empty()
                    && list(&s.models["local"]).contains(p)
                    && list(&s.models["local"])
                        .iter()
                        .filter(|m| m["writable"] == true && m["file"] == p["file"])
                        .count()
                        == 1
                    && list(&s.data(SETTINGS)["model_dirs"])
                        .iter()
                        .any(|d| d["writable"] == true && d["path"] == p["dir"])
            }
        }
    }
}
impl State {
    pub fn edit_keep(&mut self) {
        let Some(n) = self.data(SETTINGS)["engine_keep"].as_u64() else { return };
        self.fields.insert("engine-keep", n.to_string());
        self.modal = Some("engine-keep".into());
        self.focus = Some("engine-keep");
        self.error.clear();
    }
    pub fn save_keep(&mut self) {
        if self.modal.as_deref() != Some("engine-keep") {
            return;
        }
        let Ok(n @ 0..=50) = self.field("engine-keep").trim().parse::<u64>() else {
            self.error = "Enter a whole number from 0 to 50.".into();
            return;
        };
        self.patch_preferences(json!({"engine_keep":n}));
    }
    pub(crate) fn patch_preferences(&mut self, patch: V) {
        if self.data("settings-busy") == true {
            return;
        }
        self.error.clear();
        let modal = self.modal.clone();
        self.cache.insert("settings-busy".into(), json!(true));
        self.request("manager:request", json!(["PATCH", SETTINGS, patch]), move |s, r| {
            s.cache.remove("settings-busy");
            let v = match r {
                Ok(v) => v,
                Err(e) => {
                    s.error = e;
                    return;
                }
            };
            if s.modal == modal {
                s.modal = None
            }
            s.cache.insert(SETTINGS.into(), v);
            if patch["model_dir"].is_string() {
                s.invalidate_fit(false);
                s.inventory();
                s.fetch("/m/v1/storage");
                s.notice = "Models folder changed.".into();
            } else {
                s.get("/m/v1/engine", |s, v| s.engine = v);
                s.notice = "Engine version limit saved.".into();
            }
        });
    }
    pub fn ask_removal(&mut self, target: Removal) {
        if !target.on_page(self) || self.data("settings-busy") == true {
            return;
        }
        if !target.available(self) {
            self.error = "The selection changed. Refresh Settings and try again.".into();
            return;
        }
        self.removal = Some(target);
        self.modal = Some("remove-setting".into());
        self.error.clear();
    }
    pub fn confirm_removal(&mut self) {
        if self.modal.as_deref() != Some("remove-setting") {
            return;
        }
        let Some(target) = self.removal.take() else { return };
        self.modal = None;
        if !target.on_page(self) || !target.available(self) || self.data("settings-busy") == true {
            self.error = "The selection changed. Refresh Settings and try again.".into();
            return;
        }
        let args = match target {
            Removal::Server(m) => {
                self.forget_machine(text(&m["id"]));
                return;
            }
            Removal::Device(d) => json!(["DELETE", format!("{DEVICES}/{}", encode(text(&d["id"])))]),
            Removal::Pack(p) => json!(["DELETE","/m/v1/models/file",{"file":p["file"]}]),
        };
        self.cache.insert("settings-busy".into(), json!(true));
        self.request("manager:request", args, |s, r| {
            s.cache.remove("settings-busy");
            match r {
                Ok(_) => {
                    s.fetch(DEVICES);
                    s.inventory();
                    s.fetch("/m/v1/storage");
                }
                Err(e) => s.error = e,
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retention_is_bounded_and_only_sends_once() {
        let mut s = State::default();
        s.cache.insert(SETTINGS.into(), json!({"engine_keep":3}));
        s.edit_keep();
        for raw in ["51", "-1", "2.5", ""] {
            s.fields.insert("engine-keep", raw.into());
            s.save_keep();
            assert!(s.outbox.is_empty());
        }
        s.fields.insert("engine-keep", "0".into());
        s.save_keep();
        s.save_keep();
        assert_eq!(s.outbox.len(), 1);
        assert_eq!(s.outbox[0]["args"], json!(["PATCH",SETTINGS,{"engine_keep":0}]));
        s.receive(json!({"id":1,"reply":{"ok":true,"value":{"engine_keep":0}}}));
        assert_eq!(s.data(SETTINGS)["engine_keep"], 0);
        assert!(s.modal.is_none());
    }
    #[test]
    fn only_a_confirmed_unique_writable_pack_in_the_selected_folder_can_be_removed() {
        let mut s = State::default();
        s.page = Page::Models;
        s.server_tab = ServerTab::Storage;
        let p = json!({"file":"a.basalt","dir":"/packs","path":"/packs/a.basalt","writable":true});
        s.cache.insert(SETTINGS.into(), json!({"model_dirs":[{"path":"/packs","writable":true}]}));
        s.models = json!({"local":[p]});
        s.ask_removal(Removal::Pack(p.clone()));
        s.models["local"][0]["writable"] = json!(false);
        s.confirm_removal();
        s.models = json!({"local":[p,p]});
        s.ask_removal(Removal::Pack(p.clone()));
        s.confirm_removal();
        assert!(s.outbox.is_empty());
        s.models = json!({"local":[p]});
        s.ask_removal(Removal::Pack(p));
        assert!(s.outbox.is_empty());
        s.confirm_removal();
        s.confirm_removal();
        assert_eq!(s.outbox.len(), 1);
        assert_eq!(s.outbox[0]["args"], json!(["DELETE","/m/v1/models/file",{"file":"a.basalt"}]));
    }
    #[test]
    fn revoke_is_scoped_to_the_selected_device() {
        let mut s = State::default();
        s.page = Page::Settings;
        let d = json!({"name":"Tablet","id":"a/b"});
        s.cache.insert(DEVICES.into(), json!([d]));
        s.ask_removal(Removal::Device(d));
        assert!(s.outbox.is_empty());
        s.confirm_removal();
        assert_eq!(s.outbox[0]["args"], json!(["DELETE", "/m/v1/devices/a%2Fb"]));
    }

    #[test]
    fn forgetting_the_last_server_returns_to_discovery_without_auto_pairing() {
        let mut s = State::default();
        s.page = Page::Settings;
        s.gpu_here = true;
        s.machine = json!({"id":"one","name":"Demo"});
        s.machines = json!([s.machine]);
        s.ask_removal(Removal::Server(s.machine.clone()));
        s.confirm_removal();
        assert_eq!(s.outbox[0]["channel"], "machines:remove");
        s.receive(json!({"id":1,"reply":{"ok":true}}));
        s.receive(json!({"id":2,"reply":{"ok":true,"value":null}}));
        assert_eq!(s.page, Page::Machines);
        assert!(s.machine.is_null());
        assert!(!s.outbox.iter().any(|p| p["channel"] == "pair:local" || p["channel"] == "stream:subscribe"));
    }
}

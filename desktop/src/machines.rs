use crate::state::{Page, State, list, text};
use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServerStatus {
    Ready,
    Starting,
    Idle,
    Offline,
}

impl State {
    pub fn direct(&self) -> bool {
        self.machine["kind"] == "api"
    }
    pub fn api_busy(&self) -> bool {
        self.setup.busy || self.selecting
    }

    pub(crate) fn add_api(&mut self) {
        if self.api_busy() || !self.can_switch() {
            return;
        }
        self.setup.busy = true;
        self.error.clear();
        let key = self.fields.remove("api-key").unwrap_or_default();
        self.request("pair:api", json!([self.field("api-address"), key]), |s, reply| {
            s.setup.busy = false;
            match reply {
                Ok(m) => s.select(m),
                Err(e) => s.error = e,
            }
        });
    }

    pub(crate) fn api_models(&mut self, event: &Value) {
        if !self.direct() || event["id"] != self.machine["id"] {
            return;
        }
        let models = list(&event["models"]);
        self.connected = !models.is_empty();
        self.stream_failed = !self.connected;
        if self.error == self.stream_error {
            self.error.clear();
        }
        self.stream_error = text(&event["error"]).to_owned();
        if self.stream_failed {
            self.server = Value::Null;
            self.frame = Value::Null;
            self.error = self.stream_error.clone();
            return;
        }
        // Lazy servers accept a model ID even when no weights are currently loaded.
        let first =
            models.iter().find(|m| m["status"]["value"] == "loaded" || m["status"] == "loaded").unwrap_or(&models[0]);
        self.server = json!({"state":"running"});
        self.frame = json!({"models":models,"engine":{"model":first["id"]}});
        self.resume_due();
    }

    pub fn can_switch(&mut self) -> bool {
        // the queue of a chat stays in the Agent; Salty's conversation ends here
        if !self.sending.is_empty() || self.waits(true) {
            self.error = "Send or delete the message waiting in Salty before changing servers.".into();
            return false;
        }
        true
    }
    pub fn add_server(&mut self) {
        self.menu = false;
        if self.can_switch() {
            self.go(Page::Machines)
        }
    }
    pub fn toggle_servers(&mut self) {
        self.menu = !self.menu;
        if !self.menu {
            return;
        }
        let ids: Vec<_> = list(&self.machines)
            .iter()
            .filter(|m| m["id"] != self.machine["id"] && !(self.direct() && m["kind"] == "local"))
            .map(|m| text(&m["id"]).to_owned())
            .collect();
        for id in ids {
            self.request("machines:peek", json!([id]), move |s, r| {
                let result = match r {
                    Ok(v) => v,
                    Err(e) => {
                        s.error = e;
                        return;
                    }
                };
                s.cache.insert(format!("peek-{id}"), result);
            });
        }
    }
    pub fn can_add_local(&self) -> bool {
        self.gpu_here && !list(&self.machines).iter().any(|m| m["kind"] == "local")
    }
    pub fn server_status(&self, m: &Value) -> ServerStatus {
        use ServerStatus::*;
        if m.is_null() {
            return Idle;
        }
        if m["id"] == self.machine["id"] {
            return if self.stream_failed || self.server["state"] == "failed" {
                Offline
            } else if self.model_coming() {
                Starting
            } else if !self.model().is_empty() && (self.direct() || !self.nothing_loaded()) {
                Ready
            } else {
                Idle
            };
        }
        let peek = self.data(&format!("peek-{}", text(&m["id"])));
        if peek.is_null() {
            return Starting;
        }
        match text(&peek["state"]) {
            "running" if !text(&peek["model"]).is_empty() => Ready,
            "running" | "stopped" => Idle,
            "starting" => Starting,
            _ => Offline,
        }
    }
    pub fn leave_machines(&mut self) {
        if let Some(page) = self.setup.return_page.take() {
            self.go(page)
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn direct_connections_recover_and_ignore_other_servers() {
        let mut s = State::default();
        s.machine = json!({"kind":"api","id":"here"});
        s.go(Page::Chat);
        let models = json!({"id":"here","models":[{"id":"lazy","status":{"value":"unloaded"},"context_length":4096},{"id":"live","status":"loaded","context_length":8192}]});
        s.api_models(&models);
        assert_eq!(s.model(), "live");
        s.pick_model("lazy");
        assert_eq!(s.model_context(s.chat_model()), Some(4096));
        s.api_models(&json!({"id":"old","error":"late"}));
        assert!(s.connected);
        s.api_models(&json!({"id":"here","error":"offline"}));
        assert_eq!(s.chat_model(), "");
        assert_eq!(s.error, "offline");
        s.api_models(&models);
        assert_eq!(s.chat_model(), "lazy");
        assert!(s.error.is_empty());
        s.go(Page::Settings);
        s.open_tab(crate::state::ServerTab::Api);
        s.go(Page::Engine);
        assert_eq!(s.page, Page::Settings);
        assert_eq!(s.tab(), crate::state::ServerTab::Connections);
        assert!(s.outbox.iter().all(|p| p["channel"] != "manager:request"));
    }
    #[test]
    fn sidebar_distinguishes_connecting_idle_ready_and_disconnected() {
        use ServerStatus::*;
        let mut s = State::default();
        s.machine = json!({"id":"active"});
        let remote = json!({"id":"other"});
        assert_eq!(s.server_status(&s.machine), Idle);
        assert_eq!(s.server_status(&remote), Starting);
        s.server = json!({"state":"running"});
        assert_eq!(s.server_status(&s.machine), Starting);
        s.frame = json!({"models":[]});
        assert_eq!(s.server_status(&s.machine), Idle);
        s.frame = json!({"models":[{"id":"demo","status":{"value":"loaded"}}]});
        assert_eq!(s.server_status(&s.machine), Ready);
        // a model that did not load leaves the engine running with none: the frame still names the one before
        let failed = json!([{"id":"demo","status":{"value":"unloaded"}},{"id":"big","status":{"value":"failed"}}]);
        s.frame = json!({"engine":{"model":"demo"},"models":failed});
        assert!(s.nothing_loaded());
        assert_eq!(s.server_status(&s.machine), Idle);
        s.cache.insert("loading-model".into(), json!("demo"));
        assert!(!s.nothing_loaded(), "one is on its way");
        s.cache.remove("loading-model");
        s.frame = json!({"models":[{"id":"demo","status":{"value":"loaded"}}]});
        assert_eq!(s.server_status(&s.machine), Ready);
        s.receive(json!({"event":"stream:status","data":{"state":"closed","error":"Disconnected"}}));
        s.error.clear();
        assert_eq!(s.server_status(&s.machine), Offline);
        s.receive(json!({"event":"stream:status","data":{"state":"open"}}));
        assert_eq!(s.server_status(&s.machine), Ready);
        for (state, expected) in
            [("stopped", Idle), ("running", Idle), ("offline", Offline), ("failed", Offline), ("starting", Starting)]
        {
            s.cache.insert("peek-other".into(), json!({"state":state}));
            assert_eq!(s.server_status(&remote), expected)
        }
    }
    #[test]
    fn server_menu_only_peeks_at_other_machines() {
        let mut s = State::default();
        s.page = Page::Chat;
        s.machine = json!({"id":"one","kind":"ssh"});
        s.machines = json!([s.machine,{"id":"two","kind":"lan"}]);
        s.gpu_here = true;
        s.toggle_servers();
        assert!(s.can_add_local());
        assert_eq!(s.outbox.len(), 1);
        assert_eq!(s.outbox[0]["args"], json!(["two"]));
        s.receive(json!({"id":1,"reply":{"ok":true,"value":{"state":"running","model":"Model A"}}}));
        assert_eq!(s.server_status(&s.machines[1]), ServerStatus::Ready);
        s.select(s.machine.clone());
        assert_eq!(s.outbox.len(), 1);
        assert!(!s.menu);
    }
    #[test]
    fn add_server_paths_preserve_their_destination() {
        for (source, dest) in [(Page::Welcome, Page::Welcome), (Page::Settings, Page::Chat), (Page::Chat, Page::Chat)] {
            let mut s = State::default();
            s.go(source);
            s.go(Page::Machines);
            s.go(Page::Address);
            s.go(Page::Machines);
            s.leave_machines();
            assert_eq!(s.page, dest);
        }
    }
    #[test]
    fn ssh_target_is_one_field_with_or_without_a_user() {
        let mut s = State::default();
        s.go(Page::Ssh);
        for bad in ["", "  ", "me@", "@box", "me @box"] {
            s.fields.insert("target", bad.into());
            s.install();
            assert_eq!(s.page, Page::Ssh, "{bad:?}");
            assert!(s.outbox.is_empty());
        }
        s.fields.insert("target", " studio.local ".into());
        s.install();
        assert_eq!(s.outbox[0]["args"], json!(["studio.local", [], 1]));
    }
    #[test]
    fn ssh_target_and_step_reports_belong_to_one_attempt() {
        let mut s = State::default();
        s.go(Page::Ssh);
        s.fields.insert("options", "-p  2022".into());
        s.fields.insert("target", "admin@studio.local".into());
        s.install();
        assert_eq!(s.outbox[0]["args"], json!(["admin@studio.local", ["-p", "2022"], 1]));
        let step = |id| json!({"progressId":id,"step":"Detect the system","output":"Linux","done":false,"plan":["Detect the system","Find the bundled Manager","Create folders"]});
        s.setup.report(&step(1));
        assert_eq!(s.setup.steps.len(), 3);
        s.receive(json!({"id":1,"reply":{"ok":false,"error":"Not running"}}));
        assert_eq!(s.setup.steps[0]["failed"], true);
        s.install();
        s.setup.report(&step(1));
        assert_eq!(s.setup.steps.len(), 2);
        s.setup.report(&step(2));
        s.receive(json!({"id":2,"reply":{"ok":true,"value":{"name":"Studio"}}}));
        assert!(s.setup.steps.iter().all(|v| v["done"] == true));
        assert_eq!(s.setup.steps[0]["output"], "Linux");
        assert_eq!(s.page, Page::Install)
    }
}

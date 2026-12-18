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
    pub fn can_switch(&mut self) -> bool {
        if self.chat.queued.is_some() || self.salty.queued.is_some() {
            self.error = "Restore the waiting message before changing servers.".into();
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
            .filter(|m| m["id"] != self.machine["id"])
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
            } else if !self.model().is_empty() {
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
    pub fn edit_host(&mut self, value: String) {
        if let Some((user, host)) = value.rsplit_once('@')
            && !user.is_empty()
        {
            self.fields.insert("user", user.into());
            self.fields.insert("host", host.into());
        } else {
            self.fields.insert("host", value);
        }
    }
    /// `user@host` typed into the User field fills both fields and moves on to the host.
    pub fn edit_user(&mut self, value: String) {
        if value.rsplit_once('@').is_some_and(|(user, host)| !user.is_empty() && !host.is_empty()) {
            self.edit_host(value);
            self.focus = Some("host");
        } else {
            self.fields.insert("user", value);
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
    fn user_at_host_in_either_ssh_field_fills_both() {
        let mut s = State::default();
        s.edit_user("admin@studio.local".into());
        assert_eq!((s.field("user"), s.field("host")), ("admin", "studio.local"));
        s.edit_host("me@box".into());
        assert_eq!((s.field("user"), s.field("host")), ("me", "box"));
        s.edit_user("me@".into());
        assert_eq!((s.field("user"), s.field("host")), ("me@", "box"));
    }
    #[test]
    fn ssh_target_and_step_reports_belong_to_one_attempt() {
        let mut s = State::default();
        s.go(Page::Ssh);
        s.fields.insert("options", "-p  2022".into());
        s.edit_host("admin@studio.local".into());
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

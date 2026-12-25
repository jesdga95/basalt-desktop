use crate::state::{Page, State, text};
use serde_json::{Value as V, json};

impl State {
    pub fn manager_updating(&self) -> Option<&str> {
        self.manager_updates.get(text(&self.machine["id"]))?["state"].as_str()
    }

    pub(crate) fn manager_update(&mut self, v: &V) {
        let id = text(&v["id"]);
        let current = v["id"] == self.machine["id"];
        if current {
            // Any change to the update (a new engine pid included) withdraws an open confirmation.
            self.cache.remove("confirm-update-stop");
            if self.modal.as_deref() == Some("update-stop") {
                self.modal = None;
            }
        }
        match text(&v["state"]) {
            "updating" | "waiting" | "blocked" | "busy" => {
                self.manager_updates.insert(id.into(), v.clone());
            }
            state => {
                self.manager_updates.remove(id);
                if current && state == "done" {
                    self.notice = "Manager updated.".into();
                    // The swap cut off whatever the page was reading, the engine checks included.
                    self.cache.remove("doctor-busy");
                    if self.page == Page::Engine {
                        self.refresh_engine()
                    } else if self.data("doctor-error").is_string() {
                        self.refresh_doctor()
                    }
                } else if current {
                    self.error = format!("Manager not updated. {}", text(&v["message"]));
                }
            }
        }
    }

    /// Open the Stop engine confirmation for the update that waits on the current machine's engine.
    pub fn ask_stop_for_update(&mut self) {
        if self.manager_updating() != Some("blocked") || self.data("stopping-for-update") == true {
            return;
        }
        let update = &self.manager_updates[text(&self.machine["id"])];
        let target = json!([update["id"], update["pid"]]);
        self.error.clear();
        self.cache.insert("confirm-update-stop".into(), target);
        self.modal = Some("update-stop".into());
    }

    /// Confirmed in the dialog: stop the engine the dialog was opened for, then update.
    pub fn stop_for_update(&mut self) {
        if self.modal.as_deref() != Some("update-stop") {
            return;
        }
        self.modal = None;
        let Some(target) = self.cache.remove("confirm-update-stop") else {
            return;
        };
        if self.manager_updating() != Some("blocked") || self.data("stopping-for-update") == true {
            return;
        }
        let update = &self.manager_updates[text(&self.machine["id"])];
        if target != json!([update["id"], update["pid"]]) {
            return;
        }
        self.error.clear();
        self.cache.insert("stopping-for-update".into(), json!(true));
        self.request("manager:stop-for-update", target, |s, result| {
            s.cache.remove("stopping-for-update");
            if let Err(e) = result {
                s.error = e;
            }
        });
    }

    /// Checking or restarting: About shows the hex loader. A download shows its meter instead.
    pub fn update_waiting(&self) -> bool {
        matches!(text(&self.update["state"]), "checking" | "restarting")
    }

    pub fn update_ready(&self) -> bool {
        self.update["state"] == "ready"
    }

    pub fn check_updates(&mut self) {
        if !matches!(text(&self.update["state"]), "" | "current" | "error") {
            return;
        }
        self.update = json!({"state":"checking"});
        self.call("update:check", json!([]), |_, _| {});
    }

    /// Starts the background update checks; their results arrive as "update" events.
    pub fn watch_updates(&mut self) {
        self.call("update:watch", json!([]), |_, _| {});
    }

    pub fn toggle_updates(&mut self) {
        let enable = self.manual_updates;
        self.call("update:automatic", json!([enable]), move |s, _| {
            s.manual_updates = !enable;
            if enable {
                s.check_updates();
            }
        });
    }

    pub fn restart_updated(&mut self) {
        if !self.update_ready() || self.uninstall.locked() {
            return;
        }
        if [&self.chat, &self.salty].iter().any(|c| {
            c.streaming || c.answering || c.queued.is_some() || !c.approval.id.is_empty() || c.reading_files != 0
        }) || self.replies_running()
            || self.setup.busy
            || self.editor.saving
            || self.switching()
            || self.bench.started.is_some()
            || !self.transfers.active.is_empty()
            || !self.transfers.starting.is_empty()
        {
            self.error = "Finish the current work before restarting Basalt.".into();
            return;
        }
        if self.data("draft-base").as_str().is_some_and(|base| self.field("settings-draft") != base)
            || ["message", "salty", "edit-message", "edit-salty"].iter().any(|key| !self.field(key).is_empty())
            || !self.chat.files.is_empty()
            || !self.salty.files.is_empty()
            || !self.deferred.is_empty()
        {
            self.error = "Save or clear your drafts before restarting Basalt.".into();
            return;
        }
        self.update["state"] = json!("restarting");
        self.request("update:restart", json!([]), |s, result| match result {
            Ok(_) => s.quit = true,
            Err(e) => {
                s.error = e;
                s.update["state"] = json!("ready");
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The host answers every request, these included: each reply must find its request (a reply without an id
    /// reads as an unknown message and flashed an error on "Setting up this PC.").
    #[test]
    fn update_requests_take_their_replies() {
        let mut s = State::default();
        s.watch_updates();
        s.check_updates();
        let sent = std::mem::take(&mut s.outbox);
        assert_eq!(sent.len(), 2);
        for p in sent {
            assert!(p["id"].as_u64().is_some(), "{p}");
            s.receive(json!({"id":p["id"],"reply":{"ok":true,"value":null}}));
        }
        assert_eq!(s.error, "");
        assert_eq!(s.update["state"], "checking");
    }

    #[test]
    fn checks_cut_off_by_a_manager_update_run_again_after_it() {
        let checks = |s: &State| {
            s.outbox.iter().filter(|r| r["args"] == json!(["GET", "/m/v1/engine/doctor"])).cloned().collect::<Vec<_>>()
        };
        let mut s = State::default();
        s.machine = json!({"id":"a"});
        s.go(Page::Engine);
        let cut = checks(&s)[0]["id"].clone();
        let event = |state: &str| json!({"event":"manager:update","data":{"id":"a","state":state,"message":""}});
        s.receive(event("updating"));
        s.receive(json!({"id":cut,"reply":{"ok":false,"error":"connection closed"}}));
        assert_eq!(checks(&s).len(), 1, "not while the Manager is away");
        s.receive(event("done"));
        let again = checks(&s);
        assert_eq!(again.len(), 2);
        assert!(s.data("doctor-error").is_null());
        s.receive(json!({"id":again[1]["id"],"reply":{"ok":true,"value":{"lines":[{"level":"ok"}]}}}));
        assert_eq!(s.data("/m/v1/engine/doctor")["lines"][0]["level"], "ok");
    }

    #[test]
    fn manager_updates_show_for_the_current_machine_only() {
        let mut s = State::default();
        s.machine = json!({"id":"a"});
        let event = |id: &str, state: &str, message: &str| {
            let data = json!({"id":id,"state":state,"message":message});
            json!({"event":"manager:update","data":data})
        };
        s.receive(event("b", "waiting", ""));
        assert_eq!(s.manager_updating(), None);
        assert!(s.error.is_empty() && s.notice.is_empty());
        s.receive(event("a", "waiting", ""));
        assert_eq!(s.manager_updating(), Some("waiting"));
        s.receive(event("a", "updating", ""));
        assert_eq!(s.manager_updating(), Some("updating"));
        s.receive(event("a", "done", ""));
        assert_eq!(s.manager_updating(), None);
        assert_eq!(s.notice, "Manager updated.");
        s.receive(event("a", "failed", "The update took too long."));
        assert_eq!(s.error, "Manager not updated. The update took too long.");
        s.error.clear();
        s.receive(event("b", "failed", "The update took too long."));
        assert!(s.error.is_empty());
    }

    #[test]
    fn explicit_restart_waits_for_work_and_handoff() {
        let mut s = State::default();
        s.receive(json!({"event":"update","data":{"state":"ready","version":"1.1.0"}}));
        s.chat.streaming = true;
        s.restart_updated();
        s.chat.streaming = false;
        s.fields.insert("message", "draft".into());
        s.restart_updated();
        assert!(s.outbox.is_empty());
        s.fields.clear();
        s.restart_updated();
        s.restart_updated();
        assert_eq!(s.outbox.len(), 1);
        assert!(!s.quit);
        s.receive(json!({"id":1,"reply":{"ok":false,"error":"locked"}}));
        assert!(s.update_ready() && !s.quit);
        s.restart_updated();
        s.receive(json!({"id":2,"reply":{"ok":true}}));
        assert!(s.quit);
    }
}

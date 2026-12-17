use crate::state::{State, text};
use serde_json::json;

impl State {
    pub fn update_ready(&self) -> bool {
        self.update["state"] == "ready"
    }

    pub fn check_updates(&mut self) {
        if !matches!(text(&self.update["state"]), "" | "current" | "error") {
            return;
        }
        self.update = json!({"state":"checking"});
        self.outbox.push(json!({"channel":"update:check"}));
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
        }) || self.setup.busy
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

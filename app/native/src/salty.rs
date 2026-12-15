use crate::{
    chat::{Conversation, held},
    state::*,
};
use serde_json::json;

impl State {
    pub fn greet_salty(&mut self) {
        self.focus = Some("salty");
        if !self.salty.turns.is_empty() || self.salty.streaming {
            return;
        }
        let revision = self.data("salty-request").as_u64().unwrap_or_default() + 1;
        self.cache.insert("salty-request".into(), json!(revision));
        self.cache.remove("salty-suggestions");
        self.cache.remove("salty-error");
        self.request("agent:request", json!(["POST", "/a/v1/salty/suggest", {}, true]), move |s, r| {
            if s.data("salty-request") != revision || !s.salty.turns.is_empty() {
                return;
            }
            match r {
                Ok(v) => {
                    s.cache.insert("salty-suggestions".into(), v["suggestions"].clone());
                }
                Err(e) => {
                    s.cache.insert("salty-error".into(), json!(e));
                }
            }
        });
        if self.model().is_empty() && !self.machine.is_null() {
            self.get("/m/v1/engine", |s, v| s.engine = v)
        }
    }
    pub(crate) fn discard_salty(&mut self, id: &str) {
        if id.is_empty() {
            return;
        }
        self.call("agent:request", json!(["DELETE", format!("/a/v1/chats/{}", encode(id))]), |_, _| {});
    }
    pub fn reset_salty(&mut self) {
        if self.salty.streaming {
            self.stop(true);
        }
        self.cache.retain(|key, _| !key.starts_with("work/true/") && !key.starts_with("thought/true/"));
        let old = std::mem::take(&mut self.salty);
        self.salty = Conversation { generation: old.generation + 1, files: old.files, ..Default::default() };
        self.discard_salty(&old.id);
        for key in ["edit-salty", "salty-prefix", "salty-reason"] {
            self.fields.remove(key);
        }
        self.greet_salty();
    }
    pub fn ask_salty(&mut self, q: &str) {
        if self.model().is_empty() || self.salty.streaming || !self.salty.turns.is_empty() {
            return;
        }
        if !self.field("salty").is_empty() || !self.salty.files.is_empty() {
            self.error = "Finish your draft before choosing a suggestion.".into();
            return;
        }
        self.fields.insert("salty", q.into());
        self.send(true);
    }
    pub fn ask_config(&mut self) {
        if !matches!(self.modal.as_deref(), Some("config" | "config-review")) {
            return;
        }
        if self.model().is_empty() {
            self.error = "Start a model before asking Salty.".into();
            return;
        }
        if self.salty.queued.is_some()
            || !self.salty.files.is_empty()
            || !self.field("salty").is_empty()
            || !held(&self.salty.turns).is_empty()
            || self.salty.edit.is_some()
        {
            self.error = "Finish the pending message in Salty first.".into();
            return;
        }
        let source = self.field("config").to_owned();
        let why = if text(self.data("checked-text")) == source {
            text(&self.data("check")["problems"][0]["message"])
        } else {
            ""
        };
        let q = if why.is_empty() {
            "Look over my config file".into()
        } else {
            format!("Why does my config fail this check: {why}")
        };
        self.salty.files.push(json!({"name":"basalt_config.json","text":source,"size":source.len()}));
        self.fields.insert("salty", q);
        self.error.clear();
        self.modal = None;
        self.panel = Panel::Salty;
        self.focus = Some("salty");
        self.cache.insert("salty-config".into(), json!(true));
        self.send(true);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn loaded() -> State {
        let mut s = State::default();
        s.server = json!({"state":"running"});
        s.frame = json!({"engine":{"model":"tiny"}});
        s
    }
    #[test]
    fn greeting_uses_the_selected_endpoint_and_ignores_a_late_reply() {
        let mut s = loaded();
        s.show_panel(Panel::Salty);
        assert_eq!(s.outbox[0]["args"], json!(["POST", "/a/v1/salty/suggest", {}, true]));
        s.reset_salty();
        for (id, q) in [(2, "new"), (1, "old")] {
            s.receive(json!({"id":id,"reply":{"ok":true,"value":{"suggestions":[q]}}}));
        }
        assert_eq!(s.data("salty-suggestions")[0], "new");
    }
    #[test]
    fn reset_during_creation_releases_only_the_old_ephemeral_chat() {
        let mut s = loaded();
        s.chat.id = "work".into();
        s.ask_salty("Question");
        assert_eq!(s.outbox[0]["args"][2]["ephemeral"], true);
        s.reset_salty();
        s.receive(json!({"id":1,"reply":{"ok":true,"value":{"id":"e_old"}}}));
        assert_eq!(s.outbox.last().unwrap()["args"], json!(["DELETE", "/a/v1/chats/e_old"]));
        assert_eq!(s.chat.id, "work");
        assert!(s.salty.id.is_empty());
        assert!(!s.salty.streaming);
    }
    #[test]
    fn asking_from_the_diff_uses_the_failed_check_without_saving() {
        let mut s = loaded();
        s.salty.id = "e_chat".into();
        s.edit_config("draft".into());
        s.check_config();
        s.receive(json!({"id":1,"reply":{"ok":true,"value":{"valid":false,"diff":"+draft",
            "problems":[{"message":"Missing model"}]}}}));
        s.ask_config();
        assert!(s.modal.is_none());
        assert_eq!(s.panel, Panel::Salty);
        assert_eq!(s.outbox.len(), 2);
        let message = &s.outbox[1]["args"];
        assert_eq!(message[1], "/a/v1/chats/e_chat/send");
        assert_eq!(message[2]["files"][0]["text"], "draft");
        assert!(text(&message[2]["text"]).contains("Missing model"));
    }

    #[test]
    fn config_question_uses_the_open_draft_and_never_writes_it() {
        let mut s = loaded();
        s.salty.id = "e_chat".into();
        s.edit_config("draft".into());
        s.cache.insert("checked-text".into(), json!("draft"));
        s.cache.insert("check".into(), json!({"problems":[{"message":"bad JSON"}]}));
        s.ask_config();
        assert_eq!(s.outbox.len(), 1);
        let a = &s.outbox[0]["args"];
        assert_eq!(a[1], "/a/v1/chats/e_chat/send");
        assert_eq!(a[2]["agent"], "salty");
        assert_eq!(a[2]["files"][0]["text"], "draft");
        assert!(text(&a[2]["text"]).contains("bad JSON"));
        assert_eq!(s.field("config"), "draft");
        assert_eq!(s.panel, Panel::Salty);
    }
}

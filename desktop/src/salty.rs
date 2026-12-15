use crate::{
    chat::{Conversation, held},
    state::*,
};
use serde_json::json;

#[derive(Default)]
pub struct Greeting {
    model: String,
    revision: u64,
    pending: bool,
    pub ready: Option<[String; 2]>,
    shown: Option<[String; 2]>,
    pub error: Option<String>,
}

impl Greeting {
    pub fn questions(&self) -> [&str; 2] {
        match &self.shown {
            Some([a, b]) => [a, b],
            None => ["How is my server doing?", "What can I tune for this model?"],
        }
    }
}

impl State {
    // Warm the greeting without opening the panel, moving focus or starting a chat.
    pub(crate) fn prefetch_salty(&mut self) {
        if !self.page.shell() || self.machine.is_null() || self.greeting.model == self.model() {
            return;
        }
        self.greeting =
            Greeting { model: self.model().to_owned(), revision: self.greeting.revision + 1, ..Default::default() };
        if !self.greeting.model.is_empty() && self.salty.turns.is_empty() && !self.salty.streaming {
            self.request_questions();
        }
    }
    fn request_questions(&mut self) {
        if self.greeting.pending || self.model().is_empty() {
            return;
        }
        self.greeting.pending = true;
        self.greeting.error = None;
        self.greeting.revision += 1;
        let revision = self.greeting.revision;
        self.request("agent:request", json!(["POST", "/a/v1/salty/suggest", {}, true]), move |s, r| {
            if s.greeting.revision != revision {
                return;
            }
            s.greeting.pending = false;
            match r.and_then(|v| {
                serde_json::from_value::<[String; 2]>(v["suggestions"].clone())
                    .map_err(|e| format!("Could not read Salty’s suggestions. {e}"))
            }) {
                Ok(questions) => s.greeting.ready = Some(questions),
                Err(e) => s.greeting.error = Some(e),
            }
        });
    }
    pub fn greet_salty(&mut self) {
        self.focus = Some("salty");
        if !self.salty.turns.is_empty() || self.salty.streaming {
            return;
        }
        self.prefetch_salty();
        if self.model().is_empty() {
            if !self.machine.is_null() {
                self.get("/m/v1/engine", |s, v| s.engine = v)
            }
            return;
        }
        // A late refresh is for the next opening. Never replace a question under the pointer.
        let first_open = self.greeting.shown.is_none() && self.greeting.ready.is_some();
        self.greeting.shown = self.greeting.ready.clone();
        if !first_open {
            self.request_questions();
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
        self.greeting.pending = false;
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
        if !matches!(self.modal.as_deref(), Some("config" | "config-review"))
            && !(self.page == Page::Settings && self.modal.is_none())
        {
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
    fn frame(s: &mut State, model: &str) {
        s.receive(json!({"event":"stream:message","data":{"type":"state","data":{"engine":{"model":model}}}}));
    }
    fn suggestions(s: &State) -> Vec<u64> {
        s.outbox.iter().filter(|r| r["args"][1] == "/a/v1/salty/suggest").map(|r| r["id"].as_u64().unwrap()).collect()
    }
    fn reply(s: &mut State, id: u64, name: &str) {
        s.receive(json!({"id":id,"reply":{"ok":true,"value":{"suggestions":[name,"Another question"]}}}));
    }
    #[test]
    fn model_frames_warm_the_greeting_once_without_moving_focus() {
        let mut s = loaded();
        s.machine = json!({"id":"demo"});
        s.page = Page::Chat;
        s.focus = Some("message");
        for _ in 0..5 {
            frame(&mut s, "tiny");
        }
        assert_eq!(s.panel, Panel::Closed);
        assert_eq!(s.focus, Some("message"));
        let requests = suggestions(&s);
        assert_eq!(requests.len(), 1);
        reply(&mut s, requests[0], "Live question");
        s.show_panel(Panel::Salty);
        assert_eq!(s.greeting.questions()[0], "Live question");
        assert_eq!(suggestions(&s).len(), 1);
        s.show_panel(Panel::Closed);
        s.show_panel(Panel::Salty);
        assert_eq!(s.greeting.questions()[0], "Live question");
        let id = suggestions(&s)[1];
        reply(&mut s, id, "Refreshed question");
        assert_eq!(s.greeting.questions()[0], "Live question");
        s.reset_salty();
        assert_eq!(s.greeting.questions()[0], "Refreshed question");
    }
    #[test]
    fn model_switch_discards_questions_and_rejects_stale_answers() {
        let mut s = loaded();
        s.machine = json!({"id":"demo"});
        s.page = Page::Chat;
        frame(&mut s, "first");
        frame(&mut s, "second");
        let requests = suggestions(&s);
        reply(&mut s, requests[1], "Second");
        reply(&mut s, requests[0], "First");
        s.show_panel(Panel::Salty);
        assert_eq!(s.greeting.questions()[0], "Second");
        frame(&mut s, "");
        assert!(s.greeting.ready.is_none());
        assert!(!s.greeting.questions().contains(&"Second"));
        assert_eq!(suggestions(&s).len(), 2);
    }
    #[test]
    fn greeting_uses_the_selected_endpoint_and_ignores_a_late_reply() {
        let mut s = loaded();
        s.show_panel(Panel::Salty);
        assert_eq!(s.outbox[0]["args"], json!(["POST", "/a/v1/salty/suggest", {}, true]));
        s.reset_salty();
        for (id, q) in [(2, "new"), (1, "old")] {
            s.receive(json!({"id":id,"reply":{"ok":true,"value":{"suggestions":[q,"another"]}}}));
        }
        assert_eq!(s.greeting.ready.unwrap()[0], "new");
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

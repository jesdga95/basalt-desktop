use crate::{
    chat::held,
    state::{State, text},
};
use serde_json::json;

#[derive(Default)]
pub struct Approval {
    pub id: String,
    pub denying: bool,
    pub sending: bool,
}
pub fn reason_key(salty: bool) -> &'static str {
    if salty { "salty-reason" } else { "reason" }
}
pub fn prefix_key(salty: bool) -> &'static str {
    if salty { "salty-prefix" } else { "prefix" }
}

/// Only the current frame is kept. Input is sent in order, separately from the transcript.
#[derive(Default)]
pub struct BrowserView {
    pub id: String,
    pub page: serde_json::Value,
    pub manual: bool,
    pub expanded: bool,
    pub status: String,
    pub frame_error: String,
    busy: bool,
    queue: std::collections::VecDeque<serde_json::Value>,
}

impl State {
    pub(crate) fn sync_approval(&mut self, salty: bool) {
        use crate::state::Panel;
        if !salty {
            if !self.chat.streaming {
                self.chat.browser = BrowserView::default();
                if self.panel == Panel::Browser {
                    self.panel = Panel::Closed;
                }
            } else if let Some(p) = held(&self.chat.turns).first().filter(|p| p["kind"] == "browser") {
                let id = text(&p["browser"]);
                if p["preview"] == true && !id.is_empty() && self.chat.browser.id != id {
                    self.chat.browser = BrowserView { id: id.into(), ..Default::default() };
                    if self.panel != Panel::Browser {
                        self.show_panel(Panel::Browser);
                    }
                }
            }
        }
        let c = self.conv(salty);
        let pending = held(&c.turns);
        let id = pending.first().map_or("", |p| text(&p["id"]));
        if c.approval.id == id {
            return;
        }
        let prefix = pending.first().map_or("", |p| text(&p["prefix"])).to_owned();
        self.conv_mut(salty).approval = Approval { id: id.into(), ..Default::default() };
        self.fields.remove(reason_key(salty));
        self.fields.insert(prefix_key(salty), prefix);
    }
    pub fn browser_input(&mut self, input: serde_json::Value) {
        let b = &mut self.chat.browser;
        if b.id.is_empty() || !self.chat.streaming {
            return;
        }
        if input["action"] == "take" {
            b.manual = true;
        }
        if b.queue.len() >= 100 {
            self.error = "Browser input is busy. Wait for the page to catch up.".into();
            return;
        }
        b.queue.push_back(input);
        self.send_browser_input();
    }

    fn send_browser_input(&mut self) {
        use crate::state::encode;
        let b = &mut self.chat.browser;
        if b.busy {
            return;
        }
        let Some(input) = b.queue.pop_front() else { return };
        b.busy = true;

        let chat = self.chat.id.clone();
        let id = b.id.clone();
        let path = format!("/a/v1/chats/{}/browser/{}", encode(&chat), encode(&id));
        self.request("agent:request", json!(["POST", path, input]), move |s, r| {
            let b = &mut s.chat.browser;
            if s.chat.id != chat || b.id != id {
                return;
            }
            b.busy = false;
            match r {
                Ok(v) => {
                    b.status.clear();
                    b.manual = v["manual"] == true || b.queue.iter().any(|i| i["action"] == "take");
                }
                Err(e) => {
                    b.status = e;
                    b.queue.clear();
                }
            }
            s.send_browser_input();
        });
    }

    pub fn begin_denial(&mut self, salty: bool, id: &str) {
        let a = &mut self.conv_mut(salty).approval;
        if !a.sending && a.id == id && !id.is_empty() {
            a.denying = true;
            self.focus = Some(reason_key(salty))
        }
    }
    pub fn submit_approval_field(&mut self, key: &str) {
        let salty = key.starts_with("salty-");
        let a = &self.conv(salty).approval;
        let id = a.id.clone();
        if key == reason_key(salty) && a.denying {
            self.decide(salty, id, false, None)
        } else if key == prefix_key(salty) {
            self.decide(salty, id, true, Some(self.field(key).to_owned()))
        }
    }
    pub fn decide(&mut self, salty: bool, id: String, approve: bool, prefix: Option<String>) {
        self.sync_approval(salty);
        let c = self.conv(salty);
        if c.id.is_empty() || c.approval.sending || c.approval.id != id || id.is_empty() {
            return;
        }
        let chat = c.id.clone();
        let mut body = json!({"id":id,"approve":approve});
        if !approve {
            body["reason"] = json!(self.field(reason_key(salty)).trim())
        } else if let Some(prefix) = prefix {
            let p = held(&c.turns)[0];
            if p["kind"] != "run" || text(&p["prefix"]).is_empty() {
                return;
            }
            if prefix.trim().is_empty() {
                self.error = "Enter a command prefix.".into();
                return;
            }
            body["prefix"] = json!(prefix)
        }
        if !salty && held(&self.chat.turns)[0]["kind"] == "browser" {
            if self.chat.browser.manual {
                return;
            }
            if approve && self.chat.browser.id.is_empty() {
                self.chat.browser.id = text(&held(&self.chat.turns)[0]["browser"]).into();
            }
            if approve && self.panel != crate::state::Panel::Browser {
                self.show_panel(crate::state::Panel::Browser);
            }
        }
        self.conv_mut(salty).approval.sending = true;
        self.error.clear();
        self.request("agent:request", json!(["POST", format!("/a/v1/chats/{chat}/decide"), body]), move |s, r| {
            let c = s.conv_mut(salty);
            if c.id == chat
                && c.approval.id == id
                && let Err(e) = r
            {
                c.approval.sending = false;
                s.error = e
            }
        });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_browser_does_not_poll_before_open_is_approved() {
        let mut s = State::default();
        s.chat.id = "chat".into();
        s.chat.streaming = true;
        s.panel = crate::state::Panel::Browser;
        s.chat.turns =
            vec![json!({"role":"tool","pending":{"id":"p","kind":"browser","browser":"tab","preview":false}})];
        s.sync_approval(false);
        assert!(s.chat.browser.id.is_empty());
        assert!(s.outbox.is_empty());
        s.decide(false, "p".into(), true, None);
        assert_eq!(s.chat.browser.id, "tab");
    }
    #[test]
    fn only_the_open_browser_panel_enables_the_tool() {
        let mut s = State::default();
        let request = |s: &State, salty| {
            let mut body = json!({});
            s.ask_of(salty, "test".into(), &mut body);
            body["browser"] == true
        };
        assert!(!request(&s, false));
        s.show_panel(crate::state::Panel::Browser);
        assert!(request(&s, false));
        assert!(!request(&s, true));
    }
    #[test]
    fn browser_takeover_blocks_approval_and_old_frames_are_ignored() {
        let mut s = State::default();
        s.chat.id = "test".into();
        s.chat.streaming = true;
        s.chat.turns =
            vec![json!({"role":"tool","pending":{"id":"a","kind":"browser","browser":"one","preview":true}})];
        s.sync_approval(false);
        assert_eq!(s.panel, crate::state::Panel::Browser);
        s.browser_input(json!({"action":"take"}));
        s.decide(false, "a".into(), true, None);
        assert_eq!(s.outbox.len(), 1);
        assert_eq!(s.outbox[0]["args"][2]["action"], "take");
        s.chat.streaming = false;
        s.sync_approval(false);
        s.receive(json!({"id":1,"reply":{"ok":true,"value":{"image":"old"}}}));
        assert!(s.chat.browser.page.is_null());
        assert_eq!(s.panel, crate::state::Panel::Closed);
        assert_eq!(s.outbox.len(), 1);
    }
    #[test]
    fn denial_keeps_a_failed_reason_and_never_applies_to_the_next_request() {
        let mut s = State::default();
        s.chat.id = "test".into();
        s.chat.turns = vec![
            json!({"role":"tool","pending":{"id":"a","kind":"edit"}}),
            json!({"role":"tool","pending":{"id":"b","kind":"run","prefix":"echo hi"}}),
        ];
        s.sync_approval(false);
        s.decide(false, "b".into(), true, None);
        s.begin_denial(false, "a");
        assert!(s.outbox.is_empty());
        s.fields.insert("reason", "  Skip  ".into());
        s.submit_approval_field("reason");
        assert_eq!(s.outbox[0]["args"][2], json!({"id":"a","approve":false,"reason":"Skip"}));
        s.receive(json!({"id":1,"reply":{"ok":false,"error":"Retry"}}));
        assert!(!s.chat.approval.sending);
        assert_eq!(s.field("reason"), "  Skip  ");
        s.chat.turns[0]["decided"] = json!("denied");
        s.sync_approval(false);
        assert!(s.field("reason").is_empty());
        assert_eq!(s.field("prefix"), "echo hi");
        s.submit_approval_field("reason");
        assert_eq!(s.outbox.len(), 1);
    }
    #[test]
    fn editable_prefix_is_bound_to_the_current_command() {
        let mut s = State::default();
        s.chat.id = "abc".into();
        s.chat.turns = vec![
            json!({"role":"tool","pending":{"id":"p","kind":"run","prefix":"echo hello","command":"echo hello there"}}),
        ];
        s.sync_approval(false);
        s.fields.insert("prefix", "echo hello there".into());
        s.submit_approval_field("prefix");
        assert_eq!(s.outbox[0]["args"][2], json!({"id":"p","approve":true,"prefix":"echo hello there"}));
    }
}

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

impl State {
    pub(crate) fn sync_approval(&mut self, salty: bool) {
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

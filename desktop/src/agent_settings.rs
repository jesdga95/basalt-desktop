use crate::state::*;
use serde_json::{Value as V, json};
pub const TIMEOUTS: &[(u64, &str)] =
    &[(60, "1 min"), (300, "5 min"), (600, "10 min"), (1800, "30 min"), (3600, "1 hour"), (0, "No limit")];
/// The longest limit the agent may give a command of its own.
pub const LONGEST: &[(u64, &str)] =
    &[(600, "10 min"), (1800, "30 min"), (3600, "1 hour"), (14_400, "4 hours"), (86_400, "1 day"), (0, "No limit")];
/// When a command goes on in the background.
pub const ASIDE: &[(u64, &str)] =
    &[(10, "10 s"), (30, "30 s"), (60, "1 min"), (120, "2 min"), (300, "5 min"), (0, "Never")];
pub const OUTPUTS: &[(u64, &str)] = &[(4, "4 KB"), (16, "16 KB"), (64, "64 KB"), (256, "256 KB")];
/// How many files a search opens at once.
pub const SEARCHES: &[(u64, &str)] = &[(1, "1"), (4, "4"), (8, "8"), (16, "16"), (32, "32"), (64, "64")];
const ROUTE: &str = "/a/v1/settings";

impl State {
    pub fn agent_saving(&self) -> Option<&str> {
        self.data("agent-saving").as_str()
    }
    pub fn agent_settings(&mut self) {
        if self.agent_saving().is_some() {
            return;
        }
        self.modal = Some("agent-settings".into());
        self.error.clear();
        self.cache.remove(ROUTE);
        let rev = self.data("agent-rev").as_u64().unwrap_or_default() + 1;
        self.cache.insert("agent-rev".into(), json!(rev));
        self.get(ROUTE, move |s, v| {
            if s.data("agent-rev") == rev {
                s.cache.insert(ROUTE.into(), v);
            }
        });
        self.load_folders();
    }
    pub(crate) fn load_folders(&mut self) {
        let rev = self.data("folders-rev").as_u64().unwrap_or_default() + 1;
        self.cache.insert("folders-rev".into(), json!(rev));
        self.get("/a/v1/folders", move |s, v| {
            if s.data("folders-rev") == rev {
                s.set_folders(v["folders"].clone())
            }
        });
    }
    pub fn edit_agent(&mut self, key: &str) {
        if self.agent_saving().is_some() || self.modal.as_deref() != Some("agent-settings") {
            return;
        }
        let value = &self.data(ROUTE)[key];
        let (field, value) = match key {
            "tool_rounds" | "subagent_rounds" if value.is_u64() => ("agent-rounds", value.to_string()),
            "system_prompt" if value.is_string() => ("agent-prompt", text(value).into()),
            _ => return,
        };
        self.error.clear();
        self.cache.insert("agent-key".into(), json!(key));
        self.fields.insert(field, value);
        self.modal = Some("agent-edit".into());
        self.focus = Some(field);
    }
    pub fn save_agent_edit(&mut self) {
        if self.modal.as_deref() != Some("agent-edit") {
            return;
        }
        let key = text(self.data("agent-key")).to_owned();
        let value = if key == "system_prompt" {
            let prompt = self.field("agent-prompt").trim();
            if prompt.chars().count() > 20_000 {
                self.error = "Use at most 20,000 characters.".into();
                return;
            }
            json!(prompt)
        } else {
            let Ok(n @ 0..=10_000) = self.field("agent-rounds").trim().parse::<u64>() else {
                self.error = "Enter a whole number from 0 to 10,000.".into();
                return;
            };
            json!(n)
        };
        if self.data(ROUTE)[&key] == value {
            self.modal = Some("agent-settings".into());
            self.error.clear();
            return;
        }
        self.patch_agent(&key, value)
    }
    pub fn patch_agent(&mut self, key: &str, value: V) {
        if self.agent_saving().is_some() || !self.data(ROUTE).is_object() {
            return;
        }
        let valid = match key {
            "tool_rounds" | "subagent_rounds" | "system_prompt" => {
                self.modal.as_deref() == Some("agent-edit") && self.data("agent-key") == key
            }
            "command_timeout_s" => TIMEOUTS.iter().any(|(n, _)| value == *n),
            "command_timeout_max_s" => LONGEST.iter().any(|(n, _)| value == *n),
            "background_after_s" => ASIDE.iter().any(|(n, _)| value == *n),
            "command_output_kb" => OUTPUTS.iter().any(|(n, _)| value == *n),
            "search_files" => SEARCHES.iter().any(|(n, _)| value == *n),
            "read_agents_md" | "subagents" | "subagents_edit" => value.is_boolean(),
            _ => false,
        };
        if !valid || !matches!(self.modal.as_deref(), Some("agent-edit" | "agent-settings")) {
            return;
        }
        self.cache.insert("agent-saving".into(), json!(key));
        self.error.clear();
        self.request("agent:request", json!(["PATCH",ROUTE,{(key):value}]), |s, r| {
            s.cache.remove("agent-saving");
            match r {
                Ok(v) => {
                    s.cache.insert(ROUTE.into(), v);
                    if s.modal.as_deref() == Some("agent-edit") {
                        s.modal = Some("agent-settings".into())
                    }
                }
                Err(e) => s.error = e,
            }
        });
    }
    pub fn revoke_command(&mut self, id: &str, prefix: &str) {
        if self.modal.as_deref() != Some("agent-settings")
            || self.agent_saving().is_some()
            || id.is_empty()
            || prefix.is_empty()
        {
            return;
        }
        if !list(&self.folders).iter().any(|f| f["id"] == id && list(&f["allow"]).iter().any(|p| p == prefix)) {
            return;
        }
        self.error.clear();
        self.cache.insert("agent-saving".into(), json!("revoke"));
        self.request(
            "agent:request",
            json!(["DELETE",format!("/a/v1/folders/{}/allow",encode(id)),{"prefix":prefix}]),
            |s, r| {
                s.cache.remove("agent-saving");
                match r {
                    Ok(_) => s.load_folders(),
                    Err(e) => s.error = e,
                }
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn settings() -> State {
        let mut s = State::default();
        s.modal = Some("agent-settings".into());
        s.cache.insert(ROUTE.into(), json!({"tool_rounds":3,"system_prompt":"old","subagents":true}));
        s
    }
    #[test]
    fn writes_only_the_changed_setting_and_waits_for_the_agent() {
        let mut s = settings();
        s.edit_agent("tool_rounds");
        for input in ["-1", "1.5", "10001"] {
            s.fields.insert("agent-rounds", input.into());
            s.save_agent_edit();
            assert!(s.outbox.is_empty())
        }
        s.fields.insert("agent-rounds", "0".into());
        s.save_agent_edit();
        s.save_agent_edit();
        assert_eq!(s.outbox.len(), 1);
        assert_eq!(s.outbox[0]["args"], json!(["PATCH",ROUTE,{"tool_rounds":0}]));
        assert_eq!(s.data(ROUTE)["tool_rounds"], 3);
        s.receive(json!({"id":1,"reply":{"ok":false,"error":"not saved"}}));
        assert_eq!(s.field("agent-rounds"), "0");
        assert_eq!(s.modal.as_deref(), Some("agent-edit"));
    }
    #[test]
    fn revoke_checks_the_live_folder_and_preserves_other_permissions() {
        let mut s = settings();
        s.folders = json!([{"id":"a","allow":["cargo test"]},{"id":"b","allow":["cargo check"]}]);
        s.revoke_command("b", "cargo test");
        assert!(s.outbox.is_empty());
        s.revoke_command("a", "cargo test");
        assert_eq!(s.outbox[0]["args"], json!(["DELETE","/a/v1/folders/a/allow",{"prefix":"cargo test"}]));
    }
    #[test]
    fn only_the_changed_agent_toggle_is_pending_until_the_reply() {
        let mut s = settings();
        s.patch_agent("subagents", json!(false));
        s.patch_agent("read_agents_md", json!(true));
        assert_eq!(s.outbox.len(), 1);
        assert_eq!(s.agent_saving(), Some("subagents"));
        assert_eq!(s.data(ROUTE)["subagents"], true);
        s.receive(json!({"id":1,"reply":{"ok":false,"error":"Not saved"}}));
        assert_eq!(s.agent_saving(), None);
        assert_eq!(s.data(ROUTE)["subagents"], true);
        s.patch_agent("subagents", json!(false));
        s.receive(json!({"id":2,"reply":{"ok":true,"value":{"subagents":false}}}));
        assert_eq!(s.agent_saving(), None);
        assert_eq!(s.data(ROUTE)["subagents"], false);
    }

    #[test]
    fn unsupported_choices_never_change_settings() {
        let mut s = settings();
        s.patch_agent("command_output_kb", json!(8));
        s.patch_agent("search_files", json!(0));
        s.patch_agent("command_timeout_s", json!(-1));
        s.patch_agent("background_after_s", json!(31));
        s.patch_agent("anything", json!(true));
        assert!(s.outbox.is_empty());
        s.patch_agent("background_after_s", json!(0));
        assert_eq!(s.outbox[0]["args"][2], json!({"background_after_s":0}));
    }
}

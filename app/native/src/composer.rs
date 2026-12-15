use crate::state::*;
use serde_json::{Value as V, json};
use std::{fs, path::PathBuf};

type Level = (&'static str, &'static str, &'static str);
const TIERS: [Level; 6] = [
    ("minimal", "Minimal", "Makes a quick check"),
    ("low", "Low", "Thinks briefly"),
    ("medium", "Medium", "Balances speed and depth"),
    ("high", "High", "Works through more steps"),
    ("xhigh", "Extra high", "Explores more possibilities"),
    ("max", "Max", "Thinks the longest"),
];

#[derive(Default)]
pub struct Composer {
    file: Option<PathBuf>,
    choices: V,
}
impl Composer {
    fn store(&self) -> std::io::Result<()> {
        let Some(path) = &self.file else { return Ok(()) };
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        fs::write(&tmp, self.choices.to_string())?;
        fs::rename(tmp, path)
    }
}

impl State {
    pub fn load_composer(&mut self, file: PathBuf) {
        let v = match fs::read(&file) {
            Ok(b) => match serde_json::from_slice::<V>(&b) {
                Ok(v) if v.is_object() && (v["chat"].is_null() || v["chat"].is_object()) => v,
                _ => {
                    self.error = "The saved chat preferences could not be read.".into();
                    return;
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
            Err(e) => {
                self.error = e.to_string();
                return;
            }
        };
        if v["mode"] == "auto" {
            self.fields.insert("mode", "auto".into());
        }
        self.side_off = v["side_off"] == true;
        self.composer = Composer { file: Some(file), choices: v };
    }
    pub fn toggle_sidebar(&mut self) {
        self.side_off = !self.side_off;
        self.menu = false;
        if self.modal.as_deref() == Some("chat-options") {
            self.modal = None;
        }
        self.composer.choices["side_off"] = json!(self.side_off);
        if let Err(e) = self.composer.store() {
            self.error = e.to_string();
        }
    }
    pub fn chat_model(&self) -> &str {
        let id = &self.chat.picked;
        if !id.is_empty() && list(&self.frame["models"]).iter().any(|m| m["id"] == *id) { id } else { self.model() }
    }
    pub fn pick_model(&mut self, id: &str) {
        if !id.is_empty() && list(&self.frame["models"]).iter().any(|m| m["id"] == id) {
            self.chat.picked = id.into();
            self.modal = None;
            self.focus = Some("message");
            self.send_queued();
        } else {
            self.error = "The model list changed. Choose a model again.".into()
        }
    }
    pub fn model_coming(&self) -> bool {
        let live = &self.frame["live"];
        self.model().is_empty()
            && (self.server["state"] == "starting"
                || self.server["state"] == "running"
                    && (self.frame.is_null()
                        || matches!(text(&live["state"]), "loading" | "starting")
                        || live["load"].is_object()))
    }
    pub fn message_hint(&self) -> String {
        if !crate::chat::held(&self.chat.turns).is_empty() {
            return "Answer the request above first".into();
        }
        if self.chat.folder.is_null() {
            return "Pick a folder to start".into();
        }
        let m = self.chat_model();
        if m.is_empty() {
            return if self.model_coming() { "Type now. It sends when the model is ready" } else { "Message" }.into();
        }
        let title = m.split([' ', '_', '-']).next().filter(|n| !n.is_empty()).unwrap_or(m);
        format!("Message {title}")
    }
    pub fn model_images(&self, id: &str) -> Option<bool> {
        let row = list(&self.frame["models"]).iter().find(|m| m["id"] == id)?;
        Some(list(&row["architecture"]["input_modalities"]).iter().any(|v| v == "image"))
    }
    pub fn levels(&self) -> Vec<Level> {
        let model = self.chat_model();
        if model.is_empty() {
            return Vec::new();
        }
        let row = list(&self.frame["models"]).iter().find(|m| m["id"] == model).unwrap_or(&V::Null);
        let supported = list(&row["reasoning"]["supported_efforts"]);
        let mut out = vec![("off", "Off", "Answers straight away")];
        out.extend(TIERS.into_iter().filter(|(id, _, _)| supported.iter().any(|v| v == *id)));
        if out.len() == 1 {
            out.push(("on", "On", "Thinks before it answers"))
        }
        out
    }
    pub fn level(&self) -> &str {
        let v = &self.composer.choices;
        v["chat"][&self.chat.id].as_str().unwrap_or_else(|| text(&v["last"]))
    }
    pub fn level_label(&self) -> &'static str {
        match self.levels().into_iter().find(|v| v.0 == self.level()) {
            Some(("off", _, _)) => "No thinking",
            Some(("on", _, _)) => "Thinking on",
            Some((_, name, _)) => name,
            None => "Thinking",
        }
    }
    pub(crate) fn think_value(&self) -> Option<V> {
        let (id, _, _) = self.levels().into_iter().find(|v| v.0 == self.level())?;
        Some(if matches!(id, "off" | "on") { json!(id) } else { json!({"effort":id}) })
    }
    pub(crate) fn remember_chat_level(&mut self) {
        let value = self.level().to_owned();
        if !self.chat.id.is_empty() && !value.is_empty() {
            self.composer.choices["chat"][&self.chat.id] = json!(value);
            if let Err(e) = self.composer.store() {
                self.error = e.to_string()
            }
        }
    }
    pub fn choose_composer(&mut self, key: &str, value: &str) {
        match key {
            "mode" if matches!(value, "ask" | "auto") => {
                self.fields.insert("mode", value.into());
                self.composer.choices["mode"] = json!(value);
            }
            "think" if self.levels().iter().any(|v| v.0 == value) => {
                self.composer.choices["last"] = json!(value);
                if !self.chat.id.is_empty() {
                    self.composer.choices["chat"][&self.chat.id] = json!(value);
                }
            }
            _ => return,
        }
        if let Err(e) = self.composer.store() {
            self.error = e.to_string()
        }
        self.modal = None;
        self.focus = Some("message");
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn ready() -> State {
        let mut s = State::default();
        s.server = json!({"state":"running"});
        s.frame = json!({"models":[{"id":"one","status":{"value":"loaded"}},{"id":"two-large","reasoning":{"supported_efforts":["high","none","low"]},"architecture":{"input_modalities":["image"]}}]});
        s.chat.id = "chat".into();
        s.chat.folder = json!({"id":"f"});
        s
    }
    #[test]
    fn thinking_levels_have_distinct_descriptions() {
        let mut s = ready();
        s.frame["models"][0]["reasoning"]["supported_efforts"] = json!(TIERS.map(|tier| tier.0));
        let levels = s.levels();
        let descriptions = levels.iter().map(|level| level.2).collect::<std::collections::HashSet<_>>();
        assert_eq!(descriptions.len(), TIERS.len() + 1);
    }

    #[test]
    fn selected_model_controls_effort_and_vision_without_affecting_salty() {
        let mut s = ready();
        s.pick_model("two-large");
        assert_eq!(s.levels().iter().map(|v| v.0).collect::<Vec<_>>(), ["off", "low", "high"]);
        assert_eq!(s.message_hint(), "Message two");
        s.choose_composer("think", "high");
        s.fields.insert("message", "hi".into());
        s.send(false);
        let sent = &s.outbox[0]["args"][2];
        assert_eq!(sent["model"], "two-large");
        assert_eq!(sent["vision"], true);
        assert_eq!(sent["think"], json!({"effort":"high"}));
        assert_eq!(s.model(), "one");
        s.frame["models"].as_array_mut().unwrap().pop();
        assert_eq!(s.chat_model(), "one");
        assert!(s.think_value().is_none());
    }
    #[test]
    fn levels_are_remembered_per_chat_and_new_chats_inherit_the_last_choice() {
        let mut s = ready();
        s.choose_composer("think", "on");
        s.chat.id = "other".into();
        assert_eq!(s.level(), "on");
        s.choose_composer("think", "off");
        s.chat.id = "chat".into();
        assert_eq!(s.level(), "on");
        s.open_chat(String::new());
        assert_eq!(s.level(), "off");
    }
    #[test]
    fn running_without_a_model_is_not_a_loading_queue() {
        let mut s = ready();
        s.frame = json!({"models":[]});
        s.fields.insert("message", "wait".into());
        s.send(false);
        assert!(s.chat.queued.is_none());
        assert_eq!(s.field("message"), "wait");
        s.frame["live"] = json!({"state":"loading"});
        s.send(false);
        assert!(s.chat.queued.is_some());
    }

    #[test]
    fn profile_round_trip_keeps_levels_and_mode_without_chat_contents() {
        let root = std::env::temp_dir().join(format!(
            "basalt-composer-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let path = root.join("composer.json");
        let mut s = ready();
        s.load_composer(path.clone());
        s.fields.insert("message", "draft".into());
        s.toggle_sidebar();
        s.choose_composer("mode", "auto");
        s.choose_composer("think", "on");
        let mut reopened = ready();
        reopened.load_composer(path.clone());
        assert!(reopened.side_off);
        assert_eq!(reopened.level(), "on");
        assert_eq!(reopened.field("mode"), "auto");
        assert!(!fs::read_to_string(&path).unwrap().contains("draft"));
        fs::remove_file(path).unwrap();
        fs::remove_dir(root).unwrap();
    }
}

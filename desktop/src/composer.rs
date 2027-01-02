use crate::{asking::Mode, entry::config, state::*};
use serde_json::{Value as V, json};
use std::{fs, path::PathBuf};

#[derive(Debug, PartialEq)]
pub enum Thinking<'a> {
    Hidden,
    Switch { on: bool },
    Efforts { efforts: Vec<&'a str>, selected: &'a str, default: &'a str },
}
#[derive(Default)]
pub struct Composer {
    file: Option<PathBuf>,
    choices: V,
    rows: V,
    roster: V,
    generation: u64,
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
                Ok(v) if v.is_object() && (v["thinking"].is_null() || v["thinking"].is_object()) => v,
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
        self.side_off = v["side_off"] == true;
        self.zoom = crate::zoom::Zoom::saved(&v["zoom"]);
        self.load_folds(&v["folded"]);
        self.load_buddy(&v);
        let saved_width = |key: &str| v[key].as_f64().filter(|w| w.is_finite() && *w > 0.).map(|w| w as f32);
        self.sidebar_width = saved_width("sidebar_width");
        self.panel_width = saved_width("panel_width");
        self.composer.file = Some(file);
        self.composer.choices = v;
        self.chat.mode = self.usual_mode();
    }
    pub fn toggle_sidebar(&mut self) {
        self.side_off = !self.side_off;
        self.menu = false;
        if matches!(self.modal.as_deref(), Some("chat-options" | "project-options")) {
            self.modal = None;
        }
        self.store_choice("side_off", json!(self.side_off));
    }
    /// The mode a new chat starts in: the last one that was picked, but for plan mode.
    pub(crate) fn usual_mode(&self) -> Mode {
        Mode::of(&self.composer.choices["mode"]).unwrap_or_default()
    }
    pub(crate) fn choice(&self, key: &str) -> &V {
        &self.composer.choices[key]
    }
    /// Remember how the window is set up.
    pub(crate) fn store_choice(&mut self, key: &str, value: V) {
        self.composer.choices[key] = value;
        if let Err(e) = self.composer.store() {
            self.error = e.to_string();
        }
    }
    /// Persist the width a drag just set; the drag itself only updates the field.
    pub fn save_sidebar_width(&mut self) {
        if let Some(width) = self.sidebar_width {
            self.store_choice("sidebar_width", json!(width));
        }
    }
    pub fn save_panel_width(&mut self) {
        if let Some(width) = self.panel_width {
            self.store_choice("panel_width", json!(width));
        }
    }
    pub fn chat_model(&self) -> &str {
        self.model_of(&self.chat.picked)
    }
    /// The model a chat that picked `id` asks: that one while the engine lists it, else the loaded one.
    pub(crate) fn model_of<'a>(&'a self, id: &'a str) -> &'a str {
        if !id.is_empty() && list(&self.frame["models"]).iter().any(|m| m["id"] == *id) { id } else { self.model() }
    }
    pub fn pick_model(&mut self, id: &str) {
        if !id.is_empty() && list(&self.frame["models"]).iter().any(|m| m["id"] == id) {
            self.chat.picked = id.into();
            self.choose_model(id);
            self.modal = None;
            self.focus = Some("message");
            self.resume_due();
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
        if !crate::asking::questions(&self.chat).is_empty() {
            return "Or answer in your own words".into();
        }
        let m = self.chat_model();
        if m.is_empty() {
            return if self.model_coming() { "Type now. It sends when the model is ready" } else { "Message" }.into();
        }
        let title = m.split([' ', '_', '-']).next().filter(|n| !n.is_empty()).unwrap_or(m);
        format!("Message {title}")
    }
    /// Whether model `id` reads images; None while the engine has not said, as when it starts.
    pub fn model_images(&self, id: &str) -> Option<bool> {
        let row = list(&self.frame["models"]).iter().find(|m| m["id"] == id)?;
        Some(row["architecture"]["input_modalities"].as_array()?.iter().any(|v| v == "image"))
    }
    /// Why model `id` takes no picture: its Vision is off in the config, or it cannot read one.
    pub(crate) fn no_images(&self, id: &str) -> String {
        let launched = self.server["launched_packs"][id.to_ascii_lowercase()].as_str();
        let config = config(text(&self.config["text"])).unwrap_or_default();
        let entry = list(&config["models"]).iter().find(|m| text(&m["alias"]).eq_ignore_ascii_case(id));
        let path = launched.or_else(|| entry?["model"].as_str()).unwrap_or_default();
        let known = list(&self.models["local"]).iter().find(|p| p["path"] == path);
        let model = match known.and_then(|p| p["model"].as_str()) {
            Some(model) => self.catalog(model),
            None => self.pack_model(path.rsplit(['/', '\\']).next().unwrap_or_default()).unwrap_or(&V::Null),
        };
        let off = entry.is_some_and(|e| e["vision"].is_null() || e["vision"] == "off");
        if off && list(&model["input"]).iter().any(|v| v == "image") {
            "Vision is switched off for this model. Switch it on in the model’s settings, on the Models page.".into()
        } else {
            "The selected model does not read images.".into()
        }
    }
    // /v1/models is the engine's list. The Manager's /m/v1/models is the pack catalog.
    // Refresh only on a model/status change or a new connection, never per token.
    pub(crate) fn sync_engine_models(&mut self) {
        if self.server["state"] != "running" || self.frame.is_null() {
            self.clear_engine_models();
            return;
        }
        let rows = list(&self.frame["models"]);
        let roster: Vec<_> = rows.iter().map(|r| (text(&r["id"]), text(&r["status"]["value"]))).collect();
        let signature = json!([self.server["pid"], self.frame["engine"]["model"], roster]);
        if self.composer.roster == signature {
            return;
        }
        self.clear_engine_models();
        self.composer.roster = signature;
        let request = self.composer.generation;
        self.request("manager:request", json!(["GET", "/v1/models"]), move |s, result| {
            if request != s.composer.generation {
                return;
            }
            if let Ok(v) = result
                && v["data"].is_array()
            {
                s.composer.rows = v["data"].clone();
            }
            if s.modal.as_deref() == Some("think") && !matches!(s.thinking(), Thinking::Efforts { .. }) {
                s.modal = None;
            }
        });
    }
    pub(crate) fn clear_engine_models(&mut self) {
        self.composer.generation += 1;
        self.composer.rows = V::Null;
        self.composer.roster = V::Null;
    }
    pub fn thinking(&self) -> Thinking<'_> {
        self.thinking_of(self.chat_model())
    }
    fn thinking_of<'a>(&'a self, id: &str) -> Thinking<'a> {
        if id.is_empty() {
            return Thinking::Hidden;
        }
        let row = list(&self.composer.rows)
            .iter()
            .find(|m| m["id"] == id)
            .or_else(|| list(&self.frame["models"]).iter().find(|m| m["id"] == id));
        let saved = text(&self.composer.choices["thinking"][id]);
        let reasoning = row.map(|m| &m["reasoning"]).unwrap_or(&V::Null);
        match reasoning.get("default_effort") {
            None => Thinking::Switch { on: saved != "off" },
            Some(V::String(default)) => {
                let efforts: Vec<_> = list(&reasoning["supported_efforts"]).iter().filter_map(V::as_str).collect();
                if efforts.is_empty() {
                    return Thinking::Hidden;
                }
                let selected = if efforts.contains(&saved) { saved } else { default.as_str() };
                Thinking::Efforts { efforts, selected, default }
            }
            Some(_) => Thinking::Hidden,
        }
    }
    pub(crate) fn think_value(&self, model: &str) -> Option<V> {
        match self.thinking_of(model) {
            Thinking::Hidden | Thinking::Switch { on: true } => None,
            Thinking::Switch { on: false } => Some(json!("off")),
            Thinking::Efforts { selected, efforts, .. } => {
                efforts.contains(&selected).then(|| json!({"effort":selected}))
            }
        }
    }
    pub fn choose_composer(&mut self, key: &str, value: &str) {
        match key {
            "mode" => {
                if let Some(mode) = Mode::of(&json!(value)) {
                    self.set_mode(mode);
                }
            }
            "think" => {
                let supported = match self.thinking() {
                    Thinking::Hidden => false,
                    Thinking::Switch { .. } => matches!(value, "off" | "on"),
                    Thinking::Efforts { efforts, .. } => efforts.contains(&value),
                };
                if !supported {
                    return;
                }
                let id = self.chat_model().to_owned();
                self.composer.choices["thinking"][id] = json!(value);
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
        s.frame = json!({"models":[{"id":"qwen4","status":{"value":"loaded"},"architecture":{"input_modalities":["image"]}},{"id":"gemma4"},{"id":"old"}]});
        s.chat.id = "chat".into();
        s.chat.folder = json!({"id":"f"});
        s.sync_engine_models();
        let fetch = s.outbox.pop().unwrap();
        assert_eq!(fetch["args"], json!(["GET", "/v1/models"]));
        let rows = json!([
            {"id":"qwen4","architecture":{"input_modalities":["image"]},"reasoning":{"supported_efforts":["max","high","low","none"],"default_effort":"high"}},
            {"id":"gemma4","reasoning":{"supported_efforts":["none"],"default_effort":null}},
            {"id":"old","reasoning":{"supported_efforts":["max","low","none"]}}
        ]);
        s.receive(json!({"id":fetch["id"],"reply":{"ok":true,"value":{"data":rows}}}));
        s
    }
    impl State {
        fn think_value_now(&self) -> Option<V> {
            self.think_value(self.chat_model())
        }
    }
    fn send(s: &mut State) -> V {
        s.fields.insert("message", "hi".into());
        s.send(false);
        let req = s.outbox.pop().unwrap();
        assert_eq!(req["args"][1], "/a/v1/chats/chat/send");
        req["args"][2].clone()
    }
    #[test]
    fn a_picture_is_refused_with_what_is_true_for_the_model() {
        let mut s = State::default();
        s.models = json!({"catalog":{"models":[
            {"id":"Sees","input":["text","image"]},{"id":"Reads","input":["text"]}]},
            "local":[{"path":"/m/a.basalt","model":"Sees"},{"path":"/m/b.basalt","model":"Reads"}]});
        s.config = json!({"text":r#"{"models":[
            {"alias":"never","model":"/m/a.basalt"},
            {"alias":"off","model":"/m/a.basalt","vision":"off"},
            {"alias":"on","model":"/m/a.basalt","vision":"dynamic"},
            {"alias":"text","model":"/m/b.basalt","vision":"off"}]}"#});
        for (id, off) in [("never", true), ("Off", true), ("on", false), ("text", false), ("gone", false)] {
            assert_eq!(s.no_images(id).contains("Vision is switched off"), off, "{id}");
        }
        s.frame = json!({"models":[{"id":"off","architecture":{"input_modalities":["text"]}}]});
        s.chat.picked = "off".into();
        s.paste_image(b"abc");
        assert!(s.error.contains("Models page"), "{}", s.error);
        assert!(s.outbox.is_empty());
    }
    #[test]
    fn qwen4_uses_the_advertised_order_and_default_and_passes_none_verbatim() {
        let mut s = ready();
        assert_eq!(
            s.thinking(),
            Thinking::Efforts { efforts: vec!["max", "high", "low", "none"], selected: "high", default: "high" }
        );
        let body = send(&mut s);
        assert_eq!(body["model"], "qwen4");
        assert_eq!(body["think"], json!({"effort":"high"}));
        assert_eq!(body["vision"], true);
        let mut s = ready();
        s.frame["models"][0].as_object_mut().unwrap().remove("architecture");
        assert!(send(&mut s)["vision"].is_null(), "not known is not a no");
        let mut s = ready();
        s.choose_composer("think", "none");
        assert_eq!(send(&mut s)["think"], json!({"effort":"none"}));
    }
    #[test]
    fn gemma4_null_default_hides_the_control_and_sends_no_thinking_fields() {
        let mut s = ready();
        s.pick_model("gemma4");
        s.choose_composer("think", "none");
        assert_eq!(s.thinking(), Thinking::Hidden);
        assert!(send(&mut s).get("think").is_none());
    }
    #[test]
    fn older_engines_only_have_a_switch_even_when_they_list_efforts() {
        let mut s = ready();
        s.pick_model("old");
        s.choose_composer("think", "max");
        assert_eq!(s.thinking(), Thinking::Switch { on: true });
        s.choose_composer("think", "off");
        assert_eq!(s.think_value_now(), Some(json!("off")));
        s.choose_composer("think", "on");
        assert!(send(&mut s).get("think").is_none());
    }
    #[test]
    fn model_picks_survive_chat_changes_without_aliasing_or_leaking_to_another_model() {
        let mut s = ready();
        s.choose_composer("think", "low");
        s.chat.id = "other".into();
        s.pick_model("old");
        s.choose_composer("think", "off");
        s.pick_model("qwen4");
        assert_eq!(s.think_value_now(), Some(json!({"effort":"low"})));
        s.composer.rows[0]["reasoning"] = json!({"supported_efforts":["deep","none"],"default_effort":"deep"});
        assert_eq!(s.think_value_now(), Some(json!({"effort":"deep"})));
        s.pick_model("old");
        assert_eq!(s.think_value_now(), Some(json!("off")));
        assert_eq!(s.model(), "qwen4");
    }

    #[test]
    fn repeated_frames_do_not_refetch_and_stale_model_lists_cannot_overwrite_newer_ones() {
        let mut s = ready();
        s.sync_engine_models();
        assert!(s.outbox.is_empty());
        s.server["pid"] = json!(1);
        s.sync_engine_models();
        let first = s.outbox.pop().unwrap()["id"].clone();
        s.server["pid"] = json!(2);
        s.sync_engine_models();
        let second = s.outbox.pop().unwrap()["id"].clone();
        s.receive(json!({"id":second,"reply":{"ok":true,"value":{"data":[{"id":"qwen4","reasoning":{"default_effort":null}}]}}}));
        s.receive(json!({"id":first,"reply":{"ok":true,"value":{"data":[{"id":"qwen4"}]}}}));
        assert_eq!(s.thinking(), Thinking::Hidden);
    }

    #[test]
    fn a_refused_send_gives_back_the_words_and_the_files() {
        let mut s = ready();
        s.chat.files.push(json!({"name":"a.png","size":3_000_000,"image":"data:image/png;base64,AAAA"}));
        s.fields.insert("message", "what is this".into());
        s.send(false);
        let req = s.outbox.pop().unwrap();
        assert!(s.field("message").is_empty() && s.chat.files.is_empty());
        s.receive(json!({"id":req["id"],"reply":{"ok":false,"error":basalt_common::attach::too_much()}}));
        assert_eq!(s.field("message"), "what is this");
        assert_eq!(s.chat.files[0]["name"], "a.png");
        assert!(!s.chat.streaming && !s.waits(false));
        assert_eq!(s.error, basalt_common::attach::too_much());
    }

    #[test]
    fn files_past_what_one_question_holds_are_refused_when_attached() {
        use basalt_common::attach::{IMAGE_MAX, QUESTION_MAX};
        let mut s = ready();
        let image = vec![1u8; IMAGE_MAX as usize];
        let paste = |s: &mut State, bytes: &[u8]| {
            s.paste_image(bytes);
            if let Some(req) = s.outbox.pop() {
                let raw = req["args"][2]["base64"].clone();
                s.receive(
                    json!({"id":req["id"],"reply":{"ok":true,"value":{"name":"p","mime":"image/png","base64":raw}}}),
                );
            }
        };
        for _ in 0..QUESTION_MAX / IMAGE_MAX {
            paste(&mut s, &image);
            assert!(s.error.is_empty());
        }
        paste(&mut s, b"abc");
        assert_eq!(s.chat.files.len() as u64, QUESTION_MAX / IMAGE_MAX);
        assert_eq!(s.error, "A question takes files up to 40 MB together.");
        paste(&mut s, &vec![1u8; IMAGE_MAX as usize + 1]);
        assert_eq!(s.error, "Images up to 10 MB go with a question.");
    }

    #[test]
    fn a_refused_image_leaves_the_words_and_the_other_files() {
        let mut s = ready();
        s.chat.files.push(json!({"name":"a.png","size":3,"image":"data:image/png;base64,AAAA"}));
        s.fields.insert("message", "words".into());
        s.paste_image(b"abc");
        let req = s.outbox.pop().unwrap();
        s.receive(
            json!({"id":req["id"],"reply":{"ok":false,"error":"pasted image is not an image that can be sent."}}),
        );
        assert_eq!(s.error, "pasted image is not an image that can be sent.");
        assert_eq!(s.field("message"), "words");
        assert_eq!((s.chat.files.len(), s.chat.reading_files), (1, 0));
    }

    #[test]
    fn running_without_a_model_is_not_a_loading_queue() {
        let mut s = ready();
        s.frame = json!({"models":[]});
        s.fields.insert("message", "wait".into());
        s.send(false);
        assert!(!s.waits(false));
        assert_eq!(s.field("message"), "wait");
        s.frame["live"] = json!({"state":"loading"});
        s.send(false);
        assert!(s.waits(false) && s.field("message").is_empty());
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
        s.choose_composer("think", "max");
        let mut reopened = ready();
        reopened.load_composer(path.clone());
        assert!(reopened.side_off);
        assert_eq!(reopened.think_value_now(), Some(json!({"effort":"max"})));
        assert_eq!(reopened.chat.mode, Mode::Auto);
        assert!(!fs::read_to_string(&path).unwrap().contains("draft"));
        fs::remove_file(path).unwrap();
        fs::remove_dir(root).unwrap();
    }
}

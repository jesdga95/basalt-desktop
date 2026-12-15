use crate::state::*;
use serde_json::{Value as V, json};
use std::time::Instant;

#[derive(Default)]
pub struct Conversation {
    pub id: String,
    pub title: String,
    pub folder: V,
    pub turns: Vec<V>,
    pub streaming: bool,
    pub queued: Option<V>,
    pub files: Vec<V>,
    pub edit: Option<usize>,
    pub deciding: Vec<String>,
    pub generation: u64,
}
pub fn held(turns: &[V]) -> Vec<&V> {
    turns
        .iter()
        .flat_map(|t| std::iter::once(t).chain(list(&t["steps"]).iter().map(|step| &step["res"])))
        .filter(|t| t["role"] == "tool" && t["pending"].is_object() && t["decided"].is_null())
        .map(|t| &t["pending"])
        .collect()
}
fn patch(turns: &mut Vec<V>, event: &V) -> bool {
    let (Some(from), Some(len), Some(values)) =
        (event["from"].as_u64(), event["len"].as_u64(), event["turns"].as_array())
    else {
        return false;
    };
    let (from, len) = (from as usize, len as usize);
    if from > turns.len() || from + values.len() != len {
        return false;
    }
    turns.truncate(from);
    turns.extend_from_slice(values);
    true
}
impl State {
    pub fn load_chats(&mut self) {
        self.get("/a/v1/chats", |s, v| s.chats = v["chats"].clone());
        self.get("/a/v1/folders", |s, v| s.folders = v["folders"].clone());
    }
    pub fn folder(&mut self, path: String) {
        let generation = self.chat.generation;
        self.post("/a/v1/folders", json!({"path":path}), move |s, v| {
            if s.chat.generation != generation {
                return;
            }
            if !s.chat.id.is_empty() {
                s.call(
                    "agent:request",
                    json!(["PATCH",format!("/a/v1/chats/{}",s.chat.id),{"folder":{"path":path}}]),
                    |_, _| {},
                );
            }
            s.chat.folder = v;
            s.focus = Some("message");
            s.load_chats();
            s.refresh_panel();
        });
    }
    pub fn open_chat(&mut self, id: String) {
        self.go(Page::Chat);
        if !id.is_empty() && self.chat.id == id {
            return;
        }
        if self.chat.streaming && !self.chat.id.is_empty() {
            self.stop(false)
        }
        self.chat = Conversation { generation: self.chat.generation + 1, ..Default::default() };
        self.fields.remove("message");
        self.cache.remove("viewer");
        self.cache.remove("tree");
        self.cache.remove("git");
        if id.is_empty() {
            return;
        }
        let generation = self.chat.generation;
        self.get(&format!("/a/v1/chats/{}", encode(&id)), move |s, v| {
            if s.chat.generation != generation {
                return;
            }
            s.chat.id = id;
            s.chat.title = text(&v["title"]).into();
            s.chat.folder = v["folder"].clone();
            s.chat.turns = list(&v["turns"]).to_vec();
            s.chat.streaming = v["streaming"] == true;
            s.refresh_panel();
            s.focus = Some("message");
        });
    }
    pub fn conv(&self, salty: bool) -> &Conversation {
        if salty { &self.salty } else { &self.chat }
    }
    fn conv_mut(&mut self, salty: bool) -> &mut Conversation {
        if salty { &mut self.salty } else { &mut self.chat }
    }
    pub fn send(&mut self, salty: bool) {
        let key = if salty { "salty" } else { "message" };
        let prompt = self.field(key).trim().to_owned();
        let c = self.conv(salty);
        if (prompt.is_empty() && c.files.is_empty()) || (!salty && c.folder.is_null()) || !held(&c.turns).is_empty() {
            return;
        }
        if c.queued.is_some() {
            self.error = "There is already a message waiting.".into();
            return;
        }
        let mut body = json!({"text":prompt,"files":c.files,"agent":if salty{"salty"}else{"work"},
            "mode":if !salty&&self.field("mode")=="auto"{"auto"}else{"ask"},
            "tz_min":-chrono::Local::now().offset().local_minus_utc()/60});
        if let Some(i) = c.edit {
            body["from"] = json!(i)
        }
        if !salty && !self.field("think").is_empty() {
            body["think"] = match self.field("think") {
                v @ ("on" | "off") => json!(v),
                v => json!({"effort":v}),
            }
        }
        if self.model().is_empty() && !matches!(text(&self.server["state"]), "starting" | "running") {
            self.error = "Start the engine before sending a message.".into();
            return;
        }
        self.fields.remove(key);
        let c = self.conv_mut(salty);
        c.files.clear();
        c.edit = None;
        c.queued = Some(body);
        self.send_queued();
    }
    pub fn send_queued(&mut self) {
        if self.model().is_empty() {
            return;
        }
        for salty in [false, true] {
            let c = self.conv_mut(salty);
            if c.streaming || c.queued.is_none() {
                continue;
            }
            c.streaming = true;
            let generation = c.generation;
            if c.id.is_empty() {
                let body = if salty { json!({"ephemeral":true}) } else { json!({"folder":c.folder}) };
                self.request("agent:request", json!(["POST", "/a/v1/chats", body]), move |s, r| {
                    if s.conv(salty).generation != generation {
                        return;
                    }
                    match r {
                        Ok(v) => {
                            s.conv_mut(salty).id = text(&v["id"]).into();
                            s.transmit(salty);
                        }
                        Err(e) => s.unsent(salty, e),
                    }
                });
            } else {
                self.transmit(salty)
            }
        }
    }
    fn unsent(&mut self, salty: bool, error: String) {
        self.error = error;
        self.conv_mut(salty).streaming = false;
        self.restore_queue(salty);
    }
    pub fn restore_queue(&mut self, salty: bool) {
        let key = if salty { "salty" } else { "message" };
        if !self.field(key).is_empty() {
            return;
        }
        if let Some(v) = self.conv_mut(salty).queued.take() {
            self.fields.insert(key, text(&v["text"]).into());
            self.conv_mut(salty).files = list(&v["files"]).to_vec();
            self.conv_mut(salty).edit = v["from"].as_u64().map(|i| i as usize);
        }
    }
    fn transmit(&mut self, salty: bool) {
        let c = self.conv_mut(salty);
        let id = c.id.clone();
        let Some(mut body) = c.queued.take() else {
            c.streaming = false;
            return;
        };
        body["model"] = json!(self.model());
        body["max_context"] = json!(self.frame["engine"]["max_context"].as_u64().unwrap_or_default());
        body["vision"] = json!(self.server["health"]["images"] == true);
        let args = json!(["POST", format!("/a/v1/chats/{id}/send"), body, true]);
        self.request("agent:request", args, move |s, r| {
            if s.conv(salty).id != id {
                return;
            }
            if let Err(e) = r {
                s.conv_mut(salty).queued = Some(body);
                s.unsent(salty, e)
            }
        });
    }
    pub fn stop(&mut self, salty: bool) {
        let id = &self.conv(salty).id;
        if !id.is_empty() {
            self.post(&format!("/a/v1/chats/{id}/stop"), json!({}), |_, _| {})
        }
    }
    pub fn decide(&mut self, salty: bool, id: String, approve: bool, prefix: Option<String>) {
        let c = self.conv_mut(salty);
        if c.deciding.contains(&id) || !held(&c.turns).iter().any(|p| p["id"] == id) {
            return;
        }
        c.deciding.push(id.clone());
        let chat = c.id.clone();
        let mut body = json!({"id":id,"approve":approve});
        if !approve {
            body["reason"] = json!(self.field("reason"))
        }
        if let Some(prefix) = prefix {
            body["prefix"] = json!(prefix)
        }
        self.request("agent:request", json!(["POST", format!("/a/v1/chats/{chat}/decide"), body]), move |s, r| {
            if let Err(e) = r {
                s.error = e;
                s.conv_mut(salty).deciding.retain(|i| *i != id)
            }
        });
        self.modal = None;
        self.fields.remove("reason");
    }
    pub fn agent_event(&mut self, v: &V) {
        let kind = text(&v["type"]);
        if kind == "folders" {
            self.load_chats();
            return;
        }
        let id = text(&v["chat"]);
        if id.is_empty() {
            return;
        }
        if id == self.setup.demo_id {
            if kind == "turns" && patch(&mut self.setup.demo_turns, v) {
                if let Some(t) = self.setup.demo_turns.iter().rev().find(|t| t["role"] == "assistant") {
                    self.setup.demo_text = text(&t["content"]).to_owned();
                    if self.setup.demo_text.is_empty() {
                        self.setup.demo_text = text(&t["error"]).to_owned()
                    }
                    let elapsed = self.setup.first_token.get_or_insert_with(Instant::now).elapsed().as_secs_f64();
                    if elapsed > 0.05 {
                        self.setup.demo_rate =
                            ((self.setup.demo_text.chars().count() as f64 / 4.).round() - 1.).max(0.) / elapsed
                    }
                    if let Some((before, _)) = text(&t["stats"]).split_once(" tok/s")
                        && let Some(rate) = before.split_whitespace().last().and_then(|n| n.parse().ok())
                    {
                        self.setup.demo_rate = rate
                    }
                }
            } else if kind == "status" && v["streaming"] == false {
                self.setup.demo_active = false;
                self.stop_demo()
            }
            return;
        }
        let salty = id == self.salty.id;
        if !salty && self.chat.id != id {
            return;
        }
        let c = self.conv_mut(salty);
        match kind {
            "turns" => {
                if !patch(&mut c.turns, v) {
                    self.get(&format!("/a/v1/chats/{id}"), move |s, v| {
                        if s.conv(salty).id == v["id"] {
                            s.conv_mut(salty).turns = list(&v["turns"]).to_vec()
                        }
                    });
                }
            }
            "status" => {
                c.streaming = v["streaming"] == true;
                if !c.streaming {
                    self.load_chats();
                    self.refresh_panel();
                    self.send_queued()
                }
            }
            "title" => {
                c.title = text(&v["title"]).into();
                self.load_chats()
            }
            _ => {}
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn patches_replace_only_the_changed_tail() {
        let mut t = vec![json!(1), json!(2)];
        assert!(patch(&mut t, &json!({"from":1,"len":3,"turns":[3,4]})));
        assert_eq!(t, vec![json!(1), json!(3), json!(4)]);
        assert!(!patch(&mut t, &json!({"from":6,"len":7,"turns":[1]})));
    }
    #[test]
    fn held_tools_include_workers_and_never_answer_twice() {
        let mut s = State::default();
        s.chat.id = "c".into();
        s.chat.turns = vec![json!({"role":"tool","steps":[{"res":{"role":"tool","pending":{"id":"one"}}}]})];
        s.decide(false, "one".into(), false, None);
        s.decide(false, "one".into(), true, None);
        assert_eq!(s.outbox.len(), 1);
        assert_eq!(s.outbox[0]["args"][2]["approve"], false);
    }
    #[test]
    fn queued_chat_waits_for_a_loaded_model() {
        let mut s = State::default();
        s.chat.folder = json!({"id":"folder"});
        s.server = json!({"state":"starting"});
        s.fields.insert("message", "hi".into());
        s.send(false);
        assert!(s.outbox.is_empty());
        s.server = json!({"state":"running"});
        s.frame = json!({"models":[{"id":"ready","status":{"value":"loaded"}}]});
        s.send_queued();
        s.send_queued();
        assert_eq!(s.outbox.len(), 1);
        s.receive(json!({"id":1,"reply":{"ok":true,"value":{"id":"abc"}}}));
        assert_eq!(s.outbox[1]["args"][1], "/a/v1/chats/abc/send");
        assert_eq!(s.outbox[1]["args"][3], true);
    }
}

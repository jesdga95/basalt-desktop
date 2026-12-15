use crate::state::*;
use serde_json::{Value as V, json};

#[derive(Default)]
pub struct Conversation {
    pub id: String,
    pub picked: String,
    pub title: String,
    pub folder: V,
    pub turns: Vec<V>,
    pub streaming: bool,
    pub queued: Option<V>,
    pub files: Vec<V>,
    pub reading_files: usize,
    pub edit: Option<usize>,
    pub approval: crate::approvals::Approval,
    pub generation: u64,
    pub answering: bool,
    pub opened_files: std::collections::HashSet<String>,
}
pub fn edit_key(salty: bool) -> &'static str {
    if salty { "edit-salty" } else { "edit-message" }
}
pub fn held(turns: &[V]) -> Vec<&V> {
    turns
        .iter()
        .flat_map(|t| std::iter::once(t).chain(list(&t["steps"]).iter().map(|step| &step["res"])))
        .filter(|t| t["role"] == "tool" && t["pending"].is_object() && t["decided"].is_null())
        .map(|t| &t["pending"])
        .collect()
}
pub(crate) fn patch(turns: &mut Vec<V>, event: &V) -> bool {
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
    pub fn open_chat_menu(&mut self, id: &str) {
        let Some(chat) = list(&self.chats).iter().find(|c| c["id"] == id) else { return };
        self.cache.insert("selected-chat".into(), chat.clone());
        self.menu = false;
        self.modal = Some("chat-options".into());
    }
    pub fn chat_action(&mut self, delete: bool) {
        if self.modal.as_deref() != Some("chat-options") {
            return;
        }
        self.modal = Some(if delete { "delete-chat" } else { "rename-chat" }.into());
        if !delete {
            let name = text(&self.data("selected-chat")["title"]).to_owned();
            self.fields.insert("rename", name);
            self.focus = Some("rename");
        }
    }
    pub fn confirm_chat_action(&mut self) {
        let id = text(&self.data("selected-chat")["id"]).to_owned();
        if id.is_empty() {
            return;
        }
        let route = format!("/a/v1/chats/{}", encode(&id));
        let title = self.field("rename").trim().to_owned();
        let delete = match self.modal.as_deref() {
            Some("delete-chat") => true,
            Some("rename-chat") if !title.is_empty() => false,
            _ => return,
        };
        self.modal = None;
        let args = if delete { json!(["DELETE", route]) } else { json!(["PATCH",route,{"title":title}]) };
        self.call("agent:request", args, move |s, _| {
            if s.chat.id == id {
                if delete {
                    s.clear_chat();
                } else {
                    s.chat.title = title;
                }
            }
            s.load_chats()
        });
    }
    pub fn load_chats(&mut self) {
        self.get("/a/v1/chats", |s, v| s.chats = v["chats"].clone());
        self.load_folders();
    }
    pub fn folder(&mut self, path: String) {
        let generation = self.chat.generation;
        self.post("/a/v1/folders", json!({"path":path}), move |s, v| {
            if s.chat.generation != generation {
                return;
            }
            let apply = move |s: &mut State, _: V| {
                if s.chat.generation != generation {
                    return;
                }
                if s.chat.folder["id"] != v["id"] {
                    s.reset_project();
                }
                s.chat.folder = v;
                s.focus = Some("message");
                s.load_chats();
                s.refresh_panel();
            };
            if !s.chat.id.is_empty() {
                s.call(
                    "agent:request",
                    json!(["PATCH",format!("/a/v1/chats/{}",encode(&s.chat.id)),{"folder":{"path":path}}]),
                    apply,
                );
            } else {
                apply(s, V::Null);
            }
        });
    }
    fn clear_chat(&mut self) {
        self.chat = Conversation { generation: self.chat.generation + 1, ..Default::default() };
        self.fields.remove("message");
        self.fields.remove("edit-message");
        self.cache.retain(|key, _| !key.starts_with("work/false/") && !key.starts_with("thought/false/"));
        self.reset_project();
    }
    pub fn open_chat(&mut self, id: String) {
        self.go(Page::Chat);
        if !id.is_empty() && self.chat.id == id {
            return;
        }
        if self.chat.streaming && !self.chat.id.is_empty() {
            self.stop(false)
        }
        self.clear_chat();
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
            s.sync_approval(false);
            s.refresh_panel();
            s.focus = Some("message");
        });
    }
    pub fn conv(&self, salty: bool) -> &Conversation {
        if salty { &self.salty } else { &self.chat }
    }
    pub(crate) fn conv_mut(&mut self, salty: bool) -> &mut Conversation {
        if salty { &mut self.salty } else { &mut self.chat }
    }
    pub fn begin_edit(&mut self, salty: bool, i: usize) {
        let c = self.conv(salty);
        if c.streaming || c.queued.is_some() {
            return;
        }
        let Some(t) = c.turns.get(i).filter(|t| t["role"] == "user") else { return };
        self.fields.insert(edit_key(salty), text(&t["content"]).into());
        self.conv_mut(salty).edit = Some(i);
        self.focus = Some(edit_key(salty));
    }
    pub fn cancel_edit(&mut self, salty: bool) {
        self.conv_mut(salty).edit = None;
        self.fields.remove(edit_key(salty));
        self.focus = Some(if salty { "salty" } else { "message" });
    }
    pub fn can_edit_send(&self, salty: bool) -> bool {
        let c = self.conv(salty);
        let Some(t) = c.edit.and_then(|i| c.turns.get(i)) else { return false };
        let prompt = self.field(edit_key(salty)).trim();
        !c.streaming
            && c.queued.is_none()
            && t["role"] == "user"
            && prompt != text(&t["content"]).trim()
            && (!prompt.is_empty() || !list(&t["files"]).is_empty())
    }
    pub fn submit_edit(&mut self, salty: bool) {
        if self.can_edit_send(salty) {
            self.enqueue(salty, self.field(edit_key(salty)).trim().into(), self.conv(salty).edit);
        }
    }
    pub fn regenerate(&mut self, salty: bool, i: usize) {
        let c = self.conv(salty);
        if c.streaming || c.turns.get(i).is_none_or(|t| t["role"] != "assistant") {
            return;
        }
        if let Some(u) = c.turns[..i].iter().rposition(|t| t["role"] == "user") {
            self.enqueue(salty, text(&c.turns[u]["content"]).into(), Some(u));
        }
    }
    pub fn remove_draft_file(&mut self, salty: bool, i: usize) {
        let files = &mut self.conv_mut(salty).files;
        if i < files.len() {
            files.remove(i);
        }
    }
    pub fn send(&mut self, salty: bool) {
        if self.conv(salty).reading_files > 0 {
            return;
        }
        let key = if salty { "salty" } else { "message" };
        self.enqueue(salty, self.field(key).trim().into(), None);
    }
    fn enqueue(&mut self, salty: bool, prompt: String, from: Option<usize>) {
        let c = self.conv(salty);
        let files = match from {
            Some(i) => list(&c.turns[i]["files"]),
            None => &c.files,
        };
        if (prompt.is_empty() && files.is_empty()) || (!salty && c.folder.is_null()) || !held(&c.turns).is_empty() {
            return;
        }
        if c.queued.is_some() {
            self.error = "There is already a message waiting.".into();
            return;
        }
        let mut body = json!({"text":prompt,"files":files,"agent":if salty{"salty"}else{"work"},
            "mode":if !salty&&self.field("mode")=="auto"{"auto"}else{"ask"},
            "tz_min":-chrono::Local::now().offset().local_minus_utc()/60});
        if let Some(i) = from {
            body["from"] = json!(i)
        }
        let model = if salty { self.model() } else { self.chat_model() };
        if model.is_empty() && !self.model_coming() {
            self.error = "Choose a model in Models or start the engine before sending.".into();
            return;
        }
        if files.iter().any(|f| f["image"].is_string()) && self.model_images(model) == Some(false) {
            self.error = "The selected model does not read images.".into();
            return;
        }
        if from.is_none() {
            self.fields.remove(if salty { "salty" } else { "message" });
            self.conv_mut(salty).files.clear();
        }
        if self.conv(salty).edit.is_some() {
            self.cancel_edit(salty);
        }
        self.conv_mut(salty).queued = Some(body);
        self.send_queued();
    }
    pub fn send_queued(&mut self) {
        for salty in [false, true] {
            if (if salty { self.model() } else { self.chat_model() }).is_empty() {
                continue;
            }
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
                        if salty && let Ok(v) = r {
                            s.discard_salty(text(&v["id"]))
                        }
                        return;
                    }
                    match r {
                        Ok(v) => {
                            s.conv_mut(salty).id = text(&v["id"]).into();
                            if !salty {
                                s.remember_chat_level()
                            }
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
        if let Some(i) = self.conv(salty).queued.as_ref().and_then(|v| v["from"].as_u64()) {
            let v = self.conv_mut(salty).queued.take().unwrap();
            self.begin_edit(salty, i as usize);
            if self.conv(salty).edit.is_some() {
                self.fields.insert(edit_key(salty), text(&v["text"]).into());
            }
            return;
        }
        if let Some(v) = self.conv_mut(salty).queued.take() {
            let draft = [text(&v["text"]), self.field(key)]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join("\n");
            self.fields.insert(key, draft);
            self.conv_mut(salty).files.splice(..0, list(&v["files"]).iter().cloned());
        }
    }
    fn transmit(&mut self, salty: bool) {
        let c = self.conv_mut(salty);
        let id = c.id.clone();
        let Some(mut body) = c.queued.take() else {
            c.streaming = false;
            return;
        };
        let model = if salty { self.model() } else { self.chat_model() };
        if model.is_empty() {
            self.conv_mut(salty).queued = Some(body);
            self.conv_mut(salty).streaming = false;
            return;
        }
        let vision = self.model_images(model).unwrap_or_default();
        if !vision && list(&body["files"]).iter().any(|f| f["image"].is_string()) {
            self.conv_mut(salty).queued = Some(body);
            self.unsent(salty, "The selected model does not read images.".into());
            return;
        }
        body["model"] = json!(model);
        if !salty && let Some(think) = self.think_value() {
            body["think"] = think;
        }
        body["max_context"] = json!(self.frame["engine"]["max_context"].as_u64().unwrap_or_default());
        body["vision"] = json!(vision);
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
    pub fn answer_now(&mut self) {
        if self.chat.answering || !self.chat.streaming || self.chat.id.is_empty() {
            return;
        }
        let generation = self.chat.generation;
        self.chat.answering = true;
        let path = format!("/a/v1/chats/{}/answer_now", encode(&self.chat.id));
        self.request("agent:request", json!(["POST", path, {}]), move |s, result| {
            if s.chat.generation == generation
                && let Err(error) = result
            {
                s.chat.answering = false;
                s.error = error;
            }
        });
    }
    pub fn stop(&mut self, salty: bool) {
        let id = &self.conv(salty).id;
        if !id.is_empty() {
            self.post(&format!("/a/v1/chats/{id}/stop"), json!({}), |_, _| {})
        }
    }
    fn follow_writes(&mut self, from: usize) {
        let c = &mut self.chat;
        let mut last = None;
        for t in c.turns.iter().skip(from) {
            let id = text(&t["tool_call_id"]);
            let path = text(&t["edit"]["path"]);
            if t["role"] == "tool"
                && !id.is_empty()
                && !path.is_empty()
                && t["decided"] != "denied"
                && !text(&t["content"]).starts_with("Error")
                && c.opened_files.insert(id.into())
            {
                last = Some(path.to_owned());
            }
        }
        if let Some(path) = last
            && self.page == Page::Chat
            && matches!(self.panel, Panel::Closed | Panel::Files)
        {
            self.panel = Panel::Files;
            self.open_file(path);
        }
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
        if id == self.setup.demo.id {
            self.demo_event(v);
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
                            s.conv_mut(salty).turns = list(&v["turns"]).to_vec();
                            s.sync_approval(salty)
                        }
                    });
                } else {
                    self.sync_approval(salty);
                    if !salty {
                        self.follow_writes(v["from"].as_u64().unwrap_or_default() as usize);
                    }
                }
            }
            "status" => {
                let was = c.streaming;
                c.streaming = v["streaming"] == true;
                if was && !c.streaming {
                    c.answering = false;
                    if v["stopped"] == true {
                        self.restore_queue(salty);
                    }
                    self.load_chats();
                    if self.panel != Panel::Salty {
                        self.refresh_panel();
                    }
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
    fn stopped_reply_restores_queue_ahead_of_the_new_draft() {
        let mut s = State::default();
        s.chat.id = "c".into();
        s.chat.streaming = true;
        s.chat.queued = Some(json!({"text":"queued","files":[{"name":"old"}]}));
        s.chat.files.push(json!({"name":"new"}));
        s.fields.insert("message", "draft".into());
        s.agent_event(&json!({"type":"status","chat":"c","streaming":false,"stopped":true}));
        assert_eq!(s.field("message"), "queued\ndraft");
        assert_eq!(s.chat.files.len(), 2);
        assert_eq!(s.chat.files[0]["name"], "old");
        assert!(s.chat.queued.is_none());
    }
    #[test]
    fn follow_only_new_successful_writes_and_respect_other_panels() {
        let mut s = State::default();
        s.chat.id = "c".into();
        s.chat.folder = json!({"id":"f"});
        s.page = Page::Chat;
        let patch = |id, content| json!({"type":"turns","chat":"c","from":0,"len":1,"turns":[{"role":"tool","tool_call_id":id,"edit":{"path":"a.rs"},"content":content}]});
        s.agent_event(&patch("1", "Error writing"));
        assert!(s.outbox.is_empty());
        s.panel = Panel::Changes;
        s.agent_event(&patch("2", "ok"));
        s.panel = Panel::Closed;
        s.agent_event(&patch("2", "ok"));
        assert!(s.outbox.is_empty());
        s.agent_event(&patch("3", "ok"));
        s.agent_event(&patch("3", "ok"));
        assert_eq!(s.outbox.len(), 1);
        assert_eq!(s.field("view-path"), "a.rs");
    }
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

//! Sending. Every message goes to the Agent, which keeps the queue of each chat: a running reply takes what waits
//! before its next step, and without one the chat is due until this app names a model for it.
use crate::{
    asking::Mode,
    chat::{edit_key, held},
    state::*,
};
use serde_json::{Value as V, json};

/// What waits in a chat, as the Agent last told it.
#[derive(Default)]
pub struct Queue {
    /// `{id, text, files, model, held}` in the order they go out.
    pub items: Vec<V>,
    /// Nothing goes out until the person sends again.
    pub paused: bool,
    /// A reply should start: the model what waits was asked of, or none in particular.
    due: Option<String>,
    /// The waiting message that is being changed in its row.
    pub editing: Option<String>,
}
impl Queue {
    /// Take the queue's fields of an event or of a chat that was read.
    pub(crate) fn update(&mut self, v: &V) {
        self.items = list(&v["queue"]).to_vec();
        self.paused = v["paused"] == true;
        self.due = v["due"].as_str().map(str::to_owned);
    }
    fn get(&self, id: &str) -> Option<&V> {
        self.items.iter().find(|q| q["id"] == id)
    }
}
/// A change to a waiting message.
pub(crate) struct Change {
    /// The message it is for.
    of: String,
    /// What to change; nothing takes the message back.
    to: Option<V>,
}
/// The field a conversation's messages are written in.
pub(crate) fn box_key(salty: bool) -> &'static str {
    if salty { "salty" } else { "message" }
}

impl State {
    pub fn send(&mut self, salty: bool) {
        if self.conv(salty).reading_files > 0 {
            return;
        }
        self.enqueue(salty, self.field(box_key(salty)).trim().into(), None);
    }
    pub(crate) fn enqueue(&mut self, salty: bool, prompt: String, from: Option<usize>) {
        let c = self.conv(salty);
        let files = match from {
            Some(i) => list(&c.turns[i]["files"]),
            None => &c.files,
        };
        if (prompt.is_empty() && files.is_empty()) || (!salty && c.folder.is_null()) || !held(&c.turns).is_empty() {
            return;
        }
        let mut body = json!({"text":prompt,"files":files});
        if let Some(i) = from {
            body["from"] = json!(i)
        }
        let model = self.model_for(salty).to_owned();
        if model.is_empty() && !self.model_coming() {
            self.error = "Choose a model in Models or start the engine before sending.".into();
            return;
        }
        if files.iter().any(|f| f["image"].is_string()) && self.model_images(&model) == Some(false) {
            self.error = self.no_images(&model);
            return;
        }
        self.ask_of(salty, model, &mut body);
        if !salty && !self.chat.streaming {
            self.chat.panel_chosen = false;
        }
        if from.is_none() {
            self.fields.remove(box_key(salty));
            self.conv_mut(salty).files.clear();
            if !salty {
                self.recalled = None;
                self.keep_draft();
            }
        }
        if self.conv(salty).edit.is_some() {
            self.cancel_edit(salty);
        }
        self.deliver(salty, body);
    }
    /// The model a conversation asks now; empty while there is none.
    fn model_for(&self, salty: bool) -> &str {
        if salty { self.model() } else { self.chat_model() }
    }
    /// What the Agent needs to run a question besides the question: who answers, the model and how it is asked.
    pub(crate) fn ask_of(&self, salty: bool, model: String, body: &mut V) {
        body["agent"] = json!(if salty { "salty" } else { "work" });
        body["mode"] = json!(if salty { "ask" } else { self.chat.mode.id() });
        body["tz_min"] = json!(-chrono::Local::now().offset().local_minus_utc() / 60);
        if !salty && let Some(think) = self.think_value(&model) {
            body["think"] = think;
        }
        body["max_context"] = json!(self.frame["engine"]["max_context"].as_u64().unwrap_or_default());
        if !salty && self.panel == crate::state::Panel::Browser {
            body["browser"] = json!(true);
        }
        body["vision"] = json!(self.model_images(&model));
        body["model"] = json!(model);
    }
    /// Hand a message to the Agent, in a chat of its own when the conversation has none yet. The messages of a
    /// conversation go one after another, so they arrive in the order they were sent.
    fn deliver(&mut self, salty: bool, body: V) {
        // the screen shows a reply at once when this message starts one
        let c = self.conv_mut(salty);
        c.streaming |= !text(&body["model"]).is_empty();
        let (from, id) = ((salty, c.generation), c.id.clone());
        let line = self.sending.entry(from).or_default();
        line.push(body);
        if line.len() > 1 {
            return;
        }
        if !id.is_empty() {
            return self.send_next(from, id);
        }
        let chat = if salty { json!({"ephemeral":true}) } else { json!({"folder":self.chat.folder}) };
        self.request("agent:request", json!(["POST", "/a/v1/chats", chat]), move |s, r| {
            // the messages go on when another chat was opened before this one existed
            let open = s.conv(salty).generation == from.1;
            match r {
                Ok(v) => {
                    let id = text(&v["id"]).to_owned();
                    if open {
                        s.conv_mut(salty).id = id.clone();
                        s.conv_mut(salty).seq = v["seq"].as_u64().unwrap_or_default();
                        if !salty {
                            s.draft_begun();
                            s.unfold_for(&s.chat.folder.clone());
                        }
                    } else if salty {
                        s.sending.remove(&from);
                        return s.discard_salty(&id);
                    }
                    s.send_next(from, id);
                }
                Err(e) => s.not_sent(from, "", e),
            }
        });
    }
    /// Send the first message of a conversation's line to its chat `id`, and the others after it.
    fn send_next(&mut self, from: (bool, u64), id: String) {
        let Some(body) = self.sending.get(&from).and_then(|line| line.first()).cloned() else {
            self.sending.remove(&from);
            return;
        };
        let mode = Mode::of(&body["mode"]);
        let args = json!(["POST", format!("/a/v1/chats/{id}/send"), body, true]);
        self.request("agent:request", args, move |s, r| match r {
            Ok(v) => {
                s.answered(from.0, &id, &v);
                if let Some(line) = s.sending.get_mut(&from) {
                    line.remove(0);
                }
                if !from.0 {
                    if s.chat.id == id {
                        s.confirm_mode(mode);
                    }
                    // the chat is the newest of its project now
                    s.load_chats()
                }
                s.send_next(from, id);
            }
            Err(e) => s.not_sent(from, &id, e),
        });
    }
    /// What was on its way from a conversation was refused: it goes back to where it was written.
    fn not_sent(&mut self, from: (bool, u64), id: &str, error: String) {
        let (salty, generation) = from;
        let line = self.sending.remove(&from).unwrap_or_default();
        if self.conv(salty).generation == generation {
            self.error = error;
            self.conv_mut(salty).streaming = self.conv(salty).replying;
            line.into_iter().rev().for_each(|body| self.give_back(salty, body));
        } else if !salty {
            // another chat is open now: a draft when this one is opened again
            self.error = error;
            if !id.is_empty() {
                self.returned.entry(id.into()).or_default().extend(line);
            }
        }
    }
    /// Something was sent in a conversation that no reply has taken yet.
    pub fn waits(&self, salty: bool) -> bool {
        let c = self.conv(salty);
        !c.queue.items.is_empty() || self.sending.contains_key(&(salty, c.generation))
    }
    /// The Agent took a message or a resume: whether a reply runs after it, unless an event said more since.
    fn answered(&mut self, salty: bool, id: &str, v: &V) {
        let c = self.conv_mut(salty);
        if c.id == id && v["seq"].as_u64().is_some_and(|n| n >= c.seq) && v["streaming"].is_boolean() {
            c.replying = v["streaming"] == true;
            c.streaming = c.replying;
        }
    }
    /// A message that was not sent goes back to where it was written, before what was written there since.
    pub(crate) fn give_back(&mut self, salty: bool, body: V) {
        if let Some(i) = body["from"].as_u64() {
            self.begin_edit(salty, i as usize);
            if self.conv(salty).edit.is_some() {
                self.fields.insert(edit_key(salty), text(&body["text"]).into());
            }
            return;
        }
        let key = box_key(salty);
        let draft = [text(&body["text"]), self.field(key)]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        self.fields.insert(key, draft);
        self.conv_mut(salty).files.splice(..0, list(&body["files"]).iter().cloned());
        if !salty {
            self.keep_draft();
        }
    }

    /// Start a reply in every chat that is due, once there is a model to ask.
    pub fn resume_due(&mut self) {
        self.pass_answer();
        for salty in [false, true] {
            let model = self.model_for(salty).to_owned();
            let c = self.conv_mut(salty);
            if model.is_empty() || c.streaming || c.id.is_empty() || c.queue.due.take().is_none() {
                continue;
            }
            let id = c.id.clone();
            // a picture the model cannot read stays in its row
            if self.model_images(&model) == Some(false) {
                let pictures: Vec<_> = (self.conv(salty).queue.items.iter())
                    .filter(|q| q["held"] != true && list(&q["files"]).iter().any(|f| f["image"] == true))
                    .map(|q| text(&q["id"]).to_owned())
                    .collect();
                if !pictures.is_empty() {
                    self.error = self.no_images(&model);
                    pictures.iter().for_each(|q| self.change_queued(salty, q, json!({"held":true})));
                    continue;
                }
            }
            self.conv_mut(salty).streaming = true;
            self.resume(salty, id, model);
        }
        let due: Vec<_> = self.due.iter().map(|(id, model)| (id.clone(), self.model_of(model).to_owned())).collect();
        for (id, model) in due.into_iter().filter(|(_, model)| !model.is_empty()) {
            self.due.remove(&id);
            self.resume(false, id, model);
        }
    }
    fn resume(&mut self, salty: bool, id: String, model: String) {
        let mut body = json!({"resume":true});
        self.ask_of(salty, model, &mut body);
        // A background chat cannot inherit the active chat's open browser.
        if !salty && self.chat.id != id && body["browser"] == true {
            body["browser"] = json!(false);
        }
        let args = json!(["POST", format!("/a/v1/chats/{id}/send"), body, true]);
        self.request("agent:request", args, move |s, r| match r {
            Ok(v) => {
                s.answered(salty, &id, &v);
                if !salty {
                    s.load_chats()
                }
            }
            Err(e) => {
                s.error = e;
                if s.conv(salty).id == id {
                    s.conv_mut(salty).streaming = s.conv(salty).replying;
                }
            }
        });
    }
    /// The queue of a chat that is not open: whether it is due.
    pub(crate) fn note_due(&mut self, id: &str, due: &V) {
        match due.as_str() {
            Some(model) => {
                self.due.insert(id.into(), model.into());
                self.resume_due();
            }
            None => {
                self.due.remove(id);
            }
        }
    }

    fn change_queued(&mut self, salty: bool, id: &str, change: V) {
        self.queue_change(salty, id, Some(change))
    }
    /// Tell the Agent of a change. Those of a chat go one after another, so they arrive in the order they were made.
    fn queue_change(&mut self, salty: bool, id: &str, to: Option<V>) {
        let chat = self.conv(salty).id.clone();
        let line = self.changing.entry(chat.clone()).or_default();
        // nothing is left to change once it is taken back
        if line.iter().any(|c| c.of == id && c.to.is_none()) {
            return;
        }
        line.push(Change { of: id.into(), to });
        if line.len() == 1 {
            self.change_next(chat)
        }
    }
    /// Send the first change of a chat's line, and the others after it, also when the Agent refuses one.
    fn change_next(&mut self, chat: String) {
        let Some(change) = self.changing.get(&chat).and_then(|line| line.first()) else {
            self.changing.remove(&chat);
            return;
        };
        let route = format!("/a/v1/chats/{chat}/queue/{}", encode(&change.of));
        let (method, body) = change.to.clone().map_or(("DELETE", json!({})), |to| ("PATCH", to));
        self.request("agent:request", json!([method, route, body]), move |s, r| {
            let done = s.changing.get_mut(&chat).map(|line| line.remove(0));
            match r {
                // the row goes at once: a click on it before the Agent's word would ask for a message that is gone
                Ok(_) => {
                    if let Some(Change { of, to: None }) = done {
                        s.forget_queued(&chat, &of)
                    }
                }
                Err(e) => s.error = e,
            }
            s.change_next(chat)
        });
    }
    fn forget_queued(&mut self, chat: &str, id: &str) {
        for salty in [false, true] {
            if self.conv(salty).id == chat {
                self.conv_mut(salty).queue.items.retain(|q| q["id"] != id);
                self.end_lost_edit(salty);
            }
        }
    }
    /// The field of a message that waits no longer closes.
    fn end_lost_edit(&mut self, salty: bool) {
        let queue = &mut self.conv_mut(salty).queue;
        if queue.editing.as_deref().is_some_and(|id| queue.get(id).is_none()) {
            queue.editing = None;
            self.cancel_edit(salty);
        }
    }
    /// Change a waiting message in its row. It does not go out meanwhile.
    pub fn edit_queued(&mut self, salty: bool, id: &str) {
        if self.conv(salty).queue.editing.as_deref() == Some(id) {
            return;
        }
        self.release_queued(salty);
        let Some(q) = self.conv(salty).queue.get(id) else { return };
        self.fields.insert(edit_key(salty), text(&q["text"]).into());
        self.conv_mut(salty).queue.editing = Some(id.into());
        self.change_queued(salty, id, json!({"held":true}));
        self.focus = Some(edit_key(salty));
    }
    pub(crate) fn save_queued(&mut self, salty: bool) {
        let c = self.conv(salty);
        let words = self.field(edit_key(salty)).trim().to_owned();
        let Some(q) = c.queue.editing.as_deref().and_then(|id| c.queue.get(id)) else { return };
        if words.is_empty() && list(&q["files"]).is_empty() {
            return;
        }
        let id = text(&q["id"]).to_owned();
        self.conv_mut(salty).queue.editing = None;
        self.cancel_edit(salty);
        self.change_queued(salty, &id, json!({"text":words,"held":false}));
    }
    /// The message that was being changed goes on waiting as it was.
    pub(crate) fn release_queued(&mut self, salty: bool) {
        if let Some(id) = self.conv_mut(salty).queue.editing.take() {
            self.change_queued(salty, &id, json!({"held":false}));
        }
    }
    pub fn delete_queued(&mut self, salty: bool, id: &str) {
        self.queue_change(salty, id, None);
    }
    pub fn send_queued_now(&mut self, salty: bool, id: &str) {
        self.change_queued(salty, id, json!({"now":true}));
    }
    /// Move a waiting message to place `at`.
    pub fn move_queued(&mut self, salty: bool, id: &str, at: usize) {
        self.change_queued(salty, id, json!({"at":at}));
    }
    /// Take the queue of an event or of the chat as it was read.
    pub(crate) fn queue_changed(&mut self, salty: bool, v: &V) {
        self.conv_mut(salty).queue.update(v);
        self.end_lost_edit(salty);
        self.resume_due();
    }
}

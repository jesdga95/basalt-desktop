use crate::{
    groups::Live,
    queue::{Queue, box_key},
    state::*,
};
use basalt_common::writing::Writing;
use serde_json::{Value as V, json};

#[derive(Default)]
pub struct Conversation {
    pub id: String,
    pub picked: String,
    pub title: String,
    pub folder: V,
    pub turns: Vec<V>,
    /// The files the reply that runs is writing.
    pub writing: Writing,
    /// A reply runs, or was just asked for.
    pub streaming: bool,
    /// A reply runs, as the Agent last said.
    pub(crate) replying: bool,
    /// What waits in the chat, as the Agent has it.
    pub queue: Queue,
    pub files: Vec<V>,
    pub reading_files: usize,
    pub edit: Option<usize>,
    pub approval: crate::approvals::Approval,
    pub browser: crate::approvals::BrowserView,
    pub mode: crate::asking::Mode,
    /// The mode it had before plan mode: a plan is carried out in it.
    pub before_plan: crate::asking::Mode,
    pub asking: crate::asking::Asking,
    pub generation: u64,
    /// The number of the last Agent event this conversation holds (the Agent numbers each chat's events).
    pub seq: u64,
    pub answering: bool,
    pub opened_files: std::collections::HashSet<String>,
    /// The user chose what the panel shows: until the next message, a file the reply edits does not take its place.
    pub panel_chosen: bool,
}
/// A chat being read from the Agent. Its events wait here until the read says which of them it already holds.
pub struct Opening {
    id: String,
    /// Another chat opens (its screen replaces the open one) rather than the open chat being read again.
    fresh: bool,
    ticket: u64,
    events: Vec<V>,
}
impl Opening {
    pub(crate) fn id(&self) -> &str {
        &self.id
    }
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
            if delete {
                s.forget_chats(|c| c == id);
            } else if s.chat.id == id {
                s.chat.title = title;
            }
            s.load_chats()
        });
    }
    pub fn load_chats(&mut self) {
        self.get("/a/v1/chats", |s, v| s.set_chats(v["chats"].clone()));
        self.load_folders();
    }
    /// Give the open chat, which has none, the folder at `path`.
    pub fn move_to_folder(&mut self, path: String) {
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
    pub(crate) fn clear_chat(&mut self) {
        let (generation, mode) = (self.chat.generation + 1, self.usual_mode());
        self.chat = Conversation { generation, mode, ..Default::default() };
        self.fields.remove("message");
        self.fields.remove("edit-message");
        self.recalled = None;
        self.mention = Default::default();
        self.cache.retain(|key, _| !key.starts_with("work/false/") && !key.starts_with("thought/false/"));
        self.reset_project();
    }
    /// Show a chat. The one that was open keeps running (and keeps its queue) in the Agent: only Stop, deleting
    /// it, or quitting ends a reply.
    pub fn open_chat(&mut self, id: String) {
        let read = !id.is_empty() && self.chat.id != id;
        if read && self.page != Page::Chat {
            // the page before stays until the chat is read: the chat open so far would show for a moment
            self.menu = false;
            self.modal = None;
        } else {
            self.go(Page::Chat);
        }
        if read {
            self.read_chat(id, true);
            return;
        }
        self.opening = None;
        if id.is_empty() {
            self.new_chat();
        }
    }
    /// The open chat is left: what is typed stays with it, and what waits in it goes on waiting in the Agent.
    pub(crate) fn leave(&mut self) {
        self.release_queued(false);
        self.keep_draft();
    }
    /// Read chat `id` from the Agent, and make it the open one (`fresh`) or refresh it in place. The Agent numbers a
    /// chat's events and its answer says the number its state includes: the events that arrive meanwhile wait, and
    /// those numbered above the answer's are applied after it, in order. Nothing is lost, and nothing is applied twice.
    fn read_chat(&mut self, id: String, fresh: bool) {
        self.opened += 1;
        let ticket = self.opened;
        self.opening = Some(Opening { id: id.clone(), fresh, ticket, events: vec![] });
        let route = format!("/a/v1/chats/{}", encode(&id));
        let page = self.page;
        self.request("agent:request", json!(["GET", route]), move |s, r| {
            if s.opening.as_ref().is_none_or(|o| o.ticket != ticket) {
                return;
            }
            let events = s.opening.take().map(|o| o.events).unwrap_or_default();
            let v = match r {
                Ok(v) => v,
                Err(e) => {
                    s.error = e;
                    return;
                }
            };
            if fresh {
                s.leave();
                s.clear_chat();
                // not when another page was opened meanwhile
                if s.page == page && page != Page::Chat {
                    s.go(Page::Chat);
                }
            } else if s.chat.id != id {
                return;
            }
            s.chat.id = id.clone();
            s.chat.title = text(&v["title"]).into();
            s.chat.folder = v["folder"].clone();
            s.chat.turns = list(&v["turns"]).to_vec();
            s.chat.writing = Writing::from(&v["writing"]);
            s.chat.replying = v["streaming"] == true;
            s.chat.streaming = s.chat.replying;
            if let Some(id) = v["browser"]["id"].as_str().filter(|id| !id.is_empty()) {
                s.chat.browser.id = id.into();
                s.chat.browser.manual = v["browser"]["manual"] == true;
                if s.chat.browser.manual && s.panel != Panel::Browser {
                    s.show_panel(Panel::Browser);
                }
            }
            s.chat.seq = v["seq"].as_u64().unwrap_or_default();
            match crate::asking::Mode::of(&v["mode"]) {
                Some(mode) if fresh => s.chat.mode = mode,
                kept => s.confirm_mode(kept),
            }
            s.set_jobs(&id, &v["jobs"]);
            s.sync_approval(false);
            s.sync_question();
            if fresh {
                s.show_draft(&v["draft"]);
            }
            s.due.remove(&id);
            s.returned.remove(&id).into_iter().flatten().rev().for_each(|body| s.give_back(false, body));
            s.queue_changed(false, &v);
            if fresh {
                s.unfold_for(&s.chat.folder.clone());
                s.refresh_panel();
                s.focus = Some("message");
            }
            for event in events {
                s.agent_event(&event);
            }
        });
    }
    /// The Agent's events have a new connection or missed some: what the screen shows is read again.
    fn resync(&mut self) {
        self.live.clear();
        self.due.clear();
        self.forget_jobs();
        self.load_chats();
        if let Some(o) = self.opening.take() {
            self.read_chat(o.id, o.fresh);
        } else if !self.chat.id.is_empty() {
            self.read_chat(self.chat.id.clone(), false);
        }
        if (self.salty.streaming || self.waits(true)) && !self.salty.id.is_empty() {
            let id = self.salty.id.clone();
            self.request("agent:request", json!(["GET", format!("/a/v1/chats/{}", encode(&id))]), move |s, r| {
                if s.salty.id != id {
                    return;
                }
                match r {
                    Ok(v) => {
                        s.salty.replying = v["streaming"] == true;
                        s.salty.streaming = s.salty.replying;
                        s.queue_changed(true, &v);
                    }
                    Err(_) => {
                        (s.salty.replying, s.salty.streaming) = (false, false);
                        // the queue went with the conversation: its words come back
                        for q in std::mem::take(&mut s.salty.queue).items.into_iter().rev() {
                            s.give_back(true, json!({"text":q["text"]}));
                        }
                    }
                }
            });
        }
    }
    /// Whether a reply runs in any chat the Agent knows, the open ones included.
    pub fn replies_running(&self) -> bool {
        self.live.values().any(|l| l.running)
    }
    /// Every numbered event says how its chat stands after it.
    fn note_event(&mut self, id: &str, v: &V) {
        let (running, waiting) = (v["streaming"] == true, v["waiting"] == true);
        let known = self.live.get(id).map(|l| l.seq);
        match (known, v["seq"].as_u64()) {
            (Some(old), Some(n)) if n <= old => {}
            (old, n) => {
                self.live.insert(id.into(), Live { seq: n.or(old).unwrap_or_default(), running, waiting });
            }
        }
    }
    /// Take the numbers of the chats the Agent lists (the open ones have them) as they are: a state newer than the
    /// one already known wins.
    pub(crate) fn merge_listed(&mut self, chats: &V) {
        for c in list(chats) {
            let Some(seq) = c["seq"].as_u64() else { continue };
            let id = text(&c["id"]);
            if self.live.get(id).is_none_or(|l| seq > l.seq) {
                let live = Live { seq, running: c["streaming"] == true, waiting: c["waiting"] == true };
                self.live.insert(id.into(), live);
                if id != self.chat.id {
                    self.note_due(id, &c["due"]);
                }
                self.set_jobs(id, &c["jobs"]);
            }
        }
    }
    pub fn conv(&self, salty: bool) -> &Conversation {
        if salty { &self.salty } else { &self.chat }
    }
    pub(crate) fn conv_mut(&mut self, salty: bool) -> &mut Conversation {
        if salty { &mut self.salty } else { &mut self.chat }
    }
    pub fn begin_edit(&mut self, salty: bool, i: usize) {
        let c = self.conv(salty);
        if c.streaming || self.waits(salty) {
            return;
        }
        let Some(t) = c.turns.get(i).filter(|t| t["role"] == "user") else { return };
        self.fields.insert(edit_key(salty), text(&t["content"]).into());
        self.conv_mut(salty).edit = Some(i);
        self.focus = Some(edit_key(salty));
    }
    pub fn cancel_edit(&mut self, salty: bool) {
        self.release_queued(salty);
        self.conv_mut(salty).edit = None;
        self.fields.remove(edit_key(salty));
        self.focus = Some(box_key(salty));
    }
    pub fn can_edit_send(&self, salty: bool) -> bool {
        let c = self.conv(salty);
        let Some(t) = c.edit.and_then(|i| c.turns.get(i)) else { return false };
        let prompt = self.field(edit_key(salty)).trim();
        !c.streaming
            && !self.waits(salty)
            && t["role"] == "user"
            && prompt != text(&t["content"]).trim()
            && (!prompt.is_empty() || !list(&t["files"]).is_empty())
    }
    pub fn submit_edit(&mut self, salty: bool) {
        if self.conv(salty).queue.editing.is_some() {
            self.save_queued(salty);
        } else if self.can_edit_send(salty) {
            self.enqueue(salty, self.field(edit_key(salty)).trim().into(), self.conv(salty).edit);
        }
    }
    pub fn regenerate(&mut self, salty: bool, i: usize) {
        let c = self.conv(salty);
        if c.streaming || self.waits(salty) || c.turns.get(i).is_none_or(|t| t["role"] != "assistant") {
            return;
        }
        if let Some(u) = c.turns[..i].iter().rposition(|t| t["role"] == "user") {
            self.enqueue(salty, text(&c.turns[u]["content"]).into(), Some(u));
        }
    }
    /// Open a copy of the chat up to turn `end`, named after it. The mark goes first: the sidebar cuts a long title
    /// at its end, and the two must be told apart there.
    pub fn branch_chat(&mut self, end: usize) {
        let of = self.chat.title.trim_start_matches("Branch: ");
        let title = format!("Branch: {of}");
        let body =
            json!({"title":title,"folder":self.chat.folder,"mode":self.chat.mode.id(),"turns":&self.chat.turns[..end]});
        self.post("/a/v1/chats", body, |s, v| s.open_chat(text(&v["id"]).to_owned()));
    }
    pub fn remove_draft_file(&mut self, salty: bool, i: usize) {
        let files = &mut self.conv_mut(salty).files;
        if i < files.len() {
            files.remove(i);
        }
        if !salty {
            self.keep_draft();
        }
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
        let Some(path) = last else { return };
        if self.page != Page::Chat || !matches!(self.panel, Panel::Closed | Panel::Files) {
            return;
        }
        if self.panel == Panel::Files && !self.data("viewer").is_null() && self.field("view-path") == path {
            self.read_file();
        } else if !self.chat.panel_chosen {
            self.panel = Panel::Files;
            self.show_file(path);
        }
    }
    pub fn agent_event(&mut self, v: &V) {
        let kind = text(&v["type"]);
        match kind {
            "folders" => return self.load_chats(),
            "resync" => return self.resync(),
            _ => {}
        }
        let id = text(&v["chat"]);
        if id.is_empty() {
            return;
        }
        if id == self.setup.demo.id {
            self.demo_event(v);
            return;
        }
        if id == self.salty.id {
            self.salty.seq = v["seq"].as_u64().unwrap_or(self.salty.seq);
            self.conversation_event(true, v);
            return;
        }
        if v["streaming"].is_boolean() {
            self.note_event(id, v);
        }
        if let Some(opening) = self.opening.as_mut().filter(|o| o.id == id) {
            opening.events.push(v.clone());
        } else if self.chat.id == id {
            // The Agent numbers a chat's events: one already held is dropped, a missing one means this chat is read again.
            let seq = v["seq"].as_u64();
            if let Some(n) = seq {
                if n <= self.chat.seq {
                    return;
                }
                if n != self.chat.seq + 1 {
                    self.read_chat(id.to_owned(), false);
                    return;
                }
                self.chat.seq = n;
            }
            self.conversation_event(false, v);
        } else {
            self.unopened_event(id, v);
        }
    }
    /// An event of a chat that is not open: the sidebar follows it, and what waits in it gets its reply. The chat itself
    /// is read when it is opened.
    fn unopened_event(&mut self, id: &str, v: &V) {
        match text(&v["type"]) {
            "status" if v["streaming"] != true => self.load_chats(),
            "title" => self.load_chats(),
            "queue" => self.note_due(id, &v["due"]),
            "jobs" => self.set_jobs(id, &v["jobs"]),
            _ => {}
        }
    }
    fn conversation_event(&mut self, salty: bool, v: &V) {
        self.follow_event(salty, v);
        if !salty {
            self.sync_question();
        }
    }
    fn follow_event(&mut self, salty: bool, v: &V) {
        let kind = text(&v["type"]);
        let id = text(&v["chat"]);
        let c = self.conv_mut(salty);
        if v["seq"].is_number() {
            // an event says which turns still write: with the one that brings its calls, a file is gone
            c.writing.keep(&v["writing"]);
        }
        match kind {
            "turns" => {
                if !patch(&mut c.turns, v) {
                    if salty {
                        self.get(&format!("/a/v1/chats/{id}"), move |s, v| {
                            if s.salty.id == v["id"] {
                                s.salty.turns = list(&v["turns"]).to_vec();
                                s.sync_approval(true)
                            }
                        });
                    } else {
                        self.read_chat(id.to_owned(), false);
                    }
                } else {
                    self.sync_approval(salty);
                    if !salty {
                        self.follow_writes(v["from"].as_u64().unwrap_or_default() as usize);
                    }
                }
            }
            "writing" => {
                let turn = v["turn"].as_u64().unwrap_or_default() as usize;
                if !c.writing.grow(turn, list(&v["calls"])) && !salty {
                    self.read_chat(id.to_owned(), false);
                }
            }
            "status" => {
                let was = c.streaming;
                c.replying = v["streaming"] == true;
                c.streaming = c.replying;
                if was && !c.streaming {
                    c.answering = false;
                    self.sync_approval(salty);
                    self.load_chats();
                    self.project.named.borrow_mut().look_again();
                    if self.panel != Panel::Salty {
                        self.refresh_panel();
                    }
                }
            }
            "queue" => self.queue_changed(salty, v),
            "jobs" => self.set_jobs(id, &v["jobs"]),
            "title" => {
                c.title = text(&v["title"]).into();
                self.load_chats()
            }
            _ => {}
        }
    }
}
#[cfg(test)]
mod tests;

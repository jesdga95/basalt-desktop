use crate::state::{State, encode, list, text};
use serde_json::{Value, json};

#[derive(Default)]
pub struct Search {
    pub hits: Vec<Value>,
    pub selected: usize,
    generation: u64,
    pending: bool,
}
impl Search {
    pub fn step(&mut self, down: bool) {
        let count = self.hits.len() + 1;
        self.selected = (self.selected + if down { 1 } else { count - 1 }) % count;
    }
}
impl State {
    pub fn switcher(&mut self) {
        self.fields.remove("query");
        self.modal = Some("switcher".into());
        self.focus = Some("query");
        self.find_chats()
    }
    pub fn find_chats(&mut self) {
        self.search.pending = true;
        self.search.hits.clear();
        self.search.selected = 0;
        self.search.generation += 1;
        let generation = self.search.generation;
        let q = self.field("query");
        let args = json!(["GET", format!("/a/v1/chats?q={}", encode(q))]);
        self.request("agent:request", args, move |s, result| {
            if s.search.generation != generation || s.modal.as_deref() != Some("switcher") {
                return;
            }
            s.search.pending = false;
            match result {
                Ok(v) => {
                    s.search.hits = list(&v["chats"]).to_vec();
                    s.search.selected = usize::from(!s.field("query").trim().is_empty() && !s.search.hits.is_empty());
                    s.error.clear();
                }
                Err(e) => {
                    s.search.hits.clear();
                    s.search.selected = 0;
                    s.error = e
                }
            }
        });
    }
    pub fn open_result(&mut self, index: usize) {
        if self.search.pending && (index != 0 || !self.field("query").trim().is_empty()) {
            return;
        }
        let id = if index == 0 {
            String::new()
        } else if let Some(hit) = self.search.hits.get(index - 1) {
            text(&hit["id"]).to_owned()
        } else {
            return;
        };
        self.open_chat(id);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn enter_during_a_new_query_never_opens_an_old_result_or_a_blank_chat() {
        let mut s = State::default();
        s.switcher();
        s.receive(json!({"id":1,"reply":{"ok":true,"value":{"chats":[{"id":"a"}]}}}));
        s.fields.insert("query", "other".into());
        s.find_chats();
        assert!(s.search.hits.is_empty());
        s.open_result(1);
        s.open_result(s.search.selected);
        assert_eq!(s.modal.as_deref(), Some("switcher"));
        assert_eq!(s.outbox.len(), 2);
    }
    #[test]
    fn latest_query_wins_and_selection_wraps() {
        let mut s = State::default();
        s.switcher();
        s.fields.insert("query", "β & ?".into());
        s.find_chats();
        assert_eq!(s.outbox[1]["args"][1], "/a/v1/chats?q=%CE%B2%20%26%20%3F");
        s.receive(json!({"id":2,"reply":{"ok":true,"value":{"chats":[{"id":"a"},{"id":"b"}]}}}));
        s.receive(json!({"id":1,"reply":{"ok":false,"error":"late"}}));
        assert!(s.error.is_empty());
        assert_eq!(s.search.selected, 1);
        s.search.step(false);
        s.search.step(false);
        assert_eq!(s.search.selected, 2);
        s.open_result(s.search.selected);
        assert!(s.modal.is_none());
        assert_eq!(s.outbox.last().unwrap()["args"][1], "/a/v1/chats/b");
    }
}

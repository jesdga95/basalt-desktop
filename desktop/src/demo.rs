// The first answer is an ephemeral Agent conversation. It never enters the user's history.
use crate::{
    chat::patch,
    onboarding::ASK,
    state::{Page, State, encode, text},
};
use serde_json::{Value, json};
use std::time::Instant;

#[derive(Default)]
pub struct Demo {
    pub active: bool,
    pub output: String,
    pub rate: f64,
    pub(crate) id: String,
    turns: Vec<Value>,
    first: Option<Instant>,
    generation: u64,
}
impl Demo {
    fn update(&mut self, event: &Value, now: Instant) {
        if !patch(&mut self.turns, event) {
            return;
        }
        let Some(turn) = self.turns.iter().rev().find(|t| t["role"] == "assistant") else { return };
        let content = text(&turn["content"]);
        if !content.is_empty() && self.output != content {
            let first = *self.first.get_or_insert(now);
            self.output = content.into();
            let elapsed = now.duration_since(first).as_secs_f64();
            let length = content.encode_utf16().count();
            if length > 12 && elapsed > 0. {
                self.rate = ((length as f64 / 4.).round() - 1.) / elapsed;
            }
        }
        if self.output.is_empty() {
            self.output = text(&turn["error"]).to_owned()
        }
        if let Some((before, _)) = text(&turn["stats"]).split_once(" tok/s")
            && let Some(measured) = before.split_whitespace().last().and_then(|n| n.parse::<f64>().ok())
            && measured > 0.
        {
            self.rate = measured;
        }
    }
}
impl State {
    pub fn demo(&mut self) {
        if self.setup.demo.active || self.page != Page::Ready {
            return;
        }
        let generation = self.setup.demo.generation + 1;
        self.setup.demo = Demo { active: true, generation, ..Demo::default() };
        self.request("agent:request", json!(["POST","/a/v1/chats",{"ephemeral":true}]), move |s, r| {
            let current = s.setup.demo.generation == generation && s.setup.demo.active && s.page == Page::Ready;
            match r {
                Ok(v) => {
                    let id = text(&v["id"]).to_owned();
                    if !current {
                        s.remove_demo(&id);
                        return;
                    }
                    s.setup.demo.id = id.clone();
                    let route = format!("/a/v1/chats/{}/send", encode(&id));
                    let args = json!(["POST",route,{"text":ASK,"agent":"none","think":"off","model":s.model()},true]);
                    s.request("agent:request", args, move |s, r| {
                        if let Err(e) = r
                            && s.setup.demo.id == id
                        {
                            s.setup.demo.output = e;
                            s.stop_demo()
                        }
                    });
                }
                Err(e) if current => {
                    s.setup.demo.active = false;
                    s.setup.demo.output = e
                }
                Err(_) => {}
            }
        });
    }
    pub(crate) fn demo_event(&mut self, v: &Value) {
        match text(&v["type"]) {
            "turns" => self.setup.demo.update(v, Instant::now()),
            "status" if v["streaming"] == false => self.stop_demo(),
            _ => {}
        }
    }
    fn remove_demo(&mut self, id: &str) {
        // Removing an ephemeral session also stops any running response in the Agent.
        if !id.is_empty() {
            self.call("agent:request", json!(["DELETE", format!("/a/v1/chats/{}", encode(id))]), |_, _| {});
        }
    }
    pub fn stop_demo(&mut self) {
        let id = std::mem::take(&mut self.setup.demo.id);
        self.setup.demo.active = false;
        self.remove_demo(&id);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    #[test]
    fn only_visible_output_starts_the_clock_and_final_stats_win() {
        let now = Instant::now();
        let turn = |body: &str, stats: &str| json!({"from":0,"len":1,"turns":[{"role":"assistant","content":body,"stats":stats}]});
        let mut d = Demo::default();
        d.update(&turn("", ""), now);
        d.update(&turn("Hi", ""), now + Duration::from_secs(3));
        d.update(&turn("abcdefghijklmnop", ""), now + Duration::from_millis(3500));
        assert_eq!(d.rate, 6.);
        d.update(&turn("abcdefghijklmnop", ""), now + Duration::from_secs(4));
        assert_eq!(d.rate, 6.);
        d.update(&turn("abcdefghijklmnop", "12 tokens · 27 tok/s"), now + Duration::from_secs(5));
        assert_eq!(d.rate, 27.);
    }
    #[test]
    fn leaving_before_creation_removes_only_that_demo() {
        let mut s = State::default();
        s.go(Page::Ready);
        s.demo();
        s.stop_demo();
        s.demo();
        let reply = |id, name: &str| json!({"id":id,"reply":{"ok":true,"value":{"id":name}}});
        s.receive(reply(2, "e_new"));
        s.receive(reply(1, "e_old"));
        assert_eq!(s.setup.demo.id, "e_new");
        assert!(s.setup.demo.active);
        assert_eq!(s.outbox[3]["args"], json!(["DELETE", "/a/v1/chats/e_old"]));
    }
}

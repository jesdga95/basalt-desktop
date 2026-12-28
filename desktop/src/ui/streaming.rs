//! Presentation state only. Every patch still reaches the conversation in order.
use super::*;
use basalt_desktop::chat::Conversation;
use std::{
    cell::{Cell, RefCell},
    time::Duration,
};

const PREVIEW_DELAY: Duration = Duration::from_millis(150);

#[derive(Default)]
pub(super) struct Stream {
    chat: String,
    generation: u64,
    turn: Option<usize>,
    hold: Option<Task<()>>,
    epoch: u64,
    layout: Cell<(Size<Pixels>, bool, usize)>,
    len: usize,
    pub(super) replies: RefCell<HashMap<usize, markdown::Parsed>>,
    pub(super) read: kept::Kept<conversation::Read>,
    pub(super) outline: RefCell<transcript::Outline>,
    /// The changes that are shown in the turns.
    pub(super) diffs: kept::Kept<code::Diff>,
    /// Where the boxes inside the turns are scrolled to: a turn off screen is not drawn, and would lose it.
    boxes: RefCell<HashMap<String, ScrollHandle>>,
}

impl Stream {
    fn observe(&mut self, chat: &Conversation, pane: usize, selecting: &select::Selecting, cx: &mut Cx) {
        if self.chat != chat.id || self.generation != chat.generation {
            self.chat.clone_from(&chat.id);
            self.generation = chat.generation;
            self.turn = None;
            self.hold = None;
            self.replies.get_mut().clear();
            self.boxes.get_mut().clear();
            selecting.clear();
        }
        let len = chat.turns.len();
        if len < self.len {
            self.replies.get_mut().retain(|i, _| *i < len);
            selecting.keep_turns(len);
        }
        self.len = len;
        let candidate = chat
            .turns
            .last()
            .filter(|t| {
                chat.streaming
                    && t["role"] == "assistant"
                    && list(&t["tool_calls"]).is_empty()
                    && !t["error"].is_string()
                    && t["stopped"] != true
                    && !t["stats"].is_string()
                    && !markdown::split(text(&t["reasoning"]), text(&t["content"])).1.trim().is_empty()
            })
            .map(|_| len - 1);
        if candidate == self.turn {
            return;
        }
        self.turn = candidate;
        // A wake-up already queued for another chat or retry can share this turn index.
        self.epoch = self.epoch.wrapping_add(1);
        let epoch = self.epoch;
        self.hold = candidate.map(|index| {
            let delay = cx.background_executor().timer(PREVIEW_DELAY);
            cx.spawn(async move |this, cx| {
                delay.await;
                let _ = this.update(cx, |ui, cx| {
                    let stream = &mut ui.streams[pane];
                    if stream.epoch == epoch && stream.turn == Some(index) {
                        stream.hold = None;
                        cx.notify();
                    }
                });
            })
        });
    }

    pub(super) fn follow(&self, handle: &ScrollHandle, viewport: Size<Pixels>, live: bool) {
        let (old, was_live, turns) = self.layout.replace((viewport, live, self.len));
        // Respect the reader's scroll position. A composer edit by itself should
        // leave a finished conversation in place.
        if (old != viewport || turns != self.len || live || was_live)
            && handle.max_offset().y + handle.offset().y <= px(1.)
        {
            handle.scroll_to_bottom();
        }
    }

    /// The scroll position of the box `key`, from the top again after it was closed.
    pub(super) fn opened(&self, key: &str) -> ScrollHandle {
        self.boxes.borrow_mut().entry(key.to_owned()).or_default().clone()
    }
    pub(super) fn closed(&self, key: &str) {
        self.boxes.borrow_mut().remove(key);
    }

    pub(super) fn waiting(&self, index: usize) -> bool {
        self.turn == Some(index) && self.hold.is_some()
    }
}

impl Desktop {
    pub(super) fn observe_streams(&mut self, cx: &mut Cx) {
        for (pane, stream) in self.streams.iter_mut().enumerate() {
            let shown =
                if pane == 1 { self.s.panel == Panel::Salty || self.pet.chatting() } else { self.s.page == Page::Chat };
            if !shown {
                self.selecting[pane].clear();
            }
            stream.observe(self.s.conv(pane == 1), pane, &self.selecting[pane], cx);
        }
    }

    pub(super) fn receive_packet(&mut self, packet: V, w: &mut Window, cx: &mut Cx) {
        let event = &packet["data"];
        let grows = packet["event"] == "agent:event" && (event["type"] == "turns" || event["type"] == "writing");
        let patch = grows && (event["chat"] == self.s.chat.id || event["chat"] == self.s.salty.id);
        if event["type"] == "log"
            && self.s.data("log-paused").is_null()
            && self.engine_log.max_offset().y + self.engine_log.offset().y < px(30.)
        {
            self.engine_log.scroll_to_bottom();
        }
        // a sample of the engine or the hardware comes all the time: it draws the Models page only where it shows
        let sample =
            packet["event"] == "stream:message" && matches!(event["type"].as_str(), Some("state" | "hardware"));
        let shown = if sample { model_list::live_view(&self.s) } else { None };
        // text of a chat that is not open shows nowhere: only what its row says can change
        let chat = text(&event["chat"]).to_owned();
        let unseen = self.s.page.shell() && grows && !patch;
        let mark = self.s.chat_mark(&chat);
        self.s.receive(packet);
        if unseen && self.s.outbox.is_empty() && mark == self.s.chat_mark(&chat) {
            return;
        }
        if shown.is_some() && self.s.outbox.is_empty() && shown == model_list::live_view(&self.s) {
            return;
        }
        // Apply data immediately, including tool and approval transitions. Batch only
        // presentation work. Requests and terminal events must also work offscreen.
        if patch && self.s.outbox.is_empty() {
            self.observe_streams(cx);
            if !self.frame_pending {
                self.frame_pending = true;
                if self.pet.visible() && !w.is_window_active() {
                    // Minimized windows may not get a frame. Keep tool cues and Quick Chat
                    // current while still coalescing the tokens of a fast reply.
                    cx.spawn_in(w, async move |this, cx| {
                        cx.background_executor().timer(Duration::from_millis(33)).await;
                        let _ = this.update_in(cx, Self::present_stream);
                    })
                    .detach();
                } else {
                    cx.on_next_frame(w, Self::present_stream);
                }
            }
        } else {
            self.sync(w, cx);
        }
    }

    pub(super) fn present_stream(&mut self, w: &mut Window, cx: &mut Cx) {
        if self.frame_pending {
            self.sync(w, cx);
        }
    }
}

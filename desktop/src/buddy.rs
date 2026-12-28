//! What the small Salty on the text fields shows and where he belongs, worked out from the state. He never changes it.
use crate::{
    asking::questions,
    chat::{Conversation, held},
    state::*,
};
use serde_json::{Value as V, json};
use std::time::{Duration, Instant};

mod pet;
pub mod trip;
pub use pet::PetSettings;

/// Where he is: big in the panel's empty chat, or small on the text field of the panel or of the open chat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Panel,
    Field,
    Main,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mood {
    Idle,
    Hello,
    Typing,
    Send,
    Load,
    Think,
    Read,
    Search,
    Write,
    Run,
    Waiting,
    Done,
    Failed,
    Sleep,
}
impl Mood {
    /// Shown at once; the others wait until he has shown the last one long enough.
    fn urgent(self) -> bool {
        matches!(self, Self::Send | Self::Waiting | Self::Failed | Self::Typing | Self::Hello | Self::Idle)
    }
    /// What he leaves when somebody types: a moment, not work.
    fn calm(self) -> bool {
        matches!(self, Self::Idle | Self::Hello | Self::Done | Self::Failed | Self::Typing | Self::Sleep)
    }
}

/// How the user has set him up, kept with the other choices about the window.
#[derive(Default)]
pub struct Setup {
    pub pet: PetSettings,
    pub hidden: bool,
    pub still: bool,
    pub met: bool,
    /// He stands on the open chat's text field and has to go before the panel may move it.
    pub in_the_way: bool,
    /// The panel opens as soon as he is gone.
    pub opening: bool,
}

impl State {
    pub fn buddy_place(&self) -> Option<Place> {
        if !self.page.shell() {
            return None;
        }
        match (self.panel, self.page) {
            (Panel::Salty, _) if self.salty.turns.is_empty() => Some(Place::Panel),
            _ if self.buddy.hidden => None,
            (Panel::Salty, _) => Some(Place::Field),
            (_, Page::Chat) => Some(Place::Main),
            _ => None,
        }
    }
    pub(crate) fn load_buddy(&mut self, choices: &V) {
        self.buddy.pet = PetSettings::load(&choices["desktop_salty"]);
        self.buddy.hidden = choices["salty_hidden"] == true;
        self.buddy.still = choices["salty_still"] == true;
        self.buddy.met = choices["salty_met"] == true;
    }
    pub fn toggle_buddy(&mut self) {
        self.buddy.hidden = !self.buddy.hidden;
        self.modal = None;
        self.store_choice("salty_hidden", json!(self.buddy.hidden));
    }
    pub fn toggle_buddy_still(&mut self) {
        self.buddy.still = !self.buddy.still;
        self.modal = None;
        self.store_choice("salty_still", json!(self.buddy.still));
    }
    /// He has introduced himself.
    pub fn meet_buddy(&mut self) {
        self.buddy.met = true;
        self.store_choice("salty_met", json!(true));
    }
    /// He is out of the way: open the panel he was asked for.
    pub fn open_waiting_panel(&mut self) {
        self.buddy.in_the_way = false;
        if std::mem::take(&mut self.buddy.opening) {
            self.show_panel(Panel::Salty);
        }
    }
    /// A key pressed between the click and the panel belongs to the panel's field.
    pub fn type_ahead(&mut self, key: &str, typed: Option<&str>) {
        let mut draft = self.field("salty").to_owned();
        match (key, typed) {
            ("backspace", _) => {
                draft.pop();
            }
            ("enter", _) if !draft.trim().is_empty() => {
                self.open_waiting_panel();
                self.send(true);
                return;
            }
            (_, Some(typed)) if !typed.chars().any(char::is_control) => draft.push_str(typed),
            _ => return,
        }
        self.fields.insert("salty", draft);
    }
}

/// What a conversation is doing right now, from its last turns.
fn work(c: &Conversation) -> Option<Mood> {
    if !held(&c.turns).is_empty() || !questions(c).is_empty() {
        return Some(Mood::Waiting);
    }
    if !c.streaming {
        return None;
    }
    let reply = c.turns.iter().rposition(|t| t["role"] != "tool")?;
    let turn = &c.turns[reply];
    let answered =
        |call: &V| c.turns[reply..].iter().any(|t| t["tool_call_id"] == call["id"] && !text(&t["content"]).is_empty());
    if let Some(call) = list(&turn["tool_calls"]).iter().find(|call| !answered(call)) {
        return Some(match text(&call["function"]["name"]) {
            "search" | "search_docs" | "list" | "task" => Mood::Search,
            "run" => Mood::Run,
            "write" | "edit" | "suggest_config" => Mood::Write,
            _ => Mood::Read,
        });
    }
    let writes = turn["role"] == "assistant" && !text(&turn["content"]).trim().is_empty();
    Some(if writes && list(&turn["tool_calls"]).is_empty() { Mood::Write } else { Mood::Think })
}

/// One conversation as he follows it: its work, and the moment that passed last.
#[derive(Default)]
struct Track {
    chat: Option<(String, u64)>,
    streaming: bool,
    work: Option<Mood>,
    moment: Option<Mood>,
}
impl Track {
    fn observe(&mut self, c: &Conversation, greets: bool) {
        // a chat gets its id with its first message
        let same = self
            .chat
            .as_ref()
            .is_some_and(|(id, generation)| *generation == c.generation && (*id == c.id || id.is_empty()));
        if !same {
            self.moment = (greets && c.turns.is_empty()).then_some(Mood::Hello);
        } else if c.streaming && !self.streaming {
            self.moment = Some(Mood::Send);
        } else if self.streaming && !c.streaming {
            let last = c.turns.last().unwrap_or(&V::Null);
            self.moment = if last["error"].is_string() {
                Some(Mood::Failed)
            } else {
                (last["stopped"] != true).then_some(Mood::Done)
            };
        }
        self.chat = Some((c.id.clone(), c.generation));
        self.streaming = c.streaming;
        self.work = work(c);
    }
    fn mood(&self, loading: bool) -> Mood {
        let work =
            if self.moment == Some(Mood::Send) && self.work != Some(Mood::Waiting) { self.moment } else { self.work };
        work.or(loading.then_some(Mood::Load)).or(self.moment).unwrap_or(Mood::Idle)
    }
}

/// A mood stays at least this long, so that a quick tool call does not make him twitch.
const HOLD: Duration = Duration::from_millis(1200);
const SEND: Duration = Duration::from_millis(2000);

/// What he feels: the panel's conversation while the panel is open, else the open chat's.
pub struct Mind {
    main: Track,
    panel: Track,
    open: bool,
    loading: bool,
    mood: Mood,
    since: Instant,
    /// The open chat began to wait for an approval while he is in the panel.
    pub glance: bool,
}
impl Mind {
    pub fn new(now: Instant) -> Self {
        Self {
            main: Track::default(),
            panel: Track::default(),
            open: false,
            loading: false,
            mood: Mood::Idle,
            since: now,
            glance: false,
        }
    }
    pub fn mood(&self) -> Mood {
        self.mood
    }
    pub fn since(&self) -> Instant {
        self.since
    }
    pub fn observe(&mut self, s: &State) {
        self.follow(s, s.panel == Panel::Salty);
    }
    pub fn follow(&mut self, s: &State, panel: bool) {
        let waited = self.main.work == Some(Mood::Waiting);
        self.main.observe(&s.chat, true);
        self.panel.observe(&s.salty, false);
        self.loading = s.model_coming();
        if self.open != panel {
            // a moment that passed while he was elsewhere is over
            self.open = !self.open;
            self.track().moment = None;
        }
        self.glance |= self.open && !waited && self.main.work == Some(Mood::Waiting);
    }
    fn track(&mut self) -> &mut Track {
        if self.open { &mut self.panel } else { &mut self.main }
    }
    /// Somebody types in the field he stands on.
    pub fn typed(&mut self, panel: bool) {
        if panel == self.open && self.want().calm() {
            self.track().moment = Some(Mood::Typing);
        }
    }
    fn want(&self) -> Mood {
        if self.open { self.panel.mood(false) } else { self.main.mood(self.loading) }
    }
    /// He has shown the moment to its end.
    pub fn over(&mut self, mood: Mood) {
        if self.track().moment == Some(mood) {
            self.track().moment = None;
        }
    }
    /// The mood to show at `now`, and when to ask again if another one has to wait.
    pub fn settle(&mut self, now: Instant) -> Option<Instant> {
        if self.mood == Mood::Send && now >= self.since + SEND {
            self.over(Mood::Send);
        }
        let want = self.want();
        let asleep = self.mood == Mood::Sleep && want == Mood::Idle;
        if want == self.mood || asleep {
            return (want == Mood::Send).then_some(self.since + SEND);
        }
        let until = self.since + if self.mood == Mood::Send { SEND } else { HOLD };
        if now < until && !want.urgent() {
            return Some(until);
        }
        self.mood = want;
        self.since = now;
        (want == Mood::Send).then_some(now + SEND)
    }
    /// Nothing happened for long.
    pub fn sleep(&mut self, now: Instant) {
        self.mood = Mood::Sleep;
        self.since = now;
    }
    /// Somebody touched him: he wakes, or stays up longer.
    pub fn wake(&mut self, now: Instant) {
        if matches!(self.mood, Mood::Sleep | Mood::Idle) {
            self.mood = Mood::Idle;
            self.since = now;
        }
    }
}

#[cfg(test)]
mod tests;

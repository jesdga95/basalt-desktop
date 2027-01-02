//! Salty on the text fields: who he is to the window, where he stands, and how he is drawn. The rest of the window is a
//! cached view, so his frames cost only himself.
use super::*;
use basalt_desktop::buddy::{
    Mind, Mood, Place,
    trip::{self, Event, Phase, Site, Trip},
};
use std::{cell::Cell, rc::Rc, time::Duration};

mod acts;
mod lava;
mod menu;
mod pointer;
mod sprites;
mod stage;
#[cfg(test)]
mod tests;

use acts::Cue;
use lava::Lava;
use pointer::{Press, Shake};
use sprites::{Brush, FEET, Sprites};
pub(super) use stage::Stage;
use stage::{Ledge, ROOM, TALL};

/// The window: the app, and Salty in front of it.
pub(super) struct Root {
    desktop: Entity<Desktop>,
    buddy: Entity<Buddy>,
}
impl Root {
    pub fn new(desktop: Entity<Desktop>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let buddy = cx.new(|cx| Buddy::new(&desktop, window, cx));
        desktop.update(cx, |ui, cx| {
            ui.buddy = Some(buddy.clone());
            buddy.update(cx, |buddy, cx| {
                buddy.unseen = !ui.s.buddy.met && !steps::reduce_motion();
                buddy.observe(&ui.s, cx);
            });
        });
        Self { desktop, buddy }
    }
}
impl Render for Root {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let app = AnyView::from(self.desktop.clone()).cached(StyleRefinement::default().size_full());
        div().size_full().relative().child(app).child(self.buddy.clone())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum At {
    /// On the upper edge of a text field, or in the panel's empty chat.
    Edge,
    /// Next to the text field, at its foot.
    Beside,
    /// On his way out from behind it, seen only next to it.
    Slip,
    /// Held, or falling.
    Air,
}

pub(super) struct Buddy {
    desktop: WeakEntity<Desktop>,
    stage: Rc<Stage>,
    art: Rc<Sprites>,
    scrolls: [ScrollHandle; 2],
    mind: Mind,
    recheck: Option<Task<()>>,
    place: Option<Place>,
    /// The panel waits for him to be gone.
    opening: bool,
    hidden: bool,
    stays: bool,
    /// A dialog lies over the window.
    covered: bool,
    active: bool,
    /// The open chat has no messages, so none can take his room.
    empty: bool,
    ledge: Option<Ledge>,
    at: At,
    /// Where he rests on the open chat's field and on the panel's, from its left end to its right.
    rests: [f32; 2],
    x: f32,
    y: f32,
    k: i32,
    /// How far he is down behind the text field, in picture pixels.
    sink: f32,
    shown: usize,
    trip: Option<Trip>,
    lava: Lava,
    shake: Option<Shake>,
    last: Option<Instant>,
    landing: bool,
    /// His first time ever: he comes up before anybody sees him.
    unseen: bool,
    greeted: bool,
    /// Beside the text field until then.
    lounge: Option<Instant>,
    next: Option<&'static str>,
    caret: Option<(f32, Instant)>,
    mouse: Option<(Point<f32>, Instant)>,
    glance: Option<Instant>,
    press: Press,
    away: bool,
    says: Option<(&'static str, Task<()>)>,
    cue: Rc<Cue>,
    life: Option<Task<()>>,
    _active: Subscription,
}

impl Buddy {
    fn new(desktop: &Entity<Desktop>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let ui = desktop.read(cx);
        let (stage, scrolls) = (ui.stage.clone(), ui.transcripts.clone());
        let art = Rc::new(Sprites::load());
        let shown = art.clip("idle").body[0];
        Self {
            desktop: desktop.downgrade(),
            stage,
            art,
            scrolls,
            mind: Mind::new(cx.background_executor().now()),
            recheck: None,
            place: None,
            opening: false,
            hidden: false,
            stays: false,
            covered: false,
            active: window.is_window_active(),
            empty: true,
            ledge: None,
            at: At::Edge,
            rests: [0.86, 0.9],
            x: 0.,
            y: 0.,
            k: 1,
            sink: 0.,
            shown,
            trip: None,
            lava: Lava::default(),
            shake: None,
            last: None,
            landing: false,
            unseen: false,
            greeted: false,
            lounge: None,
            next: None,
            caret: None,
            mouse: None,
            glance: None,
            press: Press::default(),
            away: false,
            says: None,
            cue: Rc::default(),
            life: None,
            _active: cx.observe_window_activation(window, |buddy, window, cx| {
                buddy.active = window.is_window_active();
                if !buddy.moves() {
                    buddy.stop();
                }
                buddy.live(cx);
            }),
        }
    }
    /// Nothing of him moves in a window that is not in front, or when the system asks for less motion.
    fn moves(&self) -> bool {
        self.active && !steps::reduce_motion()
    }
    fn big(&self) -> bool {
        self.place == Some(Place::Panel)
    }
    fn rest(&mut self) -> &mut f32 {
        &mut self.rests[usize::from(self.place == Some(Place::Field))]
    }
    /// He stands or sits somewhere and can be seen.
    fn there(&self) -> bool {
        self.place.is_some() && self.ledge.is_some() && self.trip.is_none() && !self.unseen && self.sink < TALL as f32
    }

    /// The state changed.
    pub fn observe(&mut self, s: &State, cx: &mut Context<Self>) {
        self.mind.observe(s);
        self.stays = s.buddy.still;
        self.empty = s.chat.turns.is_empty();
        self.covered = s.modal.as_deref().is_some_and(|m| !shell::is_menu(m));
        let shown_again = std::mem::replace(&mut self.hidden, s.buddy.hidden) && !self.hidden;
        let (there, new) = (self.there(), s.buddy_place());
        let old = std::mem::replace(&mut self.place, new);
        let opening = std::mem::replace(&mut self.opening, s.buddy.opening);
        if std::mem::take(&mut self.mind.glance) {
            self.glance = Some(cx.background_executor().now());
        }
        if !self.moves() || self.press.held {
            if old != new {
                self.stop();
                self.live(cx);
            }
        } else if self.opening {
            self.leave(old.filter(|_| there));
            self.trip.iter_mut().for_each(|t| t.leaving = true);
        } else if opening && old == new {
            self.trip.iter_mut().for_each(|t| t.leaving = false);
        } else if old != new {
            self.greeted = false;
            match (old, new) {
                // a new conversation in the panel, or he is hidden
                (Some(Place::Field), Some(Place::Panel)) => self.leave(old.filter(|_| there)),
                (Some(_), None) if self.hidden => self.leave(old.filter(|_| there)),
                (_, None) => self.stop(),
                // another page
                (None, Some(Place::Main)) if !shown_again => self.stop(),
                // the panel opened or closed, or the first question went out: he comes up in his new place
                _ => match &mut self.trip {
                    Some(trip) if trip.phase != Phase::Gone => trip.vanish(),
                    Some(_) => {}
                    None => self.trip = Some(Trip::arrive(self.site(new.expect("a place")))),
                },
            }
            self.live(cx);
        }
        if matches!(new, Some(Place::Main | Place::Field)) {
            // before the chat is laid out, so that it still ends at its end
            self.stage.set_room(true);
        }
        self.feel(cx);
        cx.notify();
    }
    fn site(&self, place: Place) -> Site {
        Site { place, x: self.x.round() as i32, y: self.y.round() as i32, k: self.k, taken: false }
    }
    /// He goes down where he stands, `from` his place; from nowhere there is nothing to show.
    fn leave(&mut self, from: Option<Place>) {
        if self.trip.is_some() {
            return;
        }
        // in the air there is no ground to go through
        let from = from.filter(|_| matches!(self.at, At::Edge | At::Beside));
        self.trip = from.map(|place| Trip::leave(self.site(place), self.sink, self.mind.mood() == Mood::Sleep));
        (self.life, self.shake, self.sink) = (None, None, 0.);
        self.hush();
    }
    /// Whatever moves ends here, and he is simply in his place.
    fn stop(&mut self) {
        (self.life, self.trip, self.shake, self.next, self.lounge) = (None, None, None, None, None);
        (self.at, self.sink, self.landing, self.press) = (At::Edge, 0., false, Press::default());
        self.lava.clear();
        self.hush();
    }
    /// The mood follows, now or as soon as he has shown the last one long enough.
    fn feel(&mut self, cx: &mut Context<Self>) {
        let (now, was) = (cx.background_executor().now(), self.mind.mood());
        let next = self.mind.settle(now);
        if was != self.mind.mood() {
            self.hush();
            if !self.big() && self.trip.is_none() {
                self.wake(cx);
            }
        }
        self.recheck = next.map(|at| {
            let timer = cx.background_executor().timer(at.saturating_duration_since(now) + Duration::from_millis(1));
            cx.spawn(async move |this, cx| {
                timer.await;
                let _ = this.update(cx, |buddy, cx| buddy.feel(cx));
            })
        });
    }
    /// Somebody typed in a field; `x` is where the caret is.
    pub fn typed(&mut self, salty: bool, x: Option<Pixels>, scale: f32, cx: &mut Context<Self>) {
        if salty != matches!(self.place, Some(Place::Panel | Place::Field)) {
            return;
        }
        let now = cx.background_executor().now();
        self.caret = x.map(|x| (length(x) * scale, now));
        self.mind.typed(salty);
        self.mind.wake(now);
        self.feel(cx);
        self.cue.nudge();
    }
    fn say(&mut self, words: &'static str, cx: &mut Context<Self>) {
        let timer = cx.background_executor().timer(Duration::from_secs(5));
        let task = cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |buddy, cx| {
                buddy.says = None;
                cx.notify();
            });
        });
        self.says = Some((words, task));
        cx.notify();
    }
    fn hush(&mut self) {
        self.says = None;
    }

    /// How far the text has come down into his room, in picture pixels; more than 0 pushes him down.
    fn pushed(&self, scale: f32) -> f32 {
        let scroll = match self.place {
            Some(Place::Main) if !self.empty => &self.scrolls[0],
            Some(Place::Field) => &self.scrolls[1],
            _ => return -1.,
        };
        let hidden = length(scroll.max_offset().y + scroll.offset().y);
        hidden * scale / self.k as f32 - (ROOM - TALL) as f32
    }
    /// Puts him where he belongs in the window that was just laid out, and moves what moves by itself.
    fn arrange(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (scale, now) = (zoom::density(window), cx.background_executor().now());
        let dt = self.last.map_or(1. / 60., |last| (now - last).as_secs_f32().min(0.05));
        self.ledge = self.place.and_then(|place| self.stage.ledge(place, scale));
        if let Some(ledge) = self.ledge.filter(|_| self.trip.is_none()) {
            self.k = ledge.k;
            let rest = *self.rest();
            match self.at {
                At::Edge => (self.x, self.y) = (ledge.at(rest), ledge.top as f32),
                At::Beside => match ledge.beside {
                    Some(x) => (self.x, self.y) = (x as f32, ledge.ground as f32),
                    None => {
                        (self.at, self.sink) = (At::Edge, 0.);
                        (self.x, self.y) = (ledge.at(rest), ledge.top as f32);
                    }
                },
                At::Slip if ledge.beside.is_none() => (self.at, self.sink) = (At::Edge, trip::DEEP),
                At::Slip | At::Air => {}
            }
        }
        let pushed = self.pushed(scale);
        if self.trip.is_some() {
            self.travel(dt, pushed > 0., window, cx);
        } else if self.at == At::Edge {
            let down = pushed.ceil().clamp(0., TALL as f32 + 2.);
            // he climbs back by himself, or is simply there again when nothing may move
            self.sink = if self.moves() { self.sink.max(down) } else { down };
        }
        if std::mem::replace(&mut self.away, pushed > 0.) != self.away && self.trip.is_none() && !self.press.held {
            self.live_soon(window, cx);
        }
        self.lava.step(dt);
        self.shake(now, window, cx);
        let busy = self.trip.is_some() || !self.lava.still() || self.shake.is_some();
        self.last = busy.then_some(now);
        if busy {
            window.request_animation_frame();
        }
        let main = self.place == Some(Place::Main) && !self.covered && self.moves() && !self.press.held;
        let in_the_way = main && self.trip.as_ref().map_or(self.there(), Trip::seen);
        let _ = self.desktop.update(cx, |ui, _| ui.s.buddy.in_the_way = in_the_way);
        let room = matches!(self.place, Some(Place::Main | Place::Field)) || self.hidden && self.trip.is_some();
        if self.stage.set_room(room) {
            let desktop = self.desktop.clone();
            window.defer(cx, move |_, cx| drop(desktop.update(cx, |_, cx| cx.notify())));
        }
        if self.opening && self.trip.is_none() {
            self.open_panel(window, cx);
        }
    }
    /// Not while the window is being drawn.
    fn live_soon(&self, window: &Window, cx: &mut Context<Self>) {
        let this = cx.entity();
        window.defer(cx, move |_, cx| this.update(cx, |buddy, cx| buddy.live(cx)));
    }
    fn open_panel(&self, window: &Window, cx: &mut Context<Self>) {
        let desktop = self.desktop.clone();
        window.defer(cx, move |window, cx| {
            let _ = desktop.update(cx, |ui, cx| {
                if ui.s.buddy.opening {
                    ui.s.open_waiting_panel();
                    ui.sync(window, cx);
                }
            });
        });
    }
    fn travel(&mut self, dt: f32, taken: bool, window: &mut Window, cx: &mut Context<Self>) {
        let home = self.ledge.zip(self.place).map(|(ledge, place)| Site {
            place,
            x: ledge.at(*self.rest()).round() as i32,
            y: ledge.top,
            k: ledge.k,
            taken,
        });
        let mut left = dt;
        while left > 0. {
            let step = left.min(1. / 240.);
            left -= step;
            let Some(trip) = &mut self.trip else { break };
            if trip.phase == Phase::Gone && self.opening {
                break;
            }
            let came_up = trip.phase == Phase::Wait;
            let event = trip.step(step, home);
            let site = trip.site;
            if came_up && trip.phase == Phase::Rise {
                self.lava.burst(site.x, site.y, site.k);
            }
            if trip.open() {
                self.lava.open(site.x, site.y, site.k)
            } else {
                self.lava.shut()
            }
            (self.x, self.y, self.k) = (site.x as f32, site.y as f32, site.k);
            match event {
                None => continue,
                Some(Event::Gone) => {
                    // the text field moves now, and nothing may stay behind in the air
                    if self.opening {
                        self.lava.clear();
                        self.open_panel(window, cx);
                    }
                    continue;
                }
                Some(Event::Landed) => {
                    self.lava.thud(site.x, site.y, site.k, 0.);
                    (self.landing, self.unseen) = (true, false);
                    self.shown = self.art.clip("land").body[0];
                }
                Some(Event::Stayed) => self.shown = self.art.clip("idle").body[0],
                Some(Event::Away) => self.sink = if taken { TALL as f32 + 2. } else { 0. },
            }
            self.trip = None;
            self.at = At::Edge;
            self.live_soon(window, cx);
        }
    }
    /// His picture on the way.
    fn passing(&self, trip: &Trip) -> usize {
        let standing = self.art.clip("idle").body[0];
        match trip.phase {
            _ if self.mind.mood() == Mood::Sleep && !matches!(trip.phase, Phase::Rise) => self.shown,
            Phase::Tap if trip.tap() < 0.45 => self.art.clip("cast").body[11],
            Phase::Tap if trip.tap() < 0.75 => standing,
            Phase::Tap | Phase::Sink => self.art.look((0, 1))[2],
            _ => standing,
        }
    }
    fn paint(&self, window: &mut Window) {
        if self.covered {
            return;
        }
        window.paint_layer(|window| self.lava.hexagons.iter().for_each(|h| h.paint(window)));
        let at = (self.x.round() as i32, self.y.round() as i32);
        match &self.trip {
            Some(trip) if trip.seen() => {
                let height = trip.height.round() as i32;
                let brush = Brush { at: (at.0, at.1 - height * self.k), k: self.k };
                let hexagon = !trip.behind;
                window.paint_layer(|window| self.stamp(self.passing(trip), &brush, height, hexagon, window));
                let open = self.lava.hexagons.iter().filter(|h| hexagon && !h.shuts);
                window.paint_layer(|window| open.for_each(|h| h.paint_lip(window)));
            }
            None if self.there() => {
                let sink = self.sink.round() as i32;
                let brush = Brush { at: (at.0, at.1 + sink * self.k), k: self.k };
                window.paint_layer(|window| self.stamp(self.shown, &brush, -sink, false, window));
            }
            _ => {}
        }
        window.paint_layer(|window| self.lava.paint_sparks(window));
    }
    /// One frame. Below the ground he is seen only inside the hexagon, if there is one, and from behind the text field
    /// only beside it. `height` is where his feet are, in picture pixels above the ground.
    fn stamp(&self, frame: usize, brush: &Brush, height: i32, hexagon: bool, window: &mut Window) {
        let from = match self.ledge {
            Some(ledge) if self.at == At::Slip && self.trip.is_none() => {
                (ledge.right - brush.at.0 + brush.k - 1).div_euclid(brush.k)
            }
            _ => -FEET.0,
        };
        for b in self.art.frame(frame) {
            let (x, y, w, h) = (b.x as i32, b.y as i32, b.w as i32, b.h as i32);
            let (left, right) = (x.max(from), x + w);
            // the ground lies `height` rows below his feet
            let above = if height < 0 { h.min(height - y).max(0) } else { h };
            brush.paint(left, y, right - left, above, b.color, window);
            for row in (y + above..y + h).filter(|_| hexagon) {
                let deep = row - height;
                if deep <= lava::DEEP {
                    let half = lava::mouth(deep);
                    let (left, right) = (left.max(-half), right.min(half + 1));
                    brush.paint(left, row, right - left, 1, b.color, window);
                }
            }
        }
    }
}

impl Render for Buddy {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (scale, k) = (zoom::density(window), self.k as f32);
        let bubble = self.says.as_ref().filter(|_| self.there() && !self.covered && !self.big()).map(|(words, _)| {
            let right = length(window.viewport_size().width) - (self.x - 26. * k) / scale;
            label(*words, 13., FG)
                .absolute()
                .right(px(right))
                .top(px((self.y - 40. * k) / scale))
                .bg(rgb(0x1e1f23))
                .rounded(px(6.))
                .px(px(10.))
                .py(px(5.))
                .whitespace_nowrap()
        });
        let (place, paint) = (cx.entity(), cx.entity());
        let him = canvas(
            move |_, window, cx| {
                place.update(cx, |buddy, cx| {
                    buddy.arrange(window, cx);
                    buddy.touchable(window, cx)
                })
            },
            move |_, hitbox, window, cx| {
                paint.read(cx).paint(window);
                pointer::listen(&paint, hitbox, window, cx);
            },
        );
        div().absolute().inset_0().font_family("Geist").child(him.absolute().inset_0()).children(bubble)
    }
}

//! Clicks, strokes, and picking him up. He is a lump of basalt: dropped from high up he makes the text field shake.
use super::*;

#[derive(Default)]
pub(super) struct Press {
    /// Where the button went down on him.
    down: Option<Point<f32>>,
    /// He is in the hand or falls out of it.
    pub held: bool,
    /// The turns of a pointer that strokes him: where, when, and which way it went.
    pub strokes: Vec<(f32, Instant, f32)>,
}

/// The text field he fell on goes down under him and shakes. Only drawn: the layout stays, and he rides on it.
pub(super) struct Shake {
    place: Place,
    since: Instant,
    high: f32,
    lasts: f32,
}
/// How hard he lands from `high` pixels up, 0 to 1. `most` is the height of the window above the text field.
fn force(high: f32, most: f32) -> f32 {
    if high < 40. { 0. } else { (0.12 + 0.88 * (high - 40.) / (most - 170.).max(200.)).min(1.) }
}
impl Shake {
    fn new(place: Place, since: Instant, force: f32) -> Self {
        Self { place, since, high: 1. + 7. * force, lasts: 0.15 + 0.3 * force }
    }
    /// How far down the field is now; None when it is over.
    fn down(&self, now: Instant) -> Option<f32> {
        let t = (now - self.since).as_secs_f32();
        let wave = (-4.2 * t / self.lasts).exp() * (std::f32::consts::TAU * t / 0.12).sin();
        (t < self.lasts).then(|| (1.32 * self.high * wave).clamp(-self.high, self.high))
    }
}

/// Pulls him down, in logical pixels per second squared.
const HEAVY: f32 = 4300.;

impl Buddy {
    /// The part of the window that is him.
    pub(super) fn touchable(&self, window: &mut Window, cx: &App) -> Option<Hitbox> {
        let tall = (TALL as f32 - self.sink) * self.k as f32 / window.scale_factor();
        // a file that is dropped on him is meant for the chat
        if cx.has_active_drag() || self.covered || !self.there() || self.at == At::Slip || tall < 12. {
            return None;
        }
        let scale = window.scale_factor();
        let wide = (40. * self.k as f32 / scale).max(40.);
        let origin = point(px(self.x / scale - wide / 2.), px(self.y / scale - tall));
        Some(
            window.insert_hitbox(Bounds::new(origin, size(px(wide), px(tall))), HitboxBehavior::BlockMouseExceptScroll),
        )
    }
    pub(super) fn shake(&mut self, now: Instant, window: &Window, cx: &mut Context<Self>) {
        let scale = window.scale_factor();
        let push = self.shake.as_ref().and_then(|s| Some((s.place, px((s.down(now)? * scale).round() / scale))));
        if push.is_none() {
            self.shake = None;
        }
        if self.stage.push.replace(push) != push {
            let desktop = self.desktop.clone();
            window.defer(cx, move |_, cx| drop(desktop.update(cx, |_, cx| cx.notify())));
        }
    }
    fn pressed(&mut self, at: Point<f32>) {
        self.press.down = Some(at);
    }
    fn moved(&mut self, e: &MouseMoveEvent, at: Point<f32>, on_him: bool, scale: f32, cx: &mut Context<Self>) {
        if self.press.down.is_some() && e.pressed_button != Some(MouseButton::Left) {
            // the button went up where the window did not hear of it
            if self.press.held {
                return self.let_go(scale, cx);
            }
            self.press.down = None;
        }
        let now = cx.background_executor().now();
        let near = |p: Point<f32>| (p.x - self.x).hypot(p.y - self.y) < 260. * self.k as f32;
        let was = self.mouse.replace((at, now));
        if self.press.held && self.press.down.is_some() {
            (self.x, self.y) = (at.x, at.y + 26. * self.k as f32);
            return cx.notify();
        }
        if let Some(down) = self.press.down
            && !self.big()
            && (at.x - down.x).hypot(at.y - down.y) > 5. * scale
        {
            return self.pick_up(cx);
        }
        if near(at) || was.is_some_and(|(p, _)| near(p)) {
            self.cue.nudge();
        }
        // a selection that is dragged across him is no stroke
        if !on_him || e.pressed_button.is_some() {
            self.press.strokes.clear();
            return;
        }
        let strokes = &mut self.press.strokes;
        let last = strokes.last().copied();
        if last.is_none_or(|(x, _, _)| (at.x - x).abs() > 9. * scale) {
            strokes.push((at.x, now, last.map_or(0., |(x, _, _)| (at.x - x).signum())));
            strokes.retain(|(_, at, _)| now - *at < Duration::from_millis(1500));
            let turns = strokes.windows(2).filter(|w| w[0].2 * w[1].2 < 0.).count();
            if turns >= 3 {
                strokes.clear();
                self.play("hearts", cx);
            }
        }
    }
    fn pick_up(&mut self, cx: &mut Context<Self>) {
        (self.press.held, self.at, self.sink) = (true, At::Air, 0.);
        (self.shake, self.lounge) = (None, None);
        self.mind.wake(cx.background_executor().now());
        self.hush();
        let frames = self.art.clone();
        self.life = Some(cx.spawn(async move |him, cx| {
            let clip = frames.clip("drag");
            for &frame in clip.body.iter().cycle() {
                let shown = him.update(cx, |him, cx| {
                    him.shown = if him.moves() { frame } else { clip.body[0] };
                    cx.notify();
                });
                if shown.is_err() {
                    return;
                }
                cx.background_executor().timer(Duration::from_secs_f32(1. / clip.fps)).await;
            }
        }));
    }
    /// Let go: he falls, faster and faster, onto the text field or next to it.
    fn let_go(&mut self, scale: f32, cx: &mut Context<Self>) {
        self.press.down = None;
        let Some(ledge) = self.ledge.filter(|_| self.moves()) else {
            self.press.held = false;
            self.stop();
            return self.live(cx);
        };
        let beside = ledge.beside.filter(|_| self.x > ledge.right as f32 + 8. * scale);
        let to = beside.map_or(self.x.clamp(ledge.from as f32, ledge.to as f32), |x| x as f32);
        let (from, start) = (point(self.x, self.y), cx.background_executor().now());
        let ground = move |ledge: &Ledge| if beside.is_some() { ledge.ground } else { ledge.top } as f32;
        let high = (ground(&ledge) - from.y).max(0.);
        let takes = (2. * high / (HEAVY * scale)).sqrt().max(0.001);
        let hard = if beside.is_some() { 0. } else { force(high / scale, ledge.top as f32 / scale) };
        let frames = self.art.clone();
        self.life = Some(cx.spawn(async move |him, cx| {
            let fall = frames.clip("fall");
            loop {
                let landed = him.update(cx, |him, cx| {
                    let t = (cx.background_executor().now() - start).as_secs_f32();
                    let part = (t / takes).min(1.);
                    let ground = him.ledge.as_ref().map_or(from.y + high, ground);
                    him.x = from.x + (to - from.x) * part;
                    him.y = from.y + (ground - from.y) * part * part;
                    him.shown = fall.body[(t * fall.fps) as usize % fall.body.len()];
                    cx.notify();
                    part >= 1.
                });
                match landed {
                    Ok(false) => cx.background_executor().timer(Duration::from_millis(16)).await,
                    Ok(true) => break,
                    Err(_) => return,
                }
            }
            let _ = him.update(cx, |him, cx| him.land(beside.is_some(), hard, cx));
            let land = frames.clip("land");
            for (i, &frame) in land.body.iter().enumerate() {
                let shown = him.update(cx, |him, cx| {
                    him.shown = frame;
                    cx.notify();
                });
                if shown.is_err() {
                    return;
                }
                let fps = if i < 3 { land.fps - 11. * hard } else { land.fps };
                cx.background_executor().timer(Duration::from_secs_f32(1. / fps)).await;
            }
            let _ = him.update(cx, |him, cx| {
                him.press.held = false;
                him.next = (hard > 0.7).then_some("dizzy");
                him.live(cx);
            });
        }));
    }
    fn land(&mut self, beside: bool, hard: f32, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        self.lava.thud(self.x as i32, self.y as i32, self.k, hard);
        if beside {
            (self.at, self.lounge) = (At::Beside, Some(now + Duration::from_secs(25)));
            return;
        }
        self.at = At::Edge;
        if let Some(ledge) = self.ledge {
            *self.rest() = ledge.part(self.x);
        }
        if let Some(place) = self.place.filter(|_| hard > 0.) {
            self.shake = Some(Shake::new(place, now, hard));
        }
    }
}

/// Listens to the pointer until the next frame.
pub(super) fn listen(buddy: &Entity<Buddy>, hitbox: Option<Hitbox>, window: &mut Window, cx: &mut App) {
    let scale = window.scale_factor();
    let at = move |p: Point<Pixels>| point(f32::from(p.x) * scale, f32::from(p.y) * scale);
    if let Some(hitbox) = &hitbox {
        let held = buddy.read(cx).press.held;
        window.set_cursor_style(if held { CursorStyle::ClosedHand } else { CursorStyle::PointingHand }, hitbox);
    }
    let (him, on) = (buddy.clone(), hitbox.clone());
    window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
        if !phase.bubble() || !on.as_ref().is_some_and(|h| h.is_hovered(window)) {
            return;
        }
        // the text field keeps the focus and the caret
        cx.stop_propagation();
        match e.button {
            MouseButton::Left => him.update(cx, |him, _| him.pressed(at(e.position))),
            MouseButton::Right => {
                let _ = him.read(cx).desktop.clone().update(cx, |ui, cx| {
                    ui.s.modal = Some("salty-menu".into());
                    ui.sync(window, cx);
                });
            }
            _ => {}
        }
    });
    let (him, on) = (buddy.clone(), hitbox);
    window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
        if phase.capture() {
            let on_him = on.as_ref().is_some_and(|h| h.is_hovered(window));
            him.update(cx, |him, cx| him.moved(e, at(e.position), on_him, scale, cx));
        }
    });
    let him = buddy.clone();
    window.on_mouse_event(move |e: &MouseUpEvent, phase, window, cx| {
        if !phase.capture() || e.button != MouseButton::Left || him.read(cx).press.down.is_none() {
            return;
        }
        // a press that began on him is none on the chat behind him
        cx.stop_propagation();
        if him.read(cx).press.held {
            return him.update(cx, |him, cx| him.let_go(scale, cx));
        }
        let clicked = him.update(cx, |him, cx| {
            him.press.down = None;
            let main = him.place == Some(Place::Main);
            if !main {
                him.play("bow", cx);
            }
            main.then(|| him.desktop.clone())
        });
        if let Some(desktop) = clicked {
            let _ = desktop.update(cx, |ui, cx| {
                ui.s.show_panel(Panel::Salty);
                ui.sync(window, cx);
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{Place, Shake, force};
    use std::time::{Duration, Instant};
    #[test]
    fn a_drop_shakes_harder_from_higher_up_and_never_far() {
        assert_eq!(force(30., 670.), 0.);
        let [low, middle, high] = [70., 250., 570.].map(|h| force(h, 670.));
        assert!(0. < low && low < middle && middle < high && high <= 1.);
        let start = Instant::now();
        let shake = Shake::new(Place::Main, start, 1.);
        let path: Vec<f32> = (0..45).filter_map(|i| shake.down(start + Duration::from_millis(i * 10))).collect();
        assert!(path.iter().all(|y| y.abs() <= 8.) && path.iter().any(|y| *y > 6.), "{path:?}");
        assert!(path[1] > 0., "it goes down first");
        assert_eq!(shake.down(start + Duration::from_millis(460)), None);
    }
}

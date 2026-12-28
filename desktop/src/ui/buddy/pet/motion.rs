use super::*;
use basalt_desktop::machines::ServerStatus;
use native::Native;

pub(super) struct Pet {
    desktop: Entity<Desktop>,
    art: Rc<Sprites>,
    native: Native,
    pinned: Option<Bounds<Pixels>>,
    drop_at: Option<Point<Pixels>>,
    mind: Mind,
    status: Option<ServerStatus>,
    following_salty: bool,
    timer: Option<Task<()>>,
    click: Option<Task<()>>,
    gesture: Option<(&'static str, Instant)>,
    press: Option<Point<Pixels>>,
    dragging: bool,
    last_dx: f32,
    turns: u8,
    walking: f32,
    hover: bool,
    last_frame: Option<(usize, i32, bool)>,
}

fn activity(mood: Mood) -> (&'static str, &'static str) {
    match mood {
        Mood::Idle | Mood::Typing => ("idle", ""),
        Mood::Hello => ("hello", ""),
        Mood::Send => ("cast", "Sending…"),
        Mood::Run => ("cast", "Running a tool…"),
        Mood::Load => ("load", "Loading model…"),
        Mood::Think => ("think", "Thinking…"),
        Mood::Search => ("search", "Searching…"),
        Mood::Read => ("read", "Reading…"),
        Mood::Write => ("scribe", "Writing…"),
        Mood::Waiting => ("ask", "Needs your input"),
        Mood::Done => ("hattoss", "Done"),
        Mood::Failed => ("cold", "Something went wrong"),
        Mood::Sleep => ("sleep", ""),
    }
}

impl Pet {
    pub(super) fn new(
        desktop: Entity<Desktop>,
        w: &mut Window,
        cx: &mut Context<Self>,
        pinned: Option<Bounds<Pixels>>,
    ) -> Self {
        let art =
            desktop.read(cx).buddy.as_ref().map(|e| e.read(cx).art.clone()).unwrap_or_else(|| Rc::new(Sprites::load()));
        let now = cx.background_executor().now();
        let mut pet = Self {
            desktop: desktop.clone(),
            art,
            native: Native::new(w),
            pinned,
            drop_at: None,
            mind: Mind::new(now),
            status: None,
            following_salty: false,
            timer: None,
            click: None,
            gesture: Some(("hello", now)),
            press: None,
            dragging: false,
            last_dx: 0.,
            turns: 0,
            walking: 0.,
            hover: false,
            last_frame: None,
        };
        pet.observe(cx);
        cx.observe(&desktop, |pet, _, cx| pet.observe(cx)).detach();
        let handle = w.window_handle();
        // Only an explicit close should disable the preference. The platform also
        // releases this window during a size change and when the app shuts down.
        let owner = desktop.downgrade();
        w.on_window_should_close(cx, move |_, cx| {
            let _ = owner.update(cx, |ui, cx| {
                if ui.pet.sprite == Some(handle) {
                    ui.pet.sprite = None;
                    ui.s.change_pet(|p| p.enabled = false);
                    ui.pet.collapse(cx);
                    cx.notify();
                }
            });
            true
        });
        pet
    }
    fn observe(&mut self, cx: &mut Context<Self>) {
        let ui = self.desktop.read(cx);
        let s = &ui.s;
        let status = s.server_status(&s.machine);
        let now = cx.background_executor().now();
        match (self.status.replace(status), status) {
            (Some(ServerStatus::Offline), ServerStatus::Ready | ServerStatus::Idle) => {
                self.gesture = Some(("relight", now))
            }
            (Some(ServerStatus::Starting), ServerStatus::Ready) => self.gesture = Some(("hattoss", now)),
            _ => {}
        }
        // Keep the completion animation when a reply finishes with the popup closed.
        self.following_salty = ui.pet.chatting()
            || s.panel == Panel::Salty
            || s.salty.streaming
            || !s.salty.approval.id.is_empty()
            || self.following_salty && !s.chat.streaming && s.chat.approval.id.is_empty();
        self.mind.follow(s, self.following_salty);
        cx.notify();
    }
    pub(super) fn command(&mut self, name: &str, w: &mut Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        self.mind.wake(now);
        match name {
            "Take a nap" => {
                self.gesture = None;
                self.mind.sleep(now);
            }
            "Pet Salty" => self.gesture = Some(("hearts", now)),
            _ => self.desktop.update(cx, |ui, cx| ui.popup(Popup::Chat, self.pinned.unwrap_or_else(|| w.bounds()), cx)),
        }
        cx.notify();
    }
    fn down(&mut self, e: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.click = None;
        self.press = Some(e.position);
        self.turns = 0;
        self.last_dx = 0.;
        self.mind.wake(cx.background_executor().now());
        cx.notify();
    }
    fn moved(&mut self, e: &MouseMoveEvent, w: &mut Window, cx: &mut Context<Self>) {
        let Some(start) = self.press else { return };
        if e.pressed_button != Some(MouseButton::Left) {
            self.release(w, cx);
            return;
        }
        let delta = e.position - start;
        if !self.dragging && delta.magnitude() < 4. {
            return;
        }
        self.dragging = true;
        let dx = f32::from(delta.x);
        if dx.abs() > 4. {
            if dx * self.last_dx < 0. {
                self.turns = self.turns.saturating_add(1);
            }
            self.last_dx = dx;
        }
        if let Some(bounds) = self.pinned {
            // GPUI sets layer margins only at creation. Move once, on drop.
            self.drop_at = Some(bounds.origin + delta);
        } else if !self.native.move_to(w, w.bounds().origin + delta) {
            w.start_window_move();
            self.press = None;
            self.dragging = false;
        }
        cx.notify();
    }
    fn release(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.press = None;
        if !std::mem::take(&mut self.dragging) {
            return;
        }
        let now = cx.background_executor().now();
        self.gesture = Some((if self.turns >= 4 { "dizzy" } else { "land" }, now));
        self.mind.wake(now);
        let mut at = self.drop_at.take().unwrap_or_else(|| w.bounds().origin);
        if let Some(area) = screen_at(w.bounds().center(), cx) {
            at = fit(at, w.bounds().size, area).origin;
            self.native.move_to(w, at);
        }
        self.desktop.update(cx, |ui, cx| {
            let origin = Some([f32::from(at.x).round() as i32, f32::from(at.y).round() as i32]);
            ui.pet.last_origin = origin;
            ui.s.change_pet(|p| p.origin = origin);
            if self.pinned.is_some() {
                ui.pet.config = None;
                ui.refresh_pet(cx);
            }
        });
        cx.notify();
    }
    fn up(&mut self, e: &MouseUpEvent, w: &mut Window, cx: &mut Context<Self>) {
        if self.press.is_none() {
            return;
        }
        let dragged = self.dragging;
        self.release(w, cx);
        if dragged {
            return;
        }
        if e.click_count >= 2 {
            self.command("Pet Salty", w, cx);
        } else {
            self.click = Some(cx.spawn_in(w, async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(260)).await;
                let _ = this.update_in(cx, |pet, w, cx| pet.command("Chat with Salty", w, cx));
            }));
        }
    }

    fn walk(&mut self, w: &Window, cx: &App) -> &'static str {
        if let Some(area) = screen_at(w.bounds().center(), cx) {
            let bounds = w.bounds();
            if self.walking == 0. || bounds.left() <= area.left() + px(4.) {
                self.walking = 2.;
            }
            if bounds.right() >= area.right() - px(4.) {
                self.walking = -2.;
            }
            let at = fit(bounds.origin + point(px(self.walking), px(0.)), bounds.size, area);
            if self.native.move_to(w, at.origin) {
                return if self.walking > 0. { "walk-right" } else { "walk-left" };
            }
        }
        "idle"
    }

    fn frame(&mut self, w: &Window, cx: &mut Context<Self>, p: PetSettings) -> (usize, &'static str) {
        let now = cx.background_executor().now();
        let next = self.mind.settle(now);
        let mut elapsed = now.saturating_duration_since(self.mind.since()).as_secs_f32();
        if matches!(self.mind.mood(), Mood::Done | Mood::Hello | Mood::Failed) && elapsed >= 3. {
            self.mind.over(self.mind.mood());
            self.mind.settle(now);
            elapsed = 0.;
        }
        let still = p.still || steps::reduce_motion();
        if self.mind.mood() == Mood::Idle && elapsed >= 60. && !self.hover {
            self.mind.sleep(now);
            elapsed = 0.;
        }
        let mood = self.mind.mood();
        let (mut clip, words) = match (mood, self.status) {
            (Mood::Idle | Mood::Sleep, Some(ServerStatus::Offline)) => ("cold", "Disconnected"),
            (Mood::Idle | Mood::Sleep, Some(ServerStatus::Starting)) => activity(Mood::Load),
            _ => activity(mood),
        };
        if self.dragging {
            clip = "drag";
        } else if let Some((name, start)) = self.gesture {
            let seconds = now.saturating_duration_since(start).as_secs_f32();
            let c = self.art.clip(name);
            if seconds < (c.body.len() as f32 / c.fps).min(3.) && mood != Mood::Waiting {
                clip = name;
                elapsed = seconds;
            } else {
                self.gesture = None;
            }
        } else if clip == "idle" && !still && !self.hover && self.desktop.read(cx).pet.popup.is_none() {
            if elapsed >= 57. {
                elapsed -= 57.;
                clip = "yawn";
            } else if p.wander && !self.desktop.read(cx).pet.wayland && (12.0..18.0).contains(&(elapsed % 24.)) {
                clip = self.walk(w, cx);
            } else if (30.0..33.0).contains(&elapsed) {
                elapsed -= 30.;
                clip = "firefly";
            }
        } else if mood == Mood::Think && elapsed % 8. > 4. {
            clip = "ponder";
        }
        let c = self.art.clip(clip);
        let frame = if still {
            c.body.len() / 3
        } else if c.once {
            ((elapsed * c.fps) as usize).min(c.body.len() - 1)
        } else {
            (elapsed * c.fps) as usize % c.body.len()
        };
        let mut index = c.body[frame];
        if self.hover && clip == "idle" && !still {
            let d = w.mouse_position() - w.viewport_size().center();
            index = self.art.look((f32::from(d.x).signum() as i8, f32::from(d.y).signum() as i8))[2];
        }
        if still
            && !cfg!(target_os = "macos")
            && next.is_none()
            && self.gesture.is_none()
            && !matches!(mood, Mood::Done | Mood::Hello | Mood::Failed)
        {
            self.timer = None;
            return (index, words);
        }
        let fps = if still || mood == Mood::Sleep { if cfg!(target_os = "macos") { 12. } else { 2. } } else { c.fps };
        self.timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs_f32(1. / fps)).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        }));
        (index, words)
    }
}

impl Render for Pet {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.desktop.read(cx).s.buddy.pet;
        let (index, words) = self.frame(w, cx, p);
        let scale = w.scale_factor();
        let size = w.viewport_size();
        let k = (scale * f32::from(p.size)).round().max(1.) as i32;
        let brush = Brush {
            at: ((f32::from(size.width) * scale / 2.) as i32 + 3 * k, (f32::from(size.height) * scale) as i32 - 6 * k),
            k,
        };
        let bubble = p.bubbles && !words.is_empty();
        if (!self.dragging || cfg!(windows))
            && (cfg!(target_os = "macos") || self.last_frame != Some((index, k, bubble)))
        {
            self.native.shape(w, self.art.frame(index), &brush, bubble);
            self.last_frame = Some((index, k, bubble));
        }
        let art = self.art.clone();
        let pet = cx.entity();
        let drawing = canvas(
            |_, _, _| (),
            move |_, _, w, _| {
                // A fast drag can leave the old window bounds before the compositor moves it.
                w.on_mouse_event(move |e: &MouseMoveEvent, phase, w, cx| {
                    if phase.capture() && pet.read(cx).press.is_some() {
                        pet.update(cx, |pet, cx| pet.moved(e, w, cx));
                    }
                });
                for b in art.frame(index) {
                    brush.paint(b.x.into(), b.y.into(), b.w.into(), b.h.into(), b.color, w);
                }
            },
        );
        div()
            .id("desktop-salty")
            .size_full()
            .relative()
            .flex()
            .justify_center()
            .font_family("Geist")
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|pet, _, w, cx| pet.release(w, cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|pet, _, w, cx| {
                    pet.desktop
                        .update(cx, |ui, cx| ui.popup(Popup::Menu, pet.pinned.unwrap_or_else(|| w.bounds()), cx));
                }),
            )
            .on_hover(cx.listener(|pet, inside, _, cx| {
                pet.hover = *inside;
                if *inside {
                    let now = cx.background_executor().now();
                    if pet.mind.mood() == Mood::Sleep {
                        pet.gesture = Some(("stretch", now));
                    }
                    pet.mind.wake(now);
                }
                cx.notify();
            }))
            .child(drawing.absolute().inset_0())
            .when(bubble, |d| {
                d.child(
                    label(words, 12., FG)
                        .mt(px(6.))
                        .h(px(26.))
                        .line_height(px(26.))
                        .bg(rgb(0x202126))
                        .rounded(px(9.))
                        .px(px(10.)),
                )
            })
    }
}

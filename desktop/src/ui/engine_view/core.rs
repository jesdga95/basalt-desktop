use super::*;

const SIZE: f32 = 44.;
const OFF: u32 = 0x676a70;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(in super::super) enum Power {
    Stopped,
    Starting,
    Running,
    Stopping,
    Failed,
    Unknown,
}

impl Power {
    pub(super) fn read(s: &State) -> Self {
        match (text(s.data("engine-power")), text(&s.server["state"])) {
            ("stop", _) | (_, "stopping") => Self::Stopping,
            (_, "running") => Self::Running,
            ("start", _) | (_, "starting") => Self::Starting,
            (_, "stopped") => Self::Stopped,
            (_, "failed") => Self::Failed,
            _ => Self::Unknown,
        }
    }

    pub(super) fn status(self) -> (&'static str, u32) {
        match self {
            Self::Running => ("Running", GREEN),
            Self::Starting => ("Starting", WARN),
            Self::Stopping => ("Stopping", WARN),
            Self::Failed => ("Failed", RED),
            Self::Stopped => ("Stopped", SOFT),
            Self::Unknown => ("Checking", SOFT),
        }
    }

    fn action(self, s: &State) -> (&'static str, Option<&'static str>) {
        if s.switching() {
            return ("Switching engine versions", None);
        }
        if s.data("engine-busy") == true {
            return ("Engine operation in progress", None);
        }
        match self {
            Self::Running => ("Stop engine", Some("stop")),
            Self::Starting => ("Cancel startup", Some("cancel")),
            Self::Stopping => ("Stopping engine", None),
            Self::Unknown => ("Checking engine status", None),
            _ if !s.configured() => ("Choose a model to start the engine", Some("models")),
            _ => ("Start engine", Some("start")),
        }
    }

    /// The words under the mark: the engine's state, or its model count while running.
    pub(super) fn caption_word(self) -> &'static str {
        match self {
            Self::Running => "Running",
            Self::Starting => "Starting",
            Self::Stopping => "Stopping",
            Self::Unknown => "Checking",
            Self::Stopped | Self::Failed => "Start",
        }
    }

    pub(super) fn caption(self, s: &State, cx: &Cx) -> Div {
        if self == Self::Running { models::controls(s, cx) } else { caption(self.caption_word()) }
    }

    pub(super) fn button(self, s: &State, cx: &Cx) -> Stateful<Div> {
        let (tip, op) = self.action(s);
        let face = div()
            .size(px(SIZE))
            .flex_none()
            .measure("engine-core", cx)
            .when(op.is_some(), |d| d.hover(|d| d.opacity(0.84)))
            .child(mark(self));
        // Keep the animation's element ID stable as the available action changes.
        let button = if let Some(op) = op {
            let face = div().flex_none().measure(format!("engine-{op}"), cx).child(face);
            action(cx, "engine-power", face, move |s| {
                if Power::read(s).action(s).1 != Some(op) {
                    return;
                }
                match op {
                    "models" => s.go(Page::Models),
                    "cancel" => s.ask_engine("stop"),
                    _ => s.ask_engine(op),
                }
            })
            .active(|d| d.opacity(0.7))
        } else {
            div().flex_none().child(face).id("engine-power")
        };
        button.tooltip(move |_, cx| cx.new(|_| Tip(tip.into())).into())
    }

    // Reserve the final cell for the Manager's confirmation, even on a slow start.
    fn level(self) -> f32 {
        match self {
            Self::Running => 1.,
            Self::Starting => 0.72,
            Self::Stopping => 0.28,
            _ => 0.,
        }
    }
}

/// Uppercase caption with the mockup's .09em tracking, made of hair spaces since text has no letter spacing.
pub(super) fn caption_text(word: &str) -> Div {
    let spaced: Vec<String> = word.to_uppercase().chars().map(String::from).collect();
    label(spaced.join("\u{200a}"), 11., DIM).line_height(px(14.)).font_family("BasaltMedium")
}

pub(super) fn caption(word: &str) -> Div {
    row().flex_none().pt(px(3.)).h(px(17.)).child(caption_text(word))
}

struct Motion {
    from: f32,
    to: f32,
    since: Instant,
}
impl Motion {
    fn value(&self, now: Instant) -> f32 {
        let distance = now.duration_since(self.since).as_secs_f32() / 0.782;
        let delta = self.to - self.from;
        if distance >= delta.abs() { self.to } else { self.from + distance.copysign(delta) }
    }
    fn update(&mut self, power: Power, now: Instant) -> f32 {
        let value = self.value(now);
        if self.to != power.level() {
            *self = Self { from: value, to: power.level(), since: now };
        }
        value
    }
}

fn light(level: f32, index: usize) -> f32 {
    let t = ((level * 782. - index as f32 * 92.) / 230.).clamp(0., 1.);
    1. - (1. - t).powi(2)
}

fn mark(power: Power) -> impl IntoElement {
    canvas(
        move |_, window, _| {
            window.with_global_id("basalt-core".into(), |id, w| {
                w.with_element_state(id, |state: Option<Motion>, w| {
                    let now = Instant::now();
                    let to = power.level();
                    let mut motion = state.unwrap_or(Motion { from: to, to, since: now });
                    let mut level = motion.update(power, now);
                    if level != to {
                        if steps::reduce_motion() {
                            motion.from = to;
                            level = to;
                        } else {
                            w.request_animation_frame();
                        }
                    }
                    (level, motion)
                })
            })
        },
        |bounds, level, window, _| {
            let scale = SIZE / 68.;
            let unit = |i: f32| {
                let angle = i * std::f32::consts::FRAC_PI_3;
                point(px(angle.cos() * scale), px(angle.sin() * scale))
            };
            for index in 0..7 {
                let mut center = bounds.center();
                if index > 0 {
                    center += unit(index as f32 - 0.5) * 22.;
                }
                let mut path = PathBuilder::fill();
                for i in 0..6 {
                    let vertex = center + unit(i as f32) * 11.14;
                    let before = vertex + unit(i as f32 - 2.) * 1.5;
                    let after = vertex + unit(i as f32 + 2.) * 1.5;
                    if i == 0 {
                        path.move_to(before)
                    } else {
                        path.line_to(before)
                    }
                    path.curve_to(after, vertex);
                }
                path.close();
                let color = rgb(OFF).blend(Rgba { a: light(level, index), ..rgb(ACCENT) });
                window.paint_path(path.build().expect("core hexagon"), color);
            }
        },
    )
    .size_full()
}

#[cfg(test)]
mod tests {
    use super::{Instant, Motion, Power, light};
    #[test]
    fn captions_follow_the_engine_state() {
        assert_eq!(Power::Stopped.caption_word(), "Start");
        assert_eq!(Power::Failed.caption_word(), "Start");
        assert_eq!(Power::Starting.caption_word(), "Starting");
        assert_eq!(Power::Stopping.caption_word(), "Stopping");
        assert_eq!(Power::Unknown.caption_word(), "Checking");
    }
    #[test]
    fn cells_fill_from_the_center_and_empty_in_reverse() {
        for i in 0..7 {
            assert_eq!(light(0., i), 0.);
            assert_eq!(light(1., i), 1.);
            let mid = (i as f32 * 92. + 115.) / 782.;
            assert!(light(mid, i) > light(mid, i + 1));
        }
        assert!(light(Power::Starting.level(), 6) < 1.);
        assert!(light(Power::Stopping.level(), 0) > 0.);
    }
    #[test]
    fn fast_replies_and_reversals_preserve_animation_progress() {
        let since = Instant::now();
        let mut motion = Motion { from: 0., to: 0., since };
        let at = |ms| since + std::time::Duration::from_millis(ms);
        assert_eq!(motion.update(Power::Starting, since), 0.);
        let running = motion.update(Power::Running, at(100));
        assert!(running > 0. && running < 0.2);
        assert_eq!(motion.update(Power::Running, at(800)), 1.);
        assert_eq!(motion.update(Power::Stopped, at(810)), 1.);
        assert!(motion.update(Power::Stopped, at(1100)) < 1.);
        assert_eq!(motion.update(Power::Stopped, at(1700)), 0.);
    }
}

use super::shell::WARN;
use super::*;

const HEX: [(f32, f32); 6] = [(5., 0.3), (9.5, 2.9), (9.5, 8.1), (5., 10.7), (0.5, 8.1), (0.5, 2.9)];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Mark {
    Pending,
    Failed,
    Warn,
    Running,
    Done,
}

pub(crate) fn stroke(window: &mut Window, points: &[Point<Pixels>], width: f32, color: Rgba, closed: bool) {
    let style = StrokeOptions {
        line_width: f32::from(px(width)),
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Default::default()
    };
    let mut path = PathBuilder::default().with_style(PathStyle::Stroke(style));
    path.move_to(points[0]);
    for &p in &points[1..] {
        path.line_to(p);
    }
    if closed {
        path.close();
    }
    window.paint_path(path.build().expect("valid step icon path"), color);
}

fn mark(state: Mark, size: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let center = bounds.center();
            if state == Mark::Failed {
                for sign in [-1., 1.] {
                    let offset = point(px(3.5), px(3.5 * sign));
                    stroke(window, &[center - offset, center + offset], 1.35, rgb(0xe0786c), false);
                }
                return;
            }
            if state == Mark::Warn {
                let top = center - point(px(0.), px(4.5));
                stroke(window, &[top, center + point(px(0.), px(1.5))], 1.6, rgb(WARN), false);
                let low = center + point(px(0.), px(5.));
                stroke(window, &[low, low + point(px(0.), px(0.1))], 1.9, rgb(WARN), false);
                return;
            }
            if state == Mark::Done {
                // Scale the 24-unit icon to the checklist.
                let scale = 16. / 24.;
                let check = [(5., 12.5), (9.5, 17.), (19., 7.5)]
                    .map(|(x, y)| center + point(px((x - 12.) * scale), px((y - 12.) * scale)));
                stroke(window, &check, 2. * scale, rgb(0x8fc79a), false);
                return;
            }
            let scale = (size - 2.) / 12.;
            let hex = HEX.map(|(x, y)| center + point(px((x - 5.) * scale), px((y - 5.5) * scale)));
            stroke(window, &hex, scale, rgb(if state == Mark::Pending { 0x3a3d42 } else { 0x4a4c52 }), true);
        },
    )
    .size(px(size))
    .flex_none()
}

/// A running mark: the hexagon outline plus a 22% dash that traverses it once every 1.4 seconds. It moves by itself,
/// also while nothing else draws the window, as while a tool call runs.
fn running(size: f32) -> impl IntoElement {
    let still = reduce_motion();
    let phase = if still { 0. } else { (EPOCH.elapsed().as_secs_f32() / 1.4).fract() };
    div()
        .size(px(size))
        .flex_none()
        .debug_selector(|| "spinner".into())
        .child(dash(size, phase))
        .when(!still, |d| d.child(tick()))
}
/// The running mark at `phase`, from 0 to 1, of its way round.
fn dash(size: f32, phase: f32) -> impl IntoElement {
    let scale = (size - 2.) / 12.;
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let center = bounds.center();
            let hex = HEX.map(|(x, y)| center + point(px((x - 5.) * scale), px((y - 5.5) * scale)));
            stroke(window, &hex, scale, rgb(0x4a4c52), true);
            let start = phase * 6.;
            let end = start + 0.22 * 6.;
            let at = |pos: f32| {
                let i = pos.floor() as usize % 6;
                hex[i] + (hex[(i + 1) % 6] - hex[i]) * pos.fract()
            };
            let mut dash = vec![at(start)];
            for i in start.floor() as usize + 1..end.ceil() as usize {
                dash.push(hex[i % 6])
            }
            dash.push(at(end));
            for (width, alpha) in [(4.6, 22), (2.6, 60), (1.1, 255)] {
                stroke(window, &dash, width * scale, rgba(0xffffff00 | alpha), false);
            }
        },
    )
    // A bare canvas has no intrinsic size; without this it paints
    // at the top of the wrapper instead of centered in it.
    .size(px(size))
    .flex_none()
}
pub fn installing() -> Div {
    row()
        .h(px(46.))
        .px(px(22.))
        .gap(px(12.))
        .rounded(px(8.))
        .bg(rgb(ACCENT))
        .opacity(0.55)
        .child(running(16.))
        .child(label("Installing", 15., BG).font_weight(FontWeight::MEDIUM))
}
pub fn checklist(steps: &[V]) -> Div {
    col().mt(px(4.)).gap(px(7.)).children(steps.iter().map(|step| {
        let state = if step["done"] == true && step["warn"] == true {
            Mark::Warn
        } else if step["done"] == true {
            Mark::Done
        } else if step["failed"] == true {
            Mark::Failed
        } else if step["done"] == false {
            Mark::Running
        } else {
            Mark::Pending
        };
        row()
            .gap(px(10.))
            .h(px(22.5))
            .child(if state == Mark::Running {
                running(16.).into_any_element()
            } else {
                mark(state, 16.).into_any_element()
            })
            .child(
                label(
                    text(&step["step"]).to_owned(),
                    15.,
                    if step["failed"] == true {
                        0xe0786c
                    } else if state == Mark::Pending {
                        MUTED
                    } else {
                        FG
                    },
                )
                .flex_none(),
            )
            .child(
                label(text(&step["output"]).to_owned(), 13., if state == Mark::Warn { WARN } else { MUTED })
                    .font_family("Geist Mono")
                    .min_w_0()
                    .truncate(),
            )
    }))
}

pub fn spinner() -> impl IntoElement {
    running(16.)
}

/// The hex loader at the size of a line of small text.
pub fn small_spinner() -> impl IntoElement {
    running(13.)
}

pub fn loading() -> impl IntoElement {
    running(26.)
}

pub fn outline_hexagon(width: f32, height: f32) -> impl IntoElement {
    draw_hexagon(width, height, true, Some(0x5f6268))
}
/// The status mark: a filled pointy-top hex at the one standard size, never a dot.
pub fn status_hexagon(color: u32) -> impl IntoElement {
    filled_hexagon(color, 10., 11.)
}
fn filled_hexagon(color: u32, width: f32, height: f32) -> impl IntoElement {
    draw_hexagon(width, height, false, Some(color))
}
// Follow the surrounding control's color, including its hover state.
pub(super) fn control_hexagon(width: f32, height: f32, outline: bool) -> impl IntoElement {
    draw_hexagon(width, height, outline, None)
}
fn draw_hexagon(width: f32, height: f32, outline: bool, color: Option<u32>) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |b, _, w, _| {
            let color = color.map(rgb).unwrap_or_else(|| w.text_style().color.into());
            let points = HEX.map(|(x, y)| b.origin + point(px(x * width / 10.), px(y * height / 11.)));
            if outline {
                stroke(w, &points, width / 10., color, true);
                return;
            }
            let mut path = PathBuilder::fill();
            for (i, p) in points.into_iter().enumerate() {
                if i == 0 { path.move_to(p) } else { path.line_to(p) }
            }
            path.close();
            w.paint_path(path.build().expect("hexagon"), color);
        },
    )
    .w(px(width))
    .h(px(height))
    .flex_none()
}

pub(super) fn reduce_motion() -> bool {
    #[cfg(target_os = "macos")]
    {
        objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

// Keep the control still for fast saves. Only a pending control owns an animation.
pub(super) fn save_indicator(color: u32) -> impl IntoElement {
    use std::time::Duration;
    let still = reduce_motion();
    let delay = Animation::new(Duration::from_millis(150));
    let spin = if still {
        Animation::new(Duration::from_millis(1))
    } else {
        Animation::new(Duration::from_millis(850)).repeat()
    };
    div().size(px(14.)).flex_none().with_animations("saving", vec![delay, spin], move |d, stage, phase| {
        d.when(stage == 1, |d| {
            let turn = if still { 0. } else { phase };
            d.child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, w, _| {
                        let arc: [_; 25] = std::array::from_fn(|i| {
                            let a = std::f32::consts::TAU * (turn + i as f32 / 32.);
                            bounds.center() + point(px(4. * a.sin()), px(-4. * a.cos()))
                        });
                        stroke(w, &arc, 1.5, rgb(color), false);
                    },
                )
                .size_full(),
            )
        })
    })
}

// A hexagon that moves by itself steps at TICK instead of every display frame: that is smooth at this size, and a
// window with no other motion draws 20 times a second, not at the display's rate.
const TICK: std::time::Duration = std::time::Duration::from_millis(50);
const PULSE_PERIOD: f32 = 1.6;
static EPOCH: std::sync::LazyLock<std::time::Instant> = std::sync::LazyLock::new(std::time::Instant::now);
#[derive(Default)]
struct Ticking(bool);
impl Global for Ticking {}

fn pulse_opacity(elapsed: f32) -> f32 {
    0.675 - 0.325 * (std::f32::consts::TAU * (elapsed / PULSE_PERIOD).fract()).cos()
}
/// Draws the window again after a tick, once for every hexagon on screen that asks.
pub(super) fn tick() -> impl IntoElement {
    let schedule = |window: &Window, cx: &mut App| {
        if std::mem::replace(&mut cx.default_global::<Ticking>().0, true) {
            return;
        }
        let window = window.window_handle();
        let timer = cx.background_executor().timer(TICK);
        cx.spawn(async move |cx| {
            timer.await;
            cx.update(|cx| {
                cx.default_global::<Ticking>().0 = false;
                let _ = window.update(cx, |_, window, _| window.refresh());
            })
        })
        .detach();
    };
    canvas(move |_, window, cx| schedule(window, cx), |_, _, _, _| {}).absolute().size_0()
}
pub(super) fn pulsing_hexagon(color: u32, width: f32, height: f32) -> AnyElement {
    let dot = filled_hexagon(color, width, height);
    if reduce_motion() {
        return dot.into_any_element();
    }
    div().flex_none().opacity(pulse_opacity(EPOCH.elapsed().as_secs_f32())).child(dot).child(tick()).into_any_element()
}

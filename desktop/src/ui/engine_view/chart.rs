use super::*;
use chrono::{Local, TimeZone};

fn clock(t: i64) -> String {
    Local.timestamp_opt(t, 0).single().map(|v| v.format("%H:%M:%S").to_string()).unwrap_or_default()
}
fn tick(n: f64) -> String {
    if n >= 1000. {
        format!("{:.1}K", n / 1000.)
    } else if n.fract() != 0. {
        format!("{n:.1}")
    } else {
        n.to_string()
    }
}
fn tooltip(time: &str, value: f64, unit: &str) -> String {
    let space = if unit == "%" { "" } else { " " };
    format!("{time}   {}{space}{unit}", tick(value))
}
pub(super) fn plot(s: &State, index: usize, seconds: i64, suffix: &'static str, height: f32, cx: &Cx) -> Stateful<Div> {
    // the third readout is the experts' share in VRAM for a model with experts, else its weights' GiB
    let weights =
        basalt_desktop::engine::tiers(&s.frame).is_none() && basalt_desktop::engine::experts_held(&s.frame).is_none();
    let series = if index == 2 && weights { 3 } else { index };
    let (end, data) = s.history.plot(series, seconds);
    let paused = s.history.paused();
    let peak = data.iter().map(|v| v.1).fold(1., f64::max);
    let unit = 10f64.powf((peak / 4.).log10().floor());
    let ceiling = (peak / (4. * unit)).ceil() * 4. * unit;
    let graph = canvas(
        |_, _, _| (),
        move |bounds, _, w, cx| {
            let left = bounds.left();
            let right = bounds.right() - px(43.);
            let top = bounds.top() + px(10.);
            let bottom = bounds.bottom() - px(26.);
            let width = right - left;
            let height = bottom - top;
            let shape = |word: String, w: &mut Window, color| {
                let mut run = w.text_style().to_run(word.len());
                run.font = font("Geist");
                run.color = rgb(color).into();
                w.text_system().shape_line(word.into(), px(12.), &[run], None)
            };
            let paint = |word: String, x, y, w: &mut Window, cx: &mut App, color| {
                let _ = shape(word, w, color).paint(point(x, y), px(17.), TextAlign::Left, None, w, cx);
            };
            for i in 0..=4 {
                let y = bottom - height * (i as f32 / 4.);
                w.paint_quad(fill(Bounds::new(point(left, y), size(width, px(1.))), rgba(0xffffff0e)));
                paint(tick(ceiling * i as f64 / 4.), right + px(8.), y - px(8.), w, cx, DIM);
            }
            if data.is_empty() {
                paint("Waiting for samples…".into(), left + px(4.), top + height * 0.42, w, cx, SOFT);
                return;
            }
            for i in 0..4 {
                let title = if i == 3 && !paused { "Now".to_string() } else { clock(end - seconds + i * seconds / 3) };
                let x = left + width * (i as f32 / 3.)
                    - px(if i == 0 {
                        0.
                    } else if i == 3 && paused {
                        50.
                    } else {
                        25.
                    });
                paint(title, x, bottom + px(7.), w, cx, DIM);
            }
            let points = data
                .iter()
                .map(|&(at, v)| {
                    point(right - width * ((end - at) as f32 / seconds as f32), bottom - height * (v / ceiling) as f32)
                })
                .collect::<Vec<_>>();
            let last = points[points.len() - 1];
            if points.len() > 1 {
                let mut area = PathBuilder::fill();
                area.move_to(point(points[0].x, bottom));
                for &p in &points {
                    area.line_to(p)
                }
                area.line_to(point(last.x, bottom));
                area.close();
                if let Ok(path) = area.build() {
                    w.paint_path(
                        path,
                        linear_gradient(
                            180.,
                            linear_color_stop(rgba(0xff7a3d40), 0.),
                            linear_color_stop(rgba(0xff7a3d03), 1.),
                        ),
                    )
                }
                steps::stroke(w, &points, 1.7, rgb(ACCENT), false);
            }
            let mouse = w.mouse_position();
            let mut spot = last;
            if bounds.contains(&mouse) && mouse.x >= points[0].x && mouse.x <= right {
                let i = points.partition_point(|p| p.x < mouse.x).min(points.len() - 1);
                spot = points[i];
                w.paint_quad(fill(Bounds::new(point(spot.x, top), size(px(1.), height)), rgba(0xffffff45)));
                let line = shape(tooltip(&clock(data[i].0), data[i].1, suffix), w, INK);
                let pad = px(8.);
                let tip_width = line.width.ceil() + pad * 2.;
                let x =
                    if spot.x + pad + tip_width <= right { spot.x + pad } else { (spot.x - pad - tip_width).max(left) };
                let y = if spot.y < top + px(40.) { bottom - px(28.) } else { top };
                w.paint_quad(fill(Bounds::new(point(x, y), size(tip_width, px(25.))), rgb(HOVER)).corner_radii(px(5.)));
                let _ = line.paint(point(x + pad, y + px(4.)), px(17.), TextAlign::Left, None, w, cx);
            }
            w.paint_quad(
                fill(Bounds::new(spot - point(px(3.), px(3.)), size(px(6.), px(6.))), rgb(ACCENT)).corner_radii(px(3.)),
            );
        },
    )
    .size_full();
    div()
        .w_full()
        .flex_none()
        .h(px(height))
        .measure("engine-chart", cx)
        .id("engine-plot")
        .on_mouse_move(cx.listener(|_, _, _, cx| cx.notify()))
        .on_hover(cx.listener(|_, _, _, cx| cx.notify()))
        .child(graph)
}

#[cfg(test)]
mod tests {
    use super::tooltip;

    #[test]
    fn chart_values_include_the_selected_unit() {
        assert_eq!(tooltip("16:53:02", 434.8, "tok/s"), "16:53:02   434.8 tok/s");
        assert_eq!(tooltip("16:53:03", 0., "tok/s"), "16:53:03   0 tok/s");
        assert_eq!(tooltip("16:53:04", 87.5, "%"), "16:53:04   87.5%");
        assert_eq!(tooltip("16:53:05", 20.8, "GiB"), "16:53:05   20.8 GiB");
    }
}

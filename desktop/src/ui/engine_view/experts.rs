//! The experts at work: one cell for every few experts, from the engine's `experts_map`. A cell's color is where its
//! experts live, and it glows as they are looked up.
use super::*;
use std::{cell::RefCell, collections::BTreeMap, time::Instant};

/// Where a cell's experts live, in the order the engine numbers them, with the color and the words for it.
const TIERS: [(u32, &str); 4] = [(0xc2cad0, "This card"), (0x9a86e0, "Second card"), (0x5e6a75, "RAM"), (WARN, "Disk")];
/// The engine's own ember scale, from stone to white heat.
const HEAT: [(f32, [f32; 3]); 6] = [
    (0., [42., 51., 60.]),
    (0.30, [90., 42., 30.]),
    (0.48, [184., 64., 26.]),
    (0.64, [242., 102., 43.]),
    (0.82, [255., 181., 71.]),
    (1., [255., 241., 214.]),
];
const GAP: f32 = 2.;
const KEY: f32 = 26.;

fn ember(t: f32) -> u32 {
    let t = t.clamp(0., 1.);
    let i = HEAT.iter().position(|s| s.0 >= t).unwrap_or(HEAT.len() - 1).max(1);
    let (a, b) = (HEAT[i - 1], HEAT[i]);
    let f = (t - a.0) / (b.0 - a.0);
    a.1.iter().zip(b.1).fold(0, |c, (x, y)| (c << 8) | (x + (y - x) * f).round() as u32)
}

fn numbers(v: &V) -> Vec<f32> {
    list(v).iter().map(|n| number(n) as f32).collect()
}

/// The engine has a map of its experts to show: false for a dense model, and before a model is loaded.
pub(super) fn has_map(f: &V) -> bool {
    f["experts_map"]["kind"] == "experts" && !list(&f["experts_map"]["tier"]).is_empty()
}

/// The grid with the largest cells that holds `n` in the space: its columns and the width of a cell.
fn layout(n: usize, width: f32, height: f32) -> (usize, f32) {
    let mut best = (1, 0.);
    for columns in 8..=n.clamp(8, 96) {
        let rows = n.div_ceil(columns) as f32;
        let wide = width / (columns as f32 + 0.5) - GAP;
        let high = (height - rows * GAP * 0.87) / (rows * 0.75 + 0.25) / 1.1547;
        // full rows only, unless nothing else fits: a ragged last row reads as missing experts
        let cell = wide.min(high) - if n.is_multiple_of(columns) { 0. } else { 1. };
        if cell > best.1 {
            best = (columns, cell);
        }
    }
    (best.0, best.1.max(3.))
}

/// How hot each cell should be: 0 for the quieter ones and 1 at the busy end, so a cell glows for being busier than most.
fn targets(routed: &[f32]) -> Vec<f32> {
    let mut sorted = routed.to_vec();
    sorted.sort_by(f32::total_cmp);
    let at = |share: f32| sorted.get((sorted.len() as f32 * share) as usize).copied().unwrap_or(0.);
    let base = at(0.3);
    let scale = (at(0.97) - base).max(1.);
    routed.iter().map(|r| ((r - base) / scale).clamp(0., 1.)).collect()
}

/// What moves between the engine's samples, which come once a second.
#[derive(Default)]
struct Glow {
    heat: Vec<f32>,
    spark: Vec<f32>,
    last: Option<Instant>,
    seed: u32,
}
thread_local!(static GLOW: RefCell<Glow> = RefCell::default());

impl Glow {
    fn chance(&mut self) -> f32 {
        self.seed = self.seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.seed >> 8) as f32 / (1 << 24) as f32
    }
    /// Move `dt` seconds on: heat rises fast and cools slowly, and each cell sparks at its own rate.
    fn step(&mut self, routed: &[f32], dt: f32, still: bool) {
        if self.heat.len() != routed.len() {
            self.heat = vec![0.; routed.len()];
            self.spark = self.heat.clone();
        }
        let targets = targets(routed);
        if still {
            self.heat = targets;
            self.spark.fill(0.);
            return;
        }
        let (up, down, fade) = (1. - (-dt / 0.25).exp(), 1. - (-dt / 1.4).exp(), (-dt / 0.28).exp());
        // about 70 sparks a second over the whole map at most
        let share = (70. / routed.iter().sum::<f32>().max(1.)).min(1.);
        for i in 0..routed.len() {
            let gap = targets[i] - self.heat[i];
            self.heat[i] += gap * if gap > 0. { up } else { down };
            self.spark[i] *= fade;
            if routed[i] > 0. && self.chance() < routed[i] * share * dt {
                self.spark[i] = 1.;
            }
        }
    }
    fn cooling(&self) -> bool {
        self.heat.iter().chain(&self.spark).any(|v| *v > 0.01)
    }
}

fn hexagon(path: &mut PathBuilder, at: Point<Pixels>, radius: f32) {
    for k in 0..6 {
        let a = std::f32::consts::FRAC_PI_3 * k as f32 - std::f32::consts::FRAC_PI_2;
        let p = at + point(px(a.cos() * radius), px(a.sin() * radius));
        if k == 0 { path.move_to(p) } else { path.line_to(p) }
    }
    path.close();
}

/// Cells of one color are drawn as one path: the map is hundreds of cells, many times a second.
#[derive(Default)]
struct Cells(BTreeMap<u32, PathBuilder>);
impl Cells {
    fn add(&mut self, color: u32, alpha: f32, at: Point<Pixels>, radius: f32) {
        let alpha = (alpha.clamp(0., 1.) * 15.).round() as u32 * 17;
        if alpha > 0 {
            hexagon(self.0.entry(color << 8 | alpha).or_insert_with(PathBuilder::fill), at, radius);
        }
    }
    fn paint(self, w: &mut Window) {
        for (color, path) in self.0 {
            if let Ok(path) = path.build() {
                w.paint_path(path, rgba(color));
            }
        }
    }
}

fn describe(tier: usize, routed: f32) -> String {
    let place = TIERS[tier.min(3)].1;
    if routed > 0. { format!("{place} · {} lookups/s", grouped(routed.round() as f64)) } else { place.into() }
}

pub(super) fn map(s: &State, height: f32, cx: &Cx) -> Stateful<Div> {
    let m = &s.frame["experts_map"];
    let tier: Vec<usize> = list(&m["tier"]).iter().map(|t| number(t) as usize).collect();
    let (recent, mut routed) = (numbers(&m["recent"]), numbers(&m["routed"]));
    routed.resize(tier.len(), 0.);
    let still = steps::reduce_motion();
    let moving = !still && (routed.iter().any(|r| *r > 0.) || GLOW.with_borrow(Glow::cooling));
    let mut key = row().h(px(KEY)).items_end().gap(px(14.));
    for (i, (color, place)) in TIERS.into_iter().enumerate() {
        if tier.contains(&i) {
            key = key.child(row().gap(px(6.)).child(steps::status_hexagon(color)).child(label(place, 12., DIM)));
        }
    }
    let each = (number(&m["total"]) / tier.len().max(1) as f64).round();
    if each > 1. {
        key = key.child(div().flex_1()).child(label(format!("{each} experts a cell"), 12., DIM).truncate());
    }
    let cells = canvas(
        |_, _, _| (),
        move |bounds, _, w, cx| {
            let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            let (columns, cell) = layout(tier.len(), width, height);
            let radius = cell * 0.57735;
            let place = |i: usize| {
                let (r, c) = (i / columns, i % columns);
                let shift = if r % 2 == 1 { (cell + GAP) / 2. } else { 0. };
                bounds.origin
                    + point(
                        px(cell / 2. + c as f32 * (cell + GAP) + shift),
                        px(radius + r as f32 * (radius * 1.5 + GAP * 0.87)),
                    )
            };
            let mut sorted = recent.clone();
            sorted.sort_by(f32::total_cmp);
            let usual = sorted.get(sorted.len() / 2).copied().filter(|v| *v > 0.).unwrap_or(1.);
            let (mut stone, mut halo, mut fire, mut core) =
                (Cells::default(), Cells::default(), Cells::default(), Cells::default());
            GLOW.with_borrow_mut(|glow| {
                let now = Instant::now();
                let dt = glow.last.replace(now).map_or(0., |t| (now - t).as_secs_f32().min(0.1));
                glow.step(&routed, dt, still);
                for (i, &t) in tier.iter().enumerate() {
                    let at = place(i);
                    let used = recent.get(i).copied().unwrap_or(0.);
                    stone.add(TIERS[t.min(3)].0, 0.14 + 0.26 * (1. - (-used / usual / 6.).exp()), at, radius);
                    let (heat, spark) = (glow.heat[i], glow.spark[i]);
                    let lit = heat.max(spark * 0.9);
                    if lit < 0.04 {
                        continue;
                    }
                    // a few steps of color, so that cells still share paths
                    let color = ember(0.3 + 0.56 * ((heat + spark * 0.45).min(1.) * 12.).round() / 12.);
                    fire.add(color, lit * 1.15, at, radius * 0.96);
                    if lit > 0.5 {
                        halo.add(color, (lit - 0.5) * 0.3, at, radius * 2.);
                    }
                    if spark > 0.3 {
                        core.add(ember(0.9), (spark - 0.3) * 0.8, at, radius * 0.5);
                    }
                }
            });
            for layer in [stone, halo, fire, core] {
                layer.paint(w);
            }
            let mouse = w.mouse_position();
            if !bounds.contains(&mouse) {
                return;
            }
            let near = |i: &usize| {
                let d = place(*i) - mouse;
                f32::from(d.x).hypot(f32::from(d.y))
            };
            let Some(i) = (0..tier.len()).min_by(|a, b| near(a).total_cmp(&near(b))).filter(|i| near(i) < cell) else {
                return;
            };
            let word = describe(tier[i], routed[i]);
            let mut run = w.text_style().to_run(word.len());
            run.font = font("Geist");
            run.color = rgb(INK).into();
            let line = w.text_system().shape_line(word.into(), px(12.), &[run], None);
            let at = place(i);
            let mut ring = PathBuilder::stroke(px(1.5));
            hexagon(&mut ring, at, radius + 1.);
            if let Ok(ring) = ring.build() {
                w.paint_path(ring, rgb(INK));
            }
            let tip = line.width.ceil() + px(16.);
            let x = (at.x - tip / 2.).clamp(bounds.left(), (bounds.right() - tip).max(bounds.left()));
            let above = at.y - px(radius + 31.);
            let y = if above < bounds.top() { at.y + px(radius + 6.) } else { above };
            w.paint_quad(fill(Bounds::new(point(x, y), size(tip, px(25.))), rgb(HOVER)).corner_radii(px(5.)));
            let _ = line.paint(point(x + px(8.), y + px(4.)), px(17.), TextAlign::Left, None, w, cx);
        },
    )
    .size_full();
    col()
        .flex_1()
        .min_w_0()
        .h(px(height))
        .measure("engine-experts", cx)
        .id("engine-experts")
        .on_mouse_move(cx.listener(|_, _, _, cx| cx.notify()))
        .on_hover(cx.listener(|_, _, _, cx| cx.notify()))
        .child(div().w_full().h(px(height - KEY)).flex_none().child(cells))
        .child(key)
        .when(moving, |d| d.child(steps::tick()))
}

#[cfg(test)]
mod tests {
    use super::{GAP, Glow, describe, has_map, json, layout, targets};

    #[test]
    fn the_grid_fills_the_space_with_full_rows() {
        for (width, height) in [(422., 165.), (640., 165.), (300., 165.)] {
            let (columns, cell) = layout(576, width, height);
            assert_eq!(576 % columns, 0, "{width}: {columns} columns");
            let rows = (576 / columns) as f32;
            assert!((columns as f32 + 0.5) * (cell + GAP) <= width + 0.1, "{width}");
            assert!(rows * (cell * 1.1547 * 0.75 + GAP * 0.87) + cell * 1.1547 * 0.25 <= height + 0.1, "{width}");
            assert!(cell > 6., "{width}: {cell}");
        }
    }
    #[test]
    fn cells_glow_for_being_busier_than_most() {
        let mut routed = vec![10.; 90];
        routed.extend([100.; 10]);
        let t = targets(&routed);
        assert_eq!((t[0], t[95]), (0., 1.));
        assert!(targets(&[0.; 8]).iter().all(|v| *v == 0.), "an idle engine is dark");
    }
    #[test]
    fn heat_rises_faster_than_it_cools_and_reduced_motion_has_no_sparks() {
        let (busy, idle) = (vec![0., 0., 0., 50.], vec![0.; 4]);
        let mut glow = Glow::default();
        glow.step(&busy, 0.1, false);
        let up = glow.heat[3];
        glow.heat[3] = 1.;
        glow.step(&idle, 0.1, false);
        assert!(up > 1. - glow.heat[3], "{up} {}", glow.heat[3]);
        glow.step(&busy, 0., true);
        assert_eq!((glow.heat[3], glow.spark[3]), (1., 0.));
    }
    #[test]
    fn a_cell_says_where_its_experts_live_and_how_busy_they_are() {
        assert_eq!(describe(1, 1234.4), "Second card · 1,234 lookups/s");
        assert_eq!(describe(2, 0.), "RAM");
    }
    #[test]
    fn only_a_model_with_experts_has_a_map() {
        assert!(has_map(&json!({"experts_map": {"kind": "experts", "tier": [0, 1]}})));
        assert!(!has_map(&json!({"experts_map": {"kind": "weights", "tier": [0, 1]}})));
        assert!(!has_map(&json!({"experts_map": null})));
    }
}

// The dashboard's seeded contour field. Keep the arithmetic in f64 until
// sampling the height grid, like the canvas version's Float32Array.
use resvg::tiny_skia::{Color, LineCap, Paint, PathBuilder, Pixmap, Stroke, Transform};

pub(super) fn mulberry(mut state: u32) -> impl FnMut() -> f64 {
    move || {
        state = state.wrapping_add(0x6d2b79f5);
        let t = (state ^ (state >> 15)).wrapping_mul(1 | state);
        let t = t.wrapping_add((t ^ (t >> 7)).wrapping_mul(61 | t)) ^ t;
        f64::from(t ^ (t >> 14)) / 4294967296.
    }
}

fn smooth(t: f64) -> f64 {
    t * t * (3. - 2. * t)
}

fn noise(seed: u32) -> impl Fn(f64, f64) -> f64 {
    let mut random = mulberry(seed);
    let table: Vec<_> = (0..65536).map(|_| random()).collect();
    let at = |x: i32, y: i32| ((y & 255) * 256 + (x & 255)) as usize;
    move |mut x, mut y| {
        let mut amplitude = 0.5;
        let mut value = 0.;
        for _ in 0..5 {
            let (i, j) = (x.floor() as i32, y.floor() as i32);
            let (u, v) = (smooth(x - x.floor()), smooth(y - y.floor()));
            let row = |j| table[at(i, j)] * (1. - u) + table[at(i + 1, j)] * u;
            value += amplitude * (row(j) * (1. - v) + row(j + 1) * v);
            amplitude *= 0.5;
            x *= 2.;
            y *= 2.;
        }
        value / 0.97
    }
}

const STEP: usize = 6;
const COLS: usize = super::WIDTH as usize / STEP + 2;
const ROWS: usize = super::HEIGHT as usize / STEP + 2;

fn heights(seed: u32) -> Vec<f32> {
    let mut random = mulberry(seed ^ 0x9e3779b9);
    let (cx, cy) = (0.79 + 0.09 * random(), 0.38 + 0.24 * random());
    let (sin, cos) = (0.64 + (random() - 0.5) * 0.6).sin_cos();
    let aspect = super::WIDTH as f64 / super::HEIGHT as f64 / 1.9;
    let sample = noise(seed);
    let mut field = Vec::with_capacity(COLS * ROWS);
    for j in 0..ROWS {
        let y = (j * STEP) as f64 / super::HEIGHT as f64;
        for i in 0..COLS {
            let x = (i * STEP) as f64 / super::WIDTH as f64;
            let wx = (sample(x * 2.1 * aspect + 9., y * 2.1) - 0.5) * 0.5;
            let wy = (sample(x * 2.1 * aspect, y * 2.1 + 17.) - 0.5) * 0.5;
            let base = sample((x * aspect + wx) * 3.4, (y + wy) * 3.4 * 0.6) * 0.62;
            let (dx, dy) = ((x - cx) * aspect, (y - cy) * 1.35);
            let (along, across) = (dx * cos + dy * sin, -dx * sin + dy * cos);
            let ridge = (-(along * along / 0.09 + across * across / 0.022)).exp();
            field.push((base + 0.5 * ridge + 0.22 * x) as f32);
        }
    }
    field
}

// Marching squares, edges clockwise from the top of a cell.
fn segments(mask: u8) -> &'static [(usize, usize)] {
    match mask {
        1 | 14 => &[(3, 2)],
        2 | 13 => &[(2, 1)],
        3 | 12 => &[(3, 1)],
        4 | 11 => &[(0, 1)],
        5 => &[(3, 0), (2, 1)],
        6 | 9 => &[(0, 2)],
        7 | 8 => &[(3, 0)],
        10 => &[(0, 1), (3, 2)],
        _ => &[],
    }
}

fn ink(t: f64, x: f32) -> Color {
    if t < 0.66 {
        let gray = (70. + 60. * t).round() as u8;
        let fade = 0.22 + 0.78 * smooth(((f64::from(x) - 380.) / 440.).clamp(0., 1.));
        return Color::from_rgba8(gray - 8, gray + 4, gray + 16, ((0.28 + 0.35 * t) * fade * 255.).round() as u8);
    }
    let u = (t - 0.66) / 0.34;
    let mix = |a: f64, b: f64, c: f64| {
        (if u <= 0.5 { a + (b - a) * 2. * u } else { b + (c - b) * (2. * u - 1.) }).round() as u8
    };
    Color::from_rgba8(
        mix(184., 242., 255.),
        mix(64., 102., 181.),
        mix(26., 43., 71.),
        ((0.55 + 0.4 * u) * 255.).round() as u8,
    )
}

pub(super) fn draw(pixels: &mut Pixmap, seed: u32) {
    pixels.fill(Color::from_rgba8(9, 11, 13, 255));
    let field = heights(seed);
    let low = field.iter().copied().fold(f32::INFINITY, f32::min);
    let high = field.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let mut paint = Paint::default();
    for level in 0..34 {
        let t = level as f64 / 33.;
        let h = low + (high - low) * (0.06 + 0.9 * t) as f32;
        let stroke = Stroke { width: if t < 0.66 { 1.1 } else { 1.7 }, line_cap: LineCap::Round, ..Default::default() };
        for j in 0..ROWS - 1 {
            for i in 0..COLS - 1 {
                let k = j * COLS + i;
                let (a, b, c, d) = (field[k], field[k + 1], field[k + COLS + 1], field[k + COLS]);
                let mask = ((a > h) as u8) << 3 | ((b > h) as u8) << 2 | ((c > h) as u8) << 1 | (d > h) as u8;
                let (x, y) = ((i * STEP) as f32, (j * STEP) as f32);
                let s = STEP as f32;
                let edge = |e| match e {
                    0 => (x + s * (h - a) / (b - a), y),
                    1 => (x + s, y + s * (h - b) / (c - b)),
                    2 => (x + s * (h - d) / (c - d), y + s),
                    _ => (x, y + s * (h - a) / (d - a)),
                };
                for &(from, to) in segments(mask) {
                    let (x1, y1) = edge(from);
                    let (x2, y2) = edge(to);
                    let mut path = PathBuilder::new();
                    path.move_to(x1, y1);
                    path.line_to(x2, y2);
                    paint.set_color(ink(t, x1));
                    if let Some(path) = path.finish() {
                        pixels.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
                    }
                }
            }
        }
    }
    let mut grain = mulberry(7);
    for pixel in pixels.data_mut().as_chunks_mut::<4>().0 {
        let add = if grain() < 0.5 { 0 } else { 9 };
        for channel in &mut pixel[..3] {
            *channel = ((u16::from(*channel) * 246 + 127) / 255) as u8 + add;
        }
    }
}

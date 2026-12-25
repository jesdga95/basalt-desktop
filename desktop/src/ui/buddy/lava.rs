//! The hexagons he goes through, and the embers and dust around them: squares on his own pixel grid.
use super::sprites::Brush;
use gpui::Window;
use rand::random;

/// White hot to burnt out.
const LAVA: [u32; 6] = [0xfffbe6ff, 0xffe08aff, 0xffc04dff, 0xff6b1cff, 0xc23a10ff, 0x5a180cff];
const DEPTH: u32 = 0x2a0c08ff;
const DUST: [u32; 3] = [0x9da0abff, 0x777986ff, 0x5a5b67ff];
/// Half the size of an open hexagon, lying flat and seen a little from above, in picture pixels.
const WIDE: f32 = 31.;
pub(super) const DEEP: i32 = 5;

fn between(a: f32, b: f32) -> f32 {
    a + random::<f32>() * (b - a)
}
/// Half the width of a hexagon `wide` by `tall` in the row `y` from its middle.
fn half(y: i32, wide: f32, tall: i32) -> i32 {
    (wide * (1. - 0.5 * y.abs() as f32 / tall.max(1) as f32)).round() as i32
}
/// Half the width of the open hexagon, `y` rows below its middle: he can be seen in there.
pub(super) fn mouth(y: i32) -> i32 {
    half(y, WIDE, DEEP)
}

pub(super) struct Hexagon {
    pub x: i32,
    pub y: i32,
    pub k: i32,
    /// From 0, shut, to 1, open.
    open: f32,
    pub shuts: bool,
    age: f32,
}
impl Hexagon {
    pub fn new(x: i32, y: i32, k: i32) -> Self {
        Self { x, y, k, open: 0., shuts: false, age: 0. }
    }
    pub fn brush(&self) -> Brush {
        Brush { at: (self.x, self.y), k: self.k }
    }
    pub fn paint(&self, window: &mut Window) {
        if self.open <= 0. {
            return;
        }
        let brush = self.brush();
        let mut row = |y: i32, half: i32, color: u32| brush.paint(-half, y, 2 * half + 1, 1, color, window);
        let across = (self.open / 0.45).min(1.);
        let tall = ((self.open - 0.35) / 0.65).max(0.);
        let wide = (WIDE * across * if self.shuts { 1. + 0.12 * (1. - tall) } else { 1. }).round();
        let tall = (DEEP as f32 * tall).round() as i32;
        if tall < 1 {
            return row(0, wide as i32, LAVA[usize::from(!self.shuts)]);
        }
        let turn = (self.age * 9.) as i32 % 4;
        for y in -tall..=tall {
            // the rim, lit at the far side, then a glowing wall, then the dark
            let (rim, wall) = (half(y, wide, tall), half(y, wide - 3., tall - 1));
            row(y, rim, LAVA[if y < 0 { 2 } else { 3 }]);
            if y.abs() == tall {
                continue;
            }
            row(y, rim - 1, LAVA[3]);
            if wall > 0 {
                row(y, wall, LAVA[if 2 * y < -tall { 4 } else { 5 }]);
            }
            let dark = wall - if y > 0 { 4 } else { 5 };
            if dark > 0 && (3 - tall..tall - 1).contains(&y) {
                row(y, dark, DEPTH);
            }
        }
        for y in (1 - tall)..=0 {
            let wall = half(y, wide - 3., tall - 1);
            for i in (0..3).filter(|i| wall > 9 && (y + tall + i * 3 + turn) % 4 == 0) {
                brush.paint(3 - wall + (i * 13 + y * 5 + 40) % (2 * wall - 5), y, 2, 1, LAVA[3], window);
            }
        }
    }
    /// The near rim, in front of him.
    pub fn paint_lip(&self, window: &mut Window) {
        if self.open < 0.6 {
            return;
        }
        let brush = self.brush();
        for y in 0..DEEP {
            let (w, n) = (mouth(y), (mouth(y) - mouth(y + 1) + 1).max(1));
            brush.paint(-w, y, n, 1, LAVA[3], window);
            brush.paint(w - n + 1, y, n, 1, LAVA[3], window);
        }
        brush.paint(-mouth(DEEP), DEEP, 2 * mouth(DEEP) + 1, 1, LAVA[2], window);
    }
}

/// An ember or a grain of dust. Its place is in screen pixels, its speed in picture pixels a second.
struct Spark {
    x: f32,
    y: f32,
    k: i32,
    speed: (f32, f32),
    pull: f32,
    age: f32,
    life: f32,
    dust: bool,
    floor: Option<f32>,
}

#[derive(Default)]
pub(super) struct Lava {
    pub hexagons: Vec<Hexagon>,
    sparks: Vec<Spark>,
}
impl Lava {
    pub fn still(&self) -> bool {
        self.hexagons.is_empty() && self.sparks.is_empty()
    }
    pub fn clear(&mut self) {
        *self = Self::default();
    }
    /// The hexagon in the floor at `x`, `y` opens, or stays open.
    pub fn open(&mut self, x: i32, y: i32, k: i32) {
        match self.hexagons.iter_mut().find(|h| !h.shuts) {
            Some(h) => (h.x, h.y, h.k) = (x, y, k),
            None => self.hexagons.push(Hexagon::new(x, y, k)),
        }
    }
    pub fn shut(&mut self) {
        self.hexagons.iter_mut().for_each(|h| h.shuts = true);
    }
    pub fn step(&mut self, dt: f32) {
        let mut born = vec![];
        for h in &mut self.hexagons {
            h.age += dt;
            h.open = if h.shuts { h.open - dt / 0.05 } else { (h.open + dt / 0.036).min(1.) };
            if h.open > 0.8 && !h.shuts && random::<f32>() < dt * 16. {
                born.push((h.x, h.y, h.k));
            }
        }
        for (x, y, k) in born {
            let speed = (between(-6., 6.), -between(30., 70.));
            let x = x as f32 + between(-20., 20.) * k as f32;
            self.add(x, y as f32, k, speed, between(0.15, 0.3), false, None);
            self.sparks.last_mut().expect("just added").pull = -20.;
        }
        self.hexagons.retain(|h| !h.shuts || h.open > 0.);
        for s in &mut self.sparks {
            let k = s.k as f32;
            s.age += dt;
            s.speed.1 += s.pull * dt;
            s.x += s.speed.0 * k * dt;
            s.y += s.speed.1 * k * dt;
            if let Some(floor) = s.floor.filter(|floor| s.y > floor - k) {
                (s.y, s.speed.1) = (floor - k, 0.);
            }
        }
        self.sparks.retain(|s| s.age < s.life);
    }
    #[allow(clippy::too_many_arguments)]
    fn add(&mut self, x: f32, y: f32, k: i32, speed: (f32, f32), life: f32, dust: bool, floor: Option<f32>) {
        self.sparks.push(Spark { x, y, k, speed, pull: 420., age: 0., life, dust, floor });
    }
    /// Embers out of a hexagon as he comes up.
    pub fn burst(&mut self, x: i32, y: i32, k: i32) {
        for _ in 0..5 {
            let side = between(-1., 1.);
            let speed = (side * 45., -between(0.35, 1.) * 90.);
            self.add(x as f32 + side * 16. * k as f32, y as f32, k, speed, between(0.2, 0.4), false, None);
        }
    }
    /// Dust and embers to both sides as he lands, `force` 0 to 1.
    pub fn thud(&mut self, x: i32, y: i32, k: i32, force: f32) {
        for i in 0..(8. + 20. * force) as usize {
            let side = if i % 2 == 0 { -1. } else { 1. };
            let speed = (side * between(30., 80. + 110. * force), -between(5., 40. + 110. * force));
            let (x, y) = (x as f32 + side * between(9., 18.) * k as f32, (y - k) as f32);
            let life = between(0.15, 0.32 + 0.35 * force);
            self.add(x, y, k, speed, life, i % 5 < 3, Some(y + k as f32));
        }
    }
    pub fn paint_sparks(&self, window: &mut Window) {
        for s in &self.sparks {
            let old = s.age / s.life;
            let color = if s.dust { DUST[((old * 3.) as usize).min(2)] } else { LAVA[((old * 6.) as usize).min(5)] };
            let brush = Brush { at: (s.x.round() as i32, s.y.round() as i32), k: s.k };
            brush.paint(0, 0, 1, 1, color, window);
        }
    }
}

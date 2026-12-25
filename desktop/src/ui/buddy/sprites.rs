//! Salty's frames, drawn by tools/salty/frames.mjs. A frame is kept as rectangles of one colour: painted as plain quads
//! on whole screen pixels it stays sharp at every size, needs no texture and can be cut off anywhere.
use gpui::*;
use serde_json::Value;
use std::collections::HashMap;

/// Where his feet stand on the grid the frames are drawn on.
pub(super) const FEET: (i32, i32) = (51, 78);

/// One rectangle, in picture pixels from his feet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Block {
    pub x: i16,
    pub y: i16,
    pub w: i16,
    pub h: i16,
    pub color: u32,
}

/// An animation: the frames that lead into it, its own, and the ways back to standing every `exit` frames.
pub(super) struct Clip {
    pub fps: f32,
    pub once: bool,
    pub exit: usize,
    /// The first frame of `body` after `enter`.
    pub start: usize,
    pub enter: Vec<usize>,
    pub body: Vec<usize>,
    pub leave: Vec<Vec<usize>>,
}

pub(super) struct Sprites {
    frames: Vec<Box<[Block]>>,
    clips: HashMap<String, Clip>,
    /// For each direction of the eyes: two frames on the way, the look, and the look with the eyes shut.
    looks: Vec<[usize; 4]>,
}

impl Sprites {
    pub fn load() -> Self {
        let table: Value = serde_json::from_slice(include_bytes!("../../../assets/salty/frames.json")).expect("frames");
        let sheet =
            image::load_from_memory(include_bytes!("../../../assets/salty/frames.png")).expect("sheet").to_rgba8();
        let int = |v: &Value| v.as_u64().unwrap_or_default() as usize;
        let ints = |v: &Value| v.as_array().into_iter().flatten().map(int).collect::<Vec<_>>();
        let frames = table["frames"].as_array().into_iter().flatten().map(|f| blocks(&sheet, &ints(f))).collect();
        let clips = table["clips"].as_object().into_iter().flatten().map(|(name, c)| {
            let clip = Clip {
                fps: c["fps"].as_f64().unwrap_or(16.) as f32,
                once: c["once"] == true,
                exit: int(&c["exit"]),
                start: int(&c["start"]),
                enter: ints(&c["enter"]),
                body: ints(&c["body"]),
                leave: c["leave"].as_array().into_iter().flatten().map(ints).collect(),
            };
            (name.clone(), clip)
        });
        let looks = table["looks"].as_array().into_iter().flatten();
        Self {
            clips: clips.collect(),
            looks: looks.map(|l| ints(l).try_into().expect("a look has four frames")).collect(),
            frames,
        }
    }
    pub fn clip(&self, name: &str) -> &Clip {
        &self.clips[name]
    }
    pub fn frame(&self, i: usize) -> &[Block] {
        &self.frames[i]
    }
    /// The frames for eyes turned to `x`, `y`, each -1, 0 or 1; 0, 0 is straight ahead.
    pub fn look(&self, (x, y): (i8, i8)) -> &[usize; 4] {
        &self.looks[((y + 1) * 3 + x + 1) as usize]
    }
}

/// Cuts a frame out of the sheet: runs of one colour, joined with the same run in the row above.
fn blocks(sheet: &image::RgbaImage, frame: &[usize]) -> Box<[Block]> {
    let &[left, top, w, h, x, y] = frame else { panic!("a frame has six numbers") };
    let (x, y) = (x as i32 - FEET.0, y as i32 - FEET.1);
    let mut out: Vec<Block> = vec![];
    let mut above: Vec<usize> = vec![];
    for v in 0..h {
        let (mut row, mut u) = (vec![], 0);
        let at = |u: usize| u32::from_be_bytes(sheet.get_pixel((left + u) as u32, (top + v) as u32).0);
        while u < w {
            let (color, from) = (at(u), u);
            while u < w && at(u) == color {
                u += 1;
            }
            if color & 0xff == 0 {
                continue;
            }
            let run =
                Block { x: (x + from as i32) as i16, y: (y + v as i32) as i16, w: (u - from) as i16, h: 1, color };
            match above.iter().find(|&&i| (out[i].x, out[i].w, out[i].color) == (run.x, run.w, run.color)) {
                Some(&i) => {
                    out[i].h += 1;
                    row.push(i);
                }
                None => {
                    row.push(out.len());
                    out.push(run);
                }
            }
        }
        above = row;
    }
    out.into()
}

/// Paints rectangles of the picture grid. `at` is where (0, 0) lies and `k` how large a picture pixel is, both in
/// screen pixels.
pub(super) struct Brush {
    pub at: (i32, i32),
    pub k: i32,
}
impl Brush {
    pub fn paint(&self, x: i32, y: i32, w: i32, h: i32, color: u32, window: &mut Window) {
        if w <= 0 || h <= 0 {
            return;
        }
        let scale = window.scale_factor();
        let to = |n: i32| px(n as f32 / scale);
        let origin = point(to(self.at.0 + x * self.k), to(self.at.1 + y * self.k));
        window.paint_quad(fill(Bounds::new(origin, size(to(w * self.k), to(h * self.k))), rgba(color)));
    }
}

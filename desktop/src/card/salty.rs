// The pixel Salty on a trading card. The sheet holds a row of FRAMES cells for each pose, in the order below, and under them the
// grounds, the whole card's each. It comes from tools/salty_cards.py of the engine repository. A picture pixel is ART card pixels.
use super::*;
use image::RgbaImage;

pub(super) const ART: u32 = 8;
pub(super) const GROUND: (u32, u32) = (150, 79);
const CELL: u32 = 64;
const FRAMES: usize = 48;
/// Where his cell lies on the ground.
const SALTY: (u32, u32) = (86, 1);

struct Pose {
    name: &'static str,
    flavor: &'static str,
    /// Frames a second on screen.
    fps: u32,
    /// The frame in the image to share, and with reduced motion.
    still: usize,
}

const POSES: [Pose; 6] = [
    Pose { name: "Spark Wave", flavor: "Waves hello, then answers before you finish typing.", fps: 16, still: 0 },
    Pose { name: "Hex Conjurer", flavor: "Conjures a token from every hexagon of basalt.", fps: 16, still: 18 },
    Pose { name: "Deep Focus", flavor: "Breathes in. Reads 16K tokens. Breathes out.", fps: 12, still: 10 },
    Pose {
        name: "Rune Reader",
        flavor: "Reads a whole novel's worth of prompt before your coffee cools.",
        fps: 16,
        still: 6,
    },
    Pose { name: "Orb Juggler", flavor: "Juggles JSON braces without dropping a single one.", fps: 18, still: 5 },
    Pose { name: "Overcharge", flavor: "Every lava crack running at full power.", fps: 24, still: 3 },
];

const ICONS: [&str; 4] = [
    "M4 5h16v11H9l-5 4z",
    "M9 4c-3 0-3 2-3 4s-2 4-2 4 2 2 2 4 0 4 3 4M15 4c3 0 3 2 3 4s2 4 2 4-2 2-2 4 0 4-3 4",
    "M20 4C10 4 6 10 5 19M20 4c0 6-4 10-10 11M5 19l3-3",
    "M13 2 4 14h7l-1 8 9-12h-7z",
];

pub fn next_pose(last: Option<usize>) -> usize {
    match last {
        Some(i) => (i + rand::random_range(1..POSES.len())) % POSES.len(),
        None => rand::random_range(0..POSES.len()),
    }
}

fn sheet() -> &'static RgbaImage {
    static SHEET: LazyLock<RgbaImage> = LazyLock::new(|| {
        let bytes = include_bytes!("../../assets/benchmark/salty-cards.webp");
        image::load_from_memory(bytes).expect("the bundled Salty cards").to_rgba8()
    });
    &SHEET
}

/// A pose on screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Motion {
    pose: usize,
    frame: usize,
}
impl Motion {
    pub fn new(pose: usize) -> Self {
        Self { pose, frame: POSES[pose].still }
    }
    pub fn step(&mut self) {
        self.frame = (self.frame + 1) % FRAMES;
    }
    pub fn delay(&self) -> std::time::Duration {
        std::time::Duration::from_secs(1) / POSES[self.pose].fps
    }
    /// Him as runs of one colour: left, top and width in picture pixels of the card, and 0xRRGGBBAA.
    pub fn runs(&self) -> Vec<(u32, u32, u32, u32)> {
        let (left, top) = (self.frame as u32 * CELL, self.pose as u32 * CELL);
        let mut runs: Vec<(u32, u32, u32, u32)> = vec![];
        for y in 0..CELL {
            let mut last = 0;
            for x in 0..CELL {
                let color = u32::from_be_bytes(sheet().get_pixel(left + x, top + y).0);
                if color & 0xff > 0 {
                    match runs.last_mut() {
                        Some(run) if color == last => run.2 += 1,
                        _ => runs.push((SALTY.0 + x, SALTY.1 + y, 1, color)),
                    }
                }
                last = color;
            }
        }
        runs
    }
}

/// The ground, with him on it if `salty` says how, at `k` whole pixels to a picture pixel: nothing is smoothed.
pub(super) fn ground(pixels: &mut tiny_skia::Pixmap, pose: usize, k: u32, salty: Option<Motion>) {
    let (left, top) = (pose as u32 * GROUND.0, POSES.len() as u32 * CELL);
    let mut art = image::imageops::crop_imm(sheet(), left, top, GROUND.0, GROUND.1).to_image();
    for (x, y, w, color) in salty.iter().flat_map(Motion::runs) {
        (x..x + w).for_each(|x| art.put_pixel(x, y, image::Rgba(color.to_be_bytes())));
    }
    let width = pixels.width();
    for (i, pixel) in (0..).zip(pixels.data_mut().as_chunks_mut::<4>().0) {
        *pixel = art.get_pixel(i % width / k, i / width / k).0;
    }
}

pub(super) fn artwork(data: &Card, index: usize) -> Result<String> {
    let pose = POSES.get(index).context("Unknown Salty pose")?;
    let mut doc = String::from(
        r##"
    <defs>
      <path id="spark" d="M0 -1Q0 0 1 0Q0 0 0 1Q0 0 -1 0Q0 0 0 -1Z"/>
      <linearGradient id="trail">
        <stop stop-color="#FFC566"/><stop offset=".35" stop-color="#F2662B"/>
        <stop offset="1" stop-color="#F2662B" stop-opacity="0"/>
      </linearGradient>
    </defs>"##,
    );
    let name = pose.name.to_uppercase().chars().map(|c| c.to_string()).collect::<Vec<_>>().join("\u{200a}");
    let badge = width(&name, 700, 13)? + 18.;
    let gpu = &data.gpu;
    let model = &data.model;
    let model_size = fit(model, 700, 46, 612.)?;
    let spacing = if width(gpu, 600, 17)? + gpu.chars().count() as f32 * 1.2 <= 612. { 1.2 } else { 0. };
    let gpu_size = fit(gpu, 600, 17, 612.)?;
    let date = &data.date;
    write!(
        doc,
        r##"
        <rect x="{}" y="24" width="{badge}" height="25" rx="6" fill="#090b0d" opacity=".7"/>
        <text x="1167" y="41" text-anchor="end" font-size="13" font-weight="700" fill="#FFF1D6">{name}</text>
        <text x="72" y="84" font-weight="600" font-size="{gpu_size}" letter-spacing="{spacing}" fill="#A7B0B8">{gpu}</text>
        <text x="72" y="138" font-size="{model_size}" font-weight="700" fill="#E9ECEE">{model}</text>
        <text x="72" y="172" font-size="19" fill="#A7B0B8">{date}</text>
        <path d="M86 202.5L684 204 86 205.5Z" fill="url(#trail)"/>
        <use xlink:href="#spark" transform="translate(78 204) scale(9)" fill="#FFE3A3"/>
        <g fill="#FFC566"><circle cx="192" cy="198" r="1.6" opacity=".9"/>
        <circle cx="302" cy="209" r="1.2" opacity=".7"/><circle cx="432" cy="199" r="1.1" opacity=".5"/>
        <circle cx="542" cy="208" r=".9" opacity=".35"/></g>"##,
        1176. - badge
    )?;
    for (i, (_, label)) in ROWS.iter().enumerate() {
        let y = 256 + i * 66;
        let icon = ICONS[i];
        let value = &data.rates[i];
        write!(
            doc,
            r##"<g transform="translate(72 {y})">
            <rect y="-22" width="44" height="44" rx="11" fill="#1E252B"/>
            <path transform="translate(10 -12)" d="{icon}" stroke="#FFB547" fill="none" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>
            <text x="60" y="8" font-size="22" font-weight="600" fill="#E9ECEE">{label}</text>
            <g font-family="Geist Mono" text-anchor="end">
              <text x="612" y="10" font-weight="500" font-size="15" fill="#7E8993">tok/s</text>
              <text x="559" y="10" font-weight="700" font-size="34" fill="#FFF1D6">{value}</text>
            </g>
            <path d="M0 33.5H612" stroke="#2A3138" stroke-dasharray="4 4"/>
        </g>"##
        )?;
    }
    doc.push_str(&mark(72, 560, 32, 31));
    write!(
        doc,
        r##"
        <text x="72" y="534" font-size="16" font-style="italic" fill="#A7B0B8">“{}”</text>
        <text x="116" y="587" font-size="30" font-weight="700" fill="#E9ECEE">Basalt</text>
        <text x="{}" y="587" font-size="13" font-family="Geist Mono" fill="#6B7682">{}</text>
        <text x="1160" y="587" text-anchor="end" font-size="15" font-family="Geist Mono" fill="#E9ECEE">basaltllm.com</text>"##,
        pose.flavor,
        130. + width("Basalt", 700, 30)?,
        data.build
    )?;
    Ok(doc)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pose_is_drawn_in_whole_pixels_and_switches_to_a_different_one() {
        assert_eq!(sheet().dimensions(), (FRAMES as u32 * CELL, POSES.len() as u32 * CELL + GROUND.1));
        let result = serde_json::json!({"model":"qwen4"});
        for (i, pose) in POSES.iter().enumerate() {
            let next = next_pose(Some(i));
            assert!(next < POSES.len());
            assert_ne!(next, i);
            let card = tiny_skia::Pixmap::decode_png(&render(&result, Some(i), 0).unwrap()).unwrap();
            assert_eq!((card.width(), card.height()), (WIDTH, HEIGHT));
            // The image to share has his still frame, every picture pixel a block of ART x ART.
            let still = Motion::new(i);
            assert!(still.runs().len() > 300, "{}", pose.name);
            for (x, y, w, color) in still.runs() {
                for (dx, dy) in [(0, 0), (w * ART - 1, ART - 1)] {
                    let p = card.pixel(x * ART + dx, y * ART + dy).unwrap().demultiply();
                    let found = u32::from_be_bytes([p.red(), p.green(), p.blue(), p.alpha()]);
                    assert_eq!(found, color, "{} at {x}, {y}", pose.name);
                }
            }
            assert_eq!(screen(&result, i, 5).unwrap().dimensions(), (750, 394));
            let mut moving = still;
            (0..FRAMES).for_each(|_| moving.step());
            assert_eq!(moving, still);
        }
    }
}

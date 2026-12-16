use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};

struct Pose {
    name: &'static str,
    art: &'static [u8],
    bounds: [u16; 4],
    flavor: &'static str,
    seed: u32,
}

const POSES: [Pose; 6] = [
    Pose {
        name: "Spark Wave",
        art: include_bytes!("../../assets/benchmark/salty-card-wave.webp"),
        bounds: [12, 25, 389, 392],
        flavor: "Waves hello, then answers before you finish typing.",
        seed: 26971,
    },
    Pose {
        name: "Hex Conjurer",
        art: include_bytes!("../../assets/benchmark/salty-card-hex.webp"),
        bounds: [24, 81, 369, 341],
        flavor: "Conjures a token from every hexagon of basalt.",
        seed: 25994,
    },
    Pose {
        name: "Deep Focus",
        art: include_bytes!("../../assets/benchmark/salty-card-focus.webp"),
        bounds: [54, 67, 313, 362],
        flavor: "Breathes in. Reads 16K tokens. Breathes out.",
        seed: 27948,
    },
    Pose {
        name: "Rune Reader",
        art: include_bytes!("../../assets/benchmark/salty-card-rune.webp"),
        bounds: [21, 64, 352, 408],
        flavor: "Reads a whole novel's worth of prompt before your coffee cools.",
        seed: 26971,
    },
    Pose {
        name: "Orb Juggler",
        art: include_bytes!("../../assets/benchmark/salty-card-orbs.webp"),
        bounds: [13, 74, 373, 349],
        flavor: "Juggles JSON braces without dropping a single one.",
        seed: 26971,
    },
    Pose {
        name: "Overcharge",
        art: include_bytes!("../../assets/benchmark/salty-card-overcharge.webp"),
        bounds: [44, 0, 326, 477],
        flavor: "Every lava crack running at full power.",
        seed: 32833,
    },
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

fn background(pose: &Pose) -> Result<String> {
    let mut doc = String::from(
        r##"
    <defs>
      <radialGradient id="glow" gradientUnits="userSpaceOnUse" cx="970" cy="285" r="640">
        <stop stop-color="#F2662B" stop-opacity=".95"/>
        <stop offset=".22" stop-color="#B8401A" stop-opacity=".75"/>
        <stop offset=".5" stop-color="#3A1A10" stop-opacity=".55"/>
        <stop offset="1" stop-color="#12161A" stop-opacity="0"/>
      </radialGradient>
      <radialGradient id="rays" gradientUnits="userSpaceOnUse" cx="970" cy="285" r="700">
        <stop stop-color="#FFF1D6" stop-opacity=".1"/>
        <stop offset="1" stop-color="#FFF1D6" stop-opacity="0"/>
      </radialGradient>
      <path id="spark" d="M0 -1Q0 0 1 0Q0 0 0 1Q0 0 -1 0Q0 0 0 -1Z"/>
      <linearGradient id="trail">
        <stop stop-color="#FFC566"/><stop offset=".35" stop-color="#F2662B"/>
        <stop offset="1" stop-color="#F2662B" stop-opacity="0"/>
      </linearGradient>
    </defs>
    <rect width="1200" height="630" fill="#12161A"/>
    <rect width="1200" height="630" fill="url(#glow)"/>"##,
    );
    for angle in (0..360).step_by(15) {
        write!(doc, r##"<path transform="rotate({angle} 970 285)" d="M970 285h1400l-5 122Z" fill="url(#rays)"/>"##)?;
    }
    let mut random = terrain::mulberry(pose.seed);
    for _ in 0..26 {
        let (x, y) = (20. + random() * 1160., 20. + random() * 590.);
        let near = (1. - (x - 970.).hypot(y - 285.) / 700.).max(0.);
        if random() < 0.4 && x > 700. {
            let size = 4. + random() * 6.;
            write!(
                doc,
                r##"<use xlink:href="#spark" transform="translate({x} {y}) scale({size})" fill="#FFC566" opacity="{}"/>"##,
                0.22 + 0.45 * near
            )?;
        } else {
            let size = 1. + random() * 1.8;
            write!(doc, r##"<circle cx="{x}" cy="{y}" r="{size}" fill="#FFB547" opacity="{}"/>"##, 0.2 + 0.4 * near)?;
        }
    }
    let [x, y, w, h] = pose.bounds;
    write!(
        doc,
        r##"<image transform="translate(736.55 1.95) scale(1.15)" x="{x}" y="{y}" width="{w}" height="{h}"
        preserveAspectRatio="none" xlink:href="data:image/webp;base64,{}"/>"##,
        STANDARD.encode(pose.art)
    )?;
    Ok(doc)
}

pub(super) fn artwork(data: &Card, index: usize) -> Result<String> {
    let pose = POSES.get(index).context("Unknown Salty pose")?;
    let mut doc = background(pose)?;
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
    fn every_pose_renders_artwork_and_switches_to_a_different_pose() {
        for (i, pose) in POSES.iter().enumerate() {
            let next = next_pose(Some(i));
            assert!(next < POSES.len());
            assert_ne!(next, i);
            let png = render(&serde_json::json!({"model":"qwen4"}), Some(i), 0).unwrap();
            let card = tiny_skia::Pixmap::decode_png(&png).unwrap();
            assert_eq!((card.width(), card.height()), (1200, 630));
            // The ember backdrop alone has no bright white pixels in this region.
            let highlights = card
                .pixels()
                .as_chunks::<1200>()
                .0
                .iter()
                .skip(60)
                .take(480)
                .flat_map(|row| &row[720..])
                .filter(|pixel| pixel.blue() > 180)
                .count();
            assert!(highlights > 100, "missing artwork for {}", pose.name);
        }
    }
}

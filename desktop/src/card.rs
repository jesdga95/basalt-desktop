// Render once off the UI thread. Copy and save share the resulting PNG. Salty's card has a second rendering for the screen, in its
// own pixels, over which he moves.
mod salty;
mod terrain;

use crate::state::text;
use anyhow::{Context, Result};
use resvg::{tiny_skia, usvg};
use serde_json::Value;
use std::{fmt::Write, sync::LazyLock};

pub use salty::{Motion, next_pose};
pub const WIDTH: u32 = 1200;
pub const HEIGHT: u32 = 630;
const ROWS: [(&str, &str); 4] =
    [("conv", "Conversation"), ("struct", "Structured JSON"), ("prose", "Prose"), ("prefill", "Prefill (16K)")];

pub fn rate(value: f64, prefill: bool) -> String {
    use crate::fit::grouped;
    if prefill {
        return grouped(value);
    }
    let tenths = (value * 10.).round() as u64;
    format!("{}.{}", grouped((tenths / 10) as f64), tenths % 10)
}

// Only bundled artwork is loaded. Values from the server are always text nodes.
fn escape(value: &str, limit: usize) -> String {
    value
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '\u{fffe}' | '\u{ffff}'))
        .take(limit)
        .collect::<String>()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn tree(content: &str) -> Result<usvg::Tree> {
    static FONTS: LazyLock<usvg::FontdbResolver> = LazyLock::new(|| {
        usvg::FontdbResolver::new(|| {
            let mut db = usvg::fontdb::Database::new();
            db.load_font_data(include_bytes!("../assets/geist.ttf").to_vec());
            db.load_font_data(include_bytes!("../assets/geist-mono.ttf").to_vec());
            db.set_sans_serif_family("Geist");
            db.set_monospace_family("Geist Mono");
            db
        })
    });
    let resolvers = usvg::Resolvers {
        font: &*FONTS,
        image_href: usvg::ImageHrefResolver { resolve_string: Box::new(|_, _, _| None), ..Default::default() },
    };
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"
        width="{WIDTH}" height="{HEIGHT}" font-family="Geist" xml:space="preserve">{content}</svg>"#
    );
    Ok(usvg::Tree::from_str(&svg, &usvg::Options::default(), &resolvers)?)
}

fn width(label: &str, weight: u32, size: u32) -> Result<f32> {
    let svg = format!(r#"<text font-size="{size}" font-weight="{weight}">{label}</text>"#);
    Ok(tree(&svg)?.root().bounding_box().map_or(0., |bounds| bounds.width()))
}

fn fit(label: &str, weight: u32, size: u32, available: f32) -> Result<f32> {
    let measured = width(label, weight, size)?;
    Ok(size as f32 * (available / measured.max(available)))
}

fn mark(x: u32, y: u32, w: u32, h: u32) -> String {
    include_str!("../assets/benchmark/mark.svg").replacen(
        "<svg ",
        &format!(r#"<svg x="{x}" y="{y}" width="{w}" height="{h}" "#),
        1,
    )
}

struct Card {
    model: String,
    gpu: String,
    build: String,
    date: String,
    rates: [String; 4],
}

impl Card {
    fn new(result: &Value) -> Self {
        let date = result["at"]
            .as_i64()
            .and_then(chrono::DateTime::from_timestamp_millis)
            .map(|at| at.with_timezone(&chrono::Local).format("%-d %b %Y").to_string().replace(" Sep ", " Sept "))
            .unwrap_or_default();
        Self {
            model: escape(text(&result["model"]), 256),
            gpu: escape(text(&result["gpu"]), 256),
            build: escape(text(&result["build"]), 72),
            date,
            rates: ROWS.map(|(key, _)| {
                result["rows"][key]["tps"].as_f64().map(|v| rate(v, key == "prefill")).unwrap_or_else(|| "-".into())
            }),
        }
    }

    fn standard(&self) -> Result<String> {
        let model = &self.model;
        let gpu = &self.gpu;
        let model_size = fit(model, 500, 36, 1056.)?;
        let gpu_size = fit(gpu, 500, 22, 1056.)?;
        let mut doc = mark(72, 63, 65, 62);
        write!(
            doc,
            r##"<text x="164" y="118" font-weight="700" font-size="66" fill="#E9ECEE">Basalt</text>
            <text x="72" y="196" font-weight="500" font-size="{model_size}" fill="#E9ECEE">{model}</text>
            <text x="72" y="232" font-weight="500" font-size="{gpu_size}" fill="#A7B0B8">{gpu}</text>"##
        )?;
        for (i, (_, label)) in ROWS.iter().enumerate() {
            let y = 318 + i * 56;
            let value = &self.rates[i];
            write!(
                doc,
                r##"<g font-size="24" font-weight="500">
                <text x="72" y="{y}" fill="#A7B0B8">{label}</text>
                <text x="462" y="{y}" font-family="Geist Mono" text-anchor="end" fill="#E9ECEE">{value}</text>
                <text x="476" y="{y}" font-family="Geist Mono" font-weight="400" fill="#7E8993">tok/s</text></g>"##
            )?;
        }
        let footer =
            if self.build.is_empty() { self.date.clone() } else { format!("{}  ·  {}", self.date, self.build) };
        write!(
            doc,
            r##"<path d="M72 560.5H1128" stroke="#2E3842" opacity=".9"/>
            <g font-size="16" font-family="Geist Mono" fill="#7E8993"><text x="72" y="592">{footer}</text>
            <text x="1128" y="592" text-anchor="end">basaltllm.com</text></g>"##
        )?;
        Ok(doc)
    }
}

pub fn render(result: &Value, pose: Option<usize>, seed: u32) -> Result<Vec<u8>> {
    let data = Card::new(result);
    let mut pixels = tiny_skia::Pixmap::new(WIDTH, HEIGHT).context("Cannot allocate the benchmark card")?;
    let art = match pose {
        Some(index) => {
            salty::ground(&mut pixels, index, salty::ART, Some(Motion::new(index)));
            salty::artwork(&data, index)?
        }
        None => {
            terrain::draw(&mut pixels, seed);
            data.standard()?
        }
    };
    resvg::render(&tree(&art)?, tiny_skia::Transform::identity(), &mut pixels.as_mut());
    Ok(pixels.encode_png()?)
}

/// How many screen pixels a picture pixel gets on a card about `width` screen pixels wide.
pub fn zoom(width: f32) -> u32 {
    ((width / salty::GROUND.0 as f32 + 0.15) as u32).max(1)
}
/// The card's size on screen at that zoom.
pub fn screen_size(zoom: u32) -> (u32, u32) {
    (salty::GROUND.0 * zoom, (HEIGHT * zoom).div_ceil(salty::ART))
}

/// The card on screen without Salty, who moves over it.
pub fn screen(result: &Value, pose: usize, zoom: u32) -> Result<image::RgbaImage> {
    let (width, height) = screen_size(zoom);
    let mut pixels = tiny_skia::Pixmap::new(width, height).context("Cannot allocate the benchmark card")?;
    salty::ground(&mut pixels, pose, zoom, None);
    let scale = zoom as f32 / salty::ART as f32;
    let art = salty::artwork(&Card::new(result), pose)?;
    resvg::render(&tree(&art)?, tiny_skia::Transform::from_scale(scale, scale), &mut pixels.as_mut());
    image::RgbaImage::from_raw(width, height, pixels.take()).context("The benchmark card has the wrong size")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn card_fields_stay_text_and_rates_keep_their_units() {
        let card = Card::new(&serde_json::json!({"model":"</text><image/>","gpu":"A&B","build":"<v0.8.0>",
            "rows":{"conv":{"tps":133.4},"struct":{"tps":344.9},"prose":{"tps":63.6},"prefill":{"tps":2417}}}));
        for doc in [card.standard().unwrap(), salty::artwork(&card, 0).unwrap()] {
            assert!(doc.contains("&lt;/text&gt;&lt;image/&gt;"));
            assert!(doc.contains("A&amp;B"));
            assert!(doc.contains("&lt;v0.8.0&gt;"));
            assert_eq!(doc.matches("tok/s").count(), 4);
            for value in ["133.4", "344.9", "63.6", "2,417"] {
                assert!(doc.contains(value));
            }
            tree(&doc).unwrap();
        }
    }
}

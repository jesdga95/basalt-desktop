//! Looking at an image of the folder: decoded, scaled down to a size a model reads well, and encoded as a data URL for
//! the vision input. PNG, JPEG, GIF (the first frame) and WebP are read as they are; SVG is drawn first. The engine's
//! vision path takes none of SVG, so a drawing goes to it as a PNG.
//!
//! An image attached to a question goes through `attachable`: the engine reads only JPEG, PNG, BMP and GIF, so any
//! other kind is converted at its own pixel size, and the kind is told by the bytes.
use std::io::Cursor;
use std::path::Path;
use std::sync::LazyLock;

use basalt_common::attach::IMAGE_MAX;
use base64::Engine;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};
use resvg::usvg;
use serde::Serialize;

use super::fs;

/// The longest side an image is sent at; larger ones are scaled down to it.
pub const MAX_SIDE: u32 = 1568;
const JPEG_QUALITY: u8 = 85;
const KINDS: &str = "png, jpg, gif, webp and svg";
/// The most pixels an image may have to be decoded: a small file can declare a picture of many gigabytes.
pub const MAX_PIXELS: u64 = 64 << 20;
const WORKS: &str = "PNG, JPEG, GIF, BMP, WebP, SVG, ICO and TIFF";

#[derive(Serialize, Debug, PartialEq)]
pub struct Viewed {
    pub path: String,
    pub width: u32,
    pub height: u32,
    /// The size before scaling, when it was scaled.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<(u32, u32)>,
    /// The picture as the model gets it, and the chat shows it: a data URL.
    pub image: String,
}

fn scaled(img: DynamicImage) -> (DynamicImage, Option<(u32, u32)>) {
    let (w, h) = (img.width(), img.height());
    if w.max(h) <= MAX_SIDE {
        return (img, None);
    }
    (img.resize(MAX_SIDE, MAX_SIDE, image::imageops::FilterType::Lanczos3), Some((w, h)))
}

fn raster(bytes: &[u8], rel: &str) -> Result<(DynamicImage, ImageFormat), String> {
    let reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format().map_err(|e| format!("{rel}: {e}"))?;
    let format = reader.format().ok_or_else(|| format!("{rel} is not an image I can read ({KINDS})"))?;
    let mut dec = reader.into_decoder().map_err(|e| format!("{rel} is not a readable image: {e}"))?;
    let (w, h) = dec.dimensions();
    if w as u64 * h as u64 > MAX_PIXELS {
        return Err(format!(
            "{rel} has {w} by {h} pixels, more than the {} million this reads",
            MAX_PIXELS / 1_000_000
        ));
    }
    let turn = dec.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(dec).map_err(|e| format!("{rel} is not a readable image: {e}"))?;
    img.apply_orientation(turn);
    Ok((img, format))
}

/// An SVG drawn at the size it declares (its longest side capped at MAX_SIDE) on a transparent ground.
fn draw_svg(bytes: &[u8], rel: &str) -> Result<DynamicImage, String> {
    static FONTS: LazyLock<usvg::FontdbResolver> =
        LazyLock::new(|| usvg::FontdbResolver::new(basalt_common::fonts::load));
    let mut resolvers = usvg::Resolvers { font: &*FONTS, ..Default::default() };
    // a drawing may not pull in files by path: that would reach outside the folder
    resolvers.image_href.resolve_string = Box::new(|_, _, _| None);
    // nor bring a picture of its own: a small one can declare many gigabytes. Emoji are pictures of the font
    resolvers.image_href.resolve_data = Box::new(|_, _, _, _| None);
    let tree = usvg::Tree::from_data(bytes, &usvg::Options::default(), &resolvers)
        .map_err(|e| format!("{rel} is not a readable SVG: {e}"))?;
    let size = tree.size();
    let k = (MAX_SIDE as f32 / size.width().max(size.height())).min(1.0);
    let (w, h) = (((size.width() * k).round() as u32).max(1), ((size.height() * k).round() as u32).max(1));
    let mut pix = resvg::tiny_skia::Pixmap::new(w, h).ok_or_else(|| format!("{rel}: the drawing has no size"))?;
    resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(k, k), &mut pix.as_mut());
    // Pixmap holds premultiplied RGBA; the image wants straight alpha
    let rgba: Vec<u8> = pix
        .pixels()
        .iter()
        .flat_map(|p| {
            let c = p.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect();
    image::RgbaImage::from_raw(w, h, rgba).map(DynamicImage::ImageRgba8).ok_or_else(|| format!("{rel}: drawing failed"))
}

/// An image as attached to a question: its type and bytes.
#[derive(Debug, PartialEq)]
pub struct Attached {
    pub mime: &'static str,
    pub bytes: Vec<u8>,
}

fn unreadable(name: &str) -> String {
    format!("{name} is not an image that can be sent: {WORKS} images work.")
}

/// SVG has no signature: it is a document whose root element is `svg`, after an optional byte order mark, white space,
/// an XML declaration, comments and a doctype. Text that only mentions or embeds an svg element is not one.
fn looks_like_svg(bytes: &[u8]) -> bool {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(1 << 16)]);
    let mut rest = head.trim_start_matches('\u{feff}').trim_start();
    loop {
        let skip = if rest.starts_with("<?") {
            rest.find("?>").map(|i| i + 2)
        } else if rest.starts_with("<!--") {
            rest.find("-->").map(|i| i + 3)
        } else if rest.get(..9).is_some_and(|t| t.eq_ignore_ascii_case("<!doctype")) {
            // a doctype may hold an internal subset in brackets, with `>` inside
            let open = rest.find('[');
            let close = rest.find('>');
            match (open, close) {
                (Some(o), Some(c)) if o < c => rest.find("]").and_then(|i| rest[i..].find('>').map(|j| i + j + 1)),
                (_, c) => c.map(|c| c + 1),
            }
        } else {
            None
        };
        match skip {
            Some(n) => rest = rest[n..].trim_start(),
            None => break,
        }
    }
    rest.strip_prefix("<svg").is_some_and(|r| r.starts_with(|c: char| c.is_whitespace() || c == '>' || c == '/'))
}

/// A converted picture as PNG (straight, so transparency stays), or as JPEG when it has none and PNG is too big.
fn encode(img: DynamicImage, name: &str) -> Result<Attached, String> {
    let rgba = img.to_rgba8();
    let alpha = rgba.pixels().any(|p| p.0[3] < 255);
    let mut out = Cursor::new(Vec::new());
    let png = if alpha { DynamicImage::ImageRgba8(rgba) } else { DynamicImage::ImageRgb8(img.to_rgb8()) };
    png.write_to(&mut out, ImageFormat::Png).map_err(|e| format!("{name}: {e}"))?;
    let mut bytes = out.into_inner();
    let mut mime = "image/png";
    if bytes.len() as u64 > IMAGE_MAX && !alpha {
        let mut out = Cursor::new(Vec::new());
        png.write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, JPEG_QUALITY))
            .map_err(|e| format!("{name}: {e}"))?;
        bytes = out.into_inner();
        mime = "image/jpeg";
    }
    if bytes.len() as u64 > IMAGE_MAX {
        return Err(format!("{name} is over {} MB once converted: attach a smaller image.", IMAGE_MAX >> 20));
    }
    Ok(Attached { mime, bytes })
}

/// The image to send for the file `bytes` named `name`, told by the bytes and not by the name. JPEG, PNG, BMP and GIF,
/// which the engine reads, go as they are; WebP, ICO, TIFF and SVG are converted at their own pixel size (an SVG is
/// drawn), and anything else the engine cannot read is refused. A file that is no image is `None` unless `claimed`,
/// the person's word that it is one, in which case it is refused as broken.
pub fn attachable(name: &str, bytes: &[u8], claimed: bool) -> Result<Option<Attached>, String> {
    // the same refusal for a file named as an image, and no word about it for any other: that is a file as before
    let no = || if claimed { Err(unreadable(name)) } else { Ok(None) };
    let guessed =
        ImageReader::new(Cursor::new(bytes)).with_guessed_format().map_err(|e| format!("{name}: {e}"))?.format();
    let mime = match guessed {
        Some(ImageFormat::Png) => "image/png",
        Some(ImageFormat::Jpeg) => "image/jpeg",
        Some(ImageFormat::Gif) => "image/gif",
        Some(ImageFormat::Bmp) => "image/bmp",
        Some(ImageFormat::WebP | ImageFormat::Ico | ImageFormat::Tiff) => "",
        Some(_) => return no(),
        None if looks_like_svg(bytes) => {
            return match draw_svg(bytes, name).and_then(|img| encode(img, name)) {
                Ok(a) => Ok(Some(a)),
                Err(_) => no(),
            }
        }
        None => return no(),
    };
    let reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format().map_err(|e| format!("{name}: {e}"))?;
    let Ok(dec) = reader.into_decoder() else { return no() };
    let (w, h) = dec.dimensions();
    if w as u64 * h as u64 > MAX_PIXELS {
        return Err(format!(
            "{name} has too many pixels ({w} by {h}): images up to {} million pixels can be attached.",
            MAX_PIXELS >> 20
        ));
    }
    let Ok((img, _)) = raster(bytes, name) else { return no() };
    if mime.is_empty() {
        return encode(img, name).map(Some);
    }
    Ok(Some(Attached { mime, bytes: bytes.to_vec() }))
}

/// The image at `rel` in `root`, ready to send. Refuses other kinds of file with the kinds it does read.
pub fn view(root: &Path, rel: &str) -> Result<Viewed, String> {
    let path = fs::resolve(root, rel)?;
    let mime = fs::image_type(rel)
        .filter(|m| matches!(*m, "image/png" | "image/jpeg" | "image/gif" | "image/webp" | "image/svg+xml"));
    if mime.is_none() {
        return Err(format!("{rel} is not an image I can look at ({KINDS})"));
    }
    let meta = std::fs::metadata(&path).map_err(|e| format!("{rel}: {e}"))?;
    if meta.is_dir() {
        return Err(format!("{rel} is a folder"));
    }
    if meta.len() > fs::PREVIEW_MAX {
        return Err(format!("{rel} is {} MB, too big to look at", meta.len() >> 20));
    }
    let bytes = std::fs::read(&path).map_err(|e| format!("{rel}: {e}"))?;
    let (img, jpeg, from) = if mime == Some("image/svg+xml") {
        (draw_svg(&bytes, rel)?, false, None)
    } else {
        let (img, format) = raster(&bytes, rel)?;
        let (img, from) = scaled(img);
        (img, format == ImageFormat::Jpeg, from)
    };
    let mut out = Cursor::new(Vec::new());
    let (mime, enc) = if jpeg {
        (
            "image/jpeg",
            DynamicImage::ImageRgb8(img.to_rgb8())
                .write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, JPEG_QUALITY)),
        )
    } else {
        ("image/png", img.write_to(&mut out, ImageFormat::Png))
    };
    enc.map_err(|e| format!("{rel}: {e}"))?;
    let url = format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(out.into_inner()));
    Ok(Viewed { path: rel.to_string(), width: img.width(), height: img.height(), from, image: url })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::RgbaImage;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(w, h, image::Rgba([200, 30, 30, 255]))
            .write_to(&mut out, ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    fn size_of(url: &str) -> (u32, u32) {
        let data = base64::engine::general_purpose::STANDARD.decode(url.split_once(',').unwrap().1).unwrap();
        let i = image::load_from_memory(&data).unwrap();
        (i.width(), i.height())
    }

    fn encoded(img: DynamicImage, format: ImageFormat) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, format).unwrap();
        out.into_inner()
    }

    fn noise(w: u32, h: u32) -> DynamicImage {
        let mut x = 12345u32;
        DynamicImage::ImageRgb8(image::RgbImage::from_fn(w, h, |_, _| {
            x = x.wrapping_mul(1664525).wrapping_add(1013904223);
            image::Rgb([(x >> 8) as u8, (x >> 16) as u8, (x >> 24) as u8])
        }))
    }

    #[test]
    fn what_the_engine_reads_is_attached_byte_for_byte_and_the_rest_is_converted_by_its_bytes() {
        let big = image::RgbaImage::from_pixel(3136, 1000, image::Rgba([9, 8, 7, 255]));
        let jpeg = encoded(noise(64, 48), ImageFormat::Jpeg);
        let png = encoded(DynamicImage::ImageRgba8(big), ImageFormat::Png);
        for (bytes, mime) in [(&jpeg, "image/jpeg"), (&png, "image/png")] {
            // whatever the name says, the bytes are what counts, and they stay as they are, at full size
            let a = attachable("pic.webp", bytes, true).unwrap().unwrap();
            assert_eq!((a.mime, &a.bytes), (mime, bytes));
        }
        let bmp = encoded(noise(8, 8), ImageFormat::Bmp);
        assert_eq!(attachable("x.txt", &bmp, false).unwrap().unwrap().bytes, bmp);
        let gif = encoded(noise(8, 8), ImageFormat::Gif);
        assert_eq!(attachable("x", &gif, false).unwrap().unwrap().mime, "image/gif");

        // a WebP with the name of a PNG, a TIFF and an ICO come out as PNG at their own size
        let webp = encoded(
            DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(3136, 1000, image::Rgba([1, 2, 3, 255]))),
            ImageFormat::WebP,
        );
        let tiff = encoded(noise(40, 30), ImageFormat::Tiff);
        let ico = encoded(DynamicImage::ImageRgba8(noise(32, 32).to_rgba8()), ImageFormat::Ico);
        for (bytes, size) in [(webp, (3136, 1000)), (tiff, (40, 30)), (ico, (32, 32))] {
            let a = attachable("shot.png", &bytes, true).unwrap_or_else(|e| panic!("{size:?}: {e}")).unwrap();
            assert_eq!(a.mime, "image/png");
            let got = image::load_from_memory(&a.bytes).unwrap();
            assert_eq!((got.width(), got.height()), size);
        }
    }

    #[test]
    fn a_converted_image_keeps_its_transparency() {
        let mut img = image::RgbaImage::from_pixel(4, 2, image::Rgba([200, 0, 0, 255]));
        img.put_pixel(0, 0, image::Rgba([0, 200, 0, 0]));
        let webp = encoded(DynamicImage::ImageRgba8(img), ImageFormat::WebP);
        let a = attachable("t.webp", &webp, true).unwrap().unwrap();
        let got = image::load_from_memory(&a.bytes).unwrap().to_rgba8();
        assert_eq!(got.get_pixel(0, 0).0[3], 0);
        assert_eq!(got.get_pixel(1, 0).0, [200, 0, 0, 255]);
    }

    #[test]
    fn an_svg_is_drawn_for_attaching_and_a_picture_too_big_as_png_goes_as_jpeg() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="300" height="100"><rect width="300" height="100" fill="#c00"/></svg>"##;
        let a = attachable("a.dat", svg, false).unwrap().unwrap();
        assert_eq!(a.mime, "image/png");
        assert_eq!(image::load_from_memory(&a.bytes).unwrap().width(), 300);
        // noise does not compress: as PNG it is over the limit, as JPEG it is not
        let tiff = encoded(noise(2000, 2000), ImageFormat::Tiff);
        let a = attachable("photo.tif", &tiff, true).unwrap().unwrap();
        assert_eq!(a.mime, "image/jpeg");
        assert!(a.bytes.len() as u64 <= IMAGE_MAX);
        assert_eq!(image::load_from_memory(&a.bytes).unwrap().width(), 2000);
    }

    #[test]
    fn the_words_of_a_drawing_are_drawn() {
        for family in ["Georgia, serif", "sans-serif", "monospace", "No Such Font"] {
            let svg = format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="60" font-family="{family}"><text x="10" y="40" font-size="30" fill="#c00">Label</text></svg>"##
            );
            let img = draw_svg(svg.as_bytes(), "chart.svg").unwrap().to_rgba8();
            let painted = img.pixels().filter(|p| p.0 == [204, 0, 0, 255]).count();
            assert!(painted > 50, "{family}: {painted} pixels");
        }
    }

    /// The emoji fonts of macOS and most Linux systems hold pictures and not outlines.
    #[cfg(target_os = "macos")]
    #[test]
    fn an_emoji_in_a_drawing_is_drawn_and_a_picture_inside_it_is_not() {
        let png = base64::engine::general_purpose::STANDARD.encode(encoded(noise(8, 8), ImageFormat::Png));
        let drawn = |inside: &str| {
            let svg = format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="80" height="60">{inside}</svg>"##
            );
            let img = draw_svg(svg.as_bytes(), "chart.svg").unwrap().to_rgba8();
            img.pixels().filter(|p| p.0[3] > 0).count()
        };
        assert!(drawn(r#"<text x="10" y="45" font-size="40">🍎</text>"#) > 300);
        assert_eq!(drawn(&format!(r#"<image width="8" height="8" xlink:href="data:image/png;base64,{png}"/>"#)), 0);
    }

    #[test]
    fn what_cannot_be_converted_or_read_is_refused_in_a_sentence_and_text_is_left_alone() {
        let avif = b"\0\0\0\x1cftypavif\0\0\0\0avifmif1miaf".to_vec();
        let wanted =
            "x.avif is not an image that can be sent: PNG, JPEG, GIF, BMP, WebP, SVG, ICO and TIFF images work.";
        assert_eq!(attachable("x.avif", &avif, true).unwrap_err(), wanted);
        let mut broken = encoded(noise(50, 50), ImageFormat::WebP);
        broken.truncate(broken.len() / 2);
        assert_eq!(attachable("x.avif", &broken, true).unwrap_err(), wanted);
        assert!(attachable("x.png", b"not a png", true).is_err());
        assert!(attachable("x.svg", b"<svg", true).is_err());
        assert_eq!(attachable("notes.txt", b"hello", false), Ok(None));
        // a decompression bomb: a few bytes that declare far more pixels than are read
        let mut bomb = encoded(noise(8, 8), ImageFormat::Png);
        let at = bomb.windows(4).position(|w| w == b"IHDR").unwrap() + 4;
        bomb[at..at + 8].copy_from_slice(&[0, 0, 0x40, 0, 0, 0, 0x40, 0]);
        assert!(attachable("bomb.png", &bomb, true).is_err());
    }

    #[test]
    fn text_is_not_taken_for_an_image_by_a_word_or_two_letters_in_it() {
        let svg =
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9"><rect width="9" height="9"/></svg>"##;
        for (name, text) in [
            ("index.html", format!("<!doctype html>\n<html><body>{svg}</body></html>")),
            ("App.tsx", format!("export const A = () => (\n  {svg}\n);")),
            ("README.md", format!("# Logo\n\n{svg}\n")),
            ("notes.txt", "BMW service notes: oil at 10000 km".into()),
            ("incidents.txt", "P1 incidents this week: none".into()),
        ] {
            assert_eq!(attachable(name, text.as_bytes(), false), Ok(None), "{name}");
        }
        // named as an image, the same bytes are refused
        assert!(attachable("notes.png", b"BMW service notes", true).is_err());
        // a text file that is a broken kind of image is text as well
        assert_eq!(attachable("a.txt", &encoded(noise(9, 9), ImageFormat::WebP)[..30], false), Ok(None));
    }

    #[test]
    fn text_in_any_script_and_very_short_text_is_left_alone() {
        let mut texts = vec![
            "Привет мир",
            "Привет, мир! Как дела?",
            "¡Qué día más bonito, señor!",
            "你好，世界，这是一个文本文件",
            "🎉🎉🎉 party 🎉",
            "<!é<!é<!é",
            "<?é<?é<?é",
        ];
        let short: Vec<String> = (0..=10).map(|n| "é".repeat(n / 2) + &"a".repeat(n % 2)).collect();
        texts.extend(short.iter().map(|s| s.as_str()));
        for t in texts {
            assert_eq!(attachable("t.txt", t.as_bytes(), false), Ok(None), "{t}");
            assert!(attachable("t.png", t.as_bytes(), true).is_err(), "{t}");
        }
        // a document that starts with a doctype-like text cut inside a letter
        assert_eq!(attachable("t.txt", "<!doctyp".as_bytes(), false), Ok(None));
    }

    #[test]
    fn an_svg_is_a_file_whose_root_is_svg_after_its_prologue() {
        let body =
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="30" height="10"><rect width="30" height="10"/></svg>"##;
        let doc = format!(
            "\u{feff}<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!-- made by hand <svg> -->\n<!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.1//EN\" \"x.dtd\" [ <!ENTITY a \"b\"> ]>\n{body}"
        );
        let plain = format!("\n  <!-- c -->\n{body}");
        assert!(attachable("a.dat", plain.as_bytes(), false).unwrap().is_some());
        for claimed in [false, true] {
            let a = attachable("pic.dat", doc.as_bytes(), claimed).unwrap().unwrap();
            assert_eq!((a.mime, image::load_from_memory(&a.bytes).unwrap().width()), ("image/png", 30));
        }
    }

    #[test]
    fn a_converted_image_is_turned_by_its_orientation() {
        // a 4 by 2 picture whose orientation says "rotate 90 degrees clockwise" comes out 2 by 4, left side on top
        let mut exif = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0".to_vec();
        exif.extend([0; 4]);
        let mut img = RgbaImage::from_pixel(4, 2, image::Rgba([0, 0, 255, 255]));
        img.put_pixel(0, 0, image::Rgba([255, 0, 0, 255]));
        let mut out = Vec::new();
        let mut enc = image::codecs::webp::WebPEncoder::new_lossless(&mut out);
        image::ImageEncoder::set_exif_metadata(&mut enc, exif).unwrap();
        image::ImageEncoder::write_image(enc, img.as_raw(), 4, 2, image::ExtendedColorType::Rgba8).unwrap();
        let a = attachable("turned.webp", &out, true).unwrap().unwrap();
        let got = image::load_from_memory(&a.bytes).unwrap().to_rgba8();
        assert_eq!((got.width(), got.height()), (2, 4));
        // clockwise: the top left corner goes to the top right
        assert_eq!(got.get_pixel(1, 0).0, [255, 0, 0, 255]);
    }

    #[test]
    fn an_image_with_too_many_pixels_is_refused_for_that_reason() {
        // the engine's own limit is 64 Mi pixels
        assert_eq!(MAX_PIXELS, 64 << 20);
        let mut big = encoded(noise(8, 8), ImageFormat::Png);
        let at = big.windows(4).position(|w| w == b"IHDR").unwrap() + 4;
        big[at..at + 8].copy_from_slice(&[0, 0, 0x23, 0x28, 0, 0, 0x1f, 0x40]); // 9000 by 8000
                                                                                // the header's checksum, so the file is whole but for its size
        let mut crc = !0u32;
        for b in &big[at - 4..at + 13] {
            crc ^= *b as u32;
            for _ in 0..8 {
                crc = if crc & 1 == 1 { (crc >> 1) ^ 0xedb8_8320 } else { crc >> 1 };
            }
        }
        big[at + 13..at + 17].copy_from_slice(&(!crc).to_be_bytes());
        for claimed in [false, true] {
            let e = attachable("huge.png", &big, claimed).unwrap_err();
            assert!(e.contains("too many pixels") && e.contains("9000 by 8000"), "{e}");
        }
    }

    #[test]
    fn a_small_image_goes_as_it_is_and_a_big_one_is_scaled() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("s.png"), png(40, 20)).unwrap();
        std::fs::write(d.path().join("big.png"), png(3136, 1000)).unwrap();
        let s = view(d.path(), "s.png").unwrap();
        assert_eq!((s.width, s.height, s.from), (40, 20, None));
        assert!(s.image.starts_with("data:image/png;base64,"));
        let b = view(d.path(), "big.png").unwrap();
        assert_eq!((b.width, b.height, b.from), (1568, 500, Some((3136, 1000))));
        assert_eq!(size_of(&b.image), (1568, 500));
    }

    #[test]
    fn a_jpeg_stays_a_jpeg() {
        let d = tempfile::tempdir().unwrap();
        let mut out = Cursor::new(Vec::new());
        image::RgbImage::new(30, 30).write_to(&mut out, ImageFormat::Jpeg).unwrap();
        std::fs::write(d.path().join("p.jpg"), out.into_inner()).unwrap();
        assert!(view(d.path(), "p.jpg").unwrap().image.starts_with("data:image/jpeg;base64,"));
    }

    #[test]
    fn an_svg_is_drawn_to_a_png() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(
            d.path().join("p.svg"),
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="3000" height="1500"><rect width="3000" height="1500" fill="#c00"/></svg>"##,
        )
        .unwrap();
        let v = view(d.path(), "p.svg").unwrap();
        assert_eq!((v.width, v.height), (1568, 784));
        assert_eq!(size_of(&v.image), (1568, 784));
        assert!(v.image.starts_with("data:image/png;base64,"));
    }

    #[test]
    fn an_svg_cannot_pull_in_a_file_by_path() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("red.png"), png(10, 10)).unwrap();
        let svg = |href: &str| {
            format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="10" height="10"><image width="10" height="10" xlink:href="{href}"/></svg>"##
            )
        };
        std::fs::write(d.path().join("p.svg"), svg("red.png")).unwrap();
        let v = view(d.path(), "p.svg").unwrap();
        let data = base64::engine::general_purpose::STANDARD.decode(v.image.split_once(',').unwrap().1).unwrap();
        // nothing was drawn: every pixel is transparent
        assert!(image::load_from_memory(&data).unwrap().to_rgba8().pixels().all(|p| p.0[3] == 0));
    }

    #[test]
    fn it_refuses_what_is_not_an_image_or_not_in_the_folder() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("a.txt"), "hi").unwrap();
        std::fs::write(d.path().join("fake.png"), "not a png").unwrap();
        std::fs::write(d.path().join("a.bmp"), png(2, 2)).unwrap();
        std::fs::create_dir(d.path().join("dir.png")).unwrap();
        assert!(view(d.path(), "a.txt").unwrap_err().contains("not an image I can look at"));
        assert!(view(d.path(), "a.bmp").unwrap_err().contains("png, jpg, gif, webp and svg"));
        assert!(view(d.path(), "fake.png").is_err());
        assert!(view(d.path(), "dir.png").unwrap_err().contains("folder"));
        assert!(view(d.path(), "../x.png").unwrap_err().contains("inside the folder"));
        assert!(view(d.path(), "missing.png").is_err());
    }
}

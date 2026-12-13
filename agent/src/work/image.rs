//! Looking at an image of the folder: decoded, scaled down to a size a model reads well, and encoded as a data URL for
//! the vision input. PNG, JPEG, GIF (the first frame) and WebP are read as they are; SVG is drawn first. The engine's
//! vision path takes none of SVG, so a drawing goes to it as a PNG.
use std::io::Cursor;
use std::path::Path;

use base64::Engine;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};
use serde::Serialize;

use super::fs;

/// The longest side an image is sent at; larger ones are scaled down to it.
pub const MAX_SIDE: u32 = 1568;
const JPEG_QUALITY: u8 = 85;
const KINDS: &str = "png, jpg, gif, webp and svg";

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
    let turn = dec.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(dec).map_err(|e| format!("{rel} is not a readable image: {e}"))?;
    img.apply_orientation(turn);
    Ok((img, format))
}

/// An SVG drawn at the size it declares (its longest side capped at MAX_SIDE) on a transparent ground.
fn draw_svg(bytes: &[u8], rel: &str) -> Result<DynamicImage, String> {
    // a drawing may not pull in files by path: that would reach outside the folder
    let mut resolvers = resvg::usvg::Resolvers::default();
    resolvers.image_href.resolve_string = Box::new(|_, _, _| None);
    let tree = resvg::usvg::Tree::from_data(bytes, &resvg::usvg::Options::default(), &resolvers)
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

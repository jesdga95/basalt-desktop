// Project images are untrusted documents. Decode them off the UI thread without following file references.
use super::*;
use ::image::{Frame, RgbaImage};
use base64::{Engine, engine::general_purpose::STANDARD};
use resvg::{tiny_skia, usvg};
use std::sync::LazyLock;

pub struct Picture {
    pub image: Arc<RenderImage>,
    pub width: u32,
    pub height: u32,
    pub bytes: usize,
}

fn vector(data: &[u8]) -> anyhow::Result<(Arc<RenderImage>, u32, u32)> {
    static FONTS: LazyLock<Arc<usvg::fontdb::Database>> = LazyLock::new(|| {
        let mut db = usvg::fontdb::Database::new();
        db.load_system_fonts();
        if cfg!(target_os = "macos") {
            // LastResort claims every character. A single missing emoji can
            // otherwise make the shaper replace the whole run with boxes.
            let mut faces: Vec<_> = db.faces().filter(|face| face.post_script_name != "LastResort").cloned().collect();
            // The fallback search visits faces in insertion order. Try the
            // system emoji font before scanning the rest of the collection.
            faces.sort_by_key(|face| !face.post_script_name.starts_with("AppleColorEmoji"));
            db = usvg::fontdb::Database::new();
            for face in faces {
                db.push_face_info(face);
            }
            db.set_sans_serif_family("Helvetica");
            db.set_serif_family("Times");
            db.set_monospace_family("Menlo");
        }
        Arc::new(db)
    });
    let options = usvg::Options {
        fontdb: FONTS.clone(),
        image_href_resolver: usvg::ImageHrefResolver { resolve_string: Box::new(|_, _| None), ..Default::default() },
        ..Default::default()
    };
    let tree = usvg::Tree::from_str(std::str::from_utf8(data)?, &options)?;
    let size = tree.size();
    let (width, height) = (size.width(), size.height());
    let scale = (4096. / width.max(height)).min(4.);
    let mut pixmap =
        tiny_skia::Pixmap::new((width * scale).round().max(1.) as u32, (height * scale).round().max(1.) as u32)
            .ok_or_else(|| anyhow::anyhow!("Invalid SVG dimensions"))?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
    // tiny-skia produces premultiplied RGBA. GPUI samples straight BGRA for color images.
    let (w, h) = (pixmap.width(), pixmap.height());
    let mut raw = pixmap.take();
    for pixel in raw.as_chunks_mut::<4>().0 {
        let alpha = u32::from(pixel[3]);
        if alpha > 0 && alpha < 255 {
            for channel in &mut pixel[..3] {
                *channel = ((u32::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8;
            }
        }
        pixel.swap(0, 2);
    }
    let frame = Frame::new(RgbaImage::from_raw(w, h, raw).unwrap());
    Ok((Arc::new(RenderImage::new([frame])), width.round().max(1.) as u32, height.round().max(1.) as u32))
}

fn decode(
    encoded: &str,
    svg: bool,
    render: impl FnOnce(Image) -> anyhow::Result<Arc<RenderImage>>,
) -> anyhow::Result<Picture> {
    let data = STANDARD.decode(encoded)?;
    let bytes = data.len();
    let (image, width, height) = if svg {
        vector(&data)?
    } else {
        let reader = ::image::ImageReader::new(std::io::Cursor::new(&data)).with_guessed_format()?;
        let format = reader.format().ok_or_else(|| anyhow::anyhow!("Unknown image type"))?;
        let (width, height) = reader.into_dimensions()?;
        anyhow::ensure!(u64::from(width) * u64::from(height) <= 64 * 1024 * 1024, "Image is too large");
        let image = if let Some(kind) = ImageFormat::from_mime_type(format.to_mime_type()) {
            render(Image::from_bytes(kind, data))?
        } else {
            let mut buffer = ::image::load_from_memory_with_format(&data, format)?.into_rgba8();
            for p in buffer.pixels_mut() {
                p.0.swap(0, 2);
            }
            Arc::new(RenderImage::new([Frame::new(buffer)]))
        };
        (image, width, height)
    };
    Ok(Picture { image, width, height, bytes })
}

#[derive(Default)]
pub struct Slot {
    generation: Option<u64>,
    loading: Option<Task<()>>,
    pub result: Option<Result<Picture, String>>,
}
impl Desktop {
    pub fn sync_file(&mut self, cx: &mut Cx) {
        let v = self.s.data("viewer");
        let generation = self.s.project.viewer_generation;
        if v.is_null() {
            if self.file_image.generation.is_some() {
                self.file_image = Slot::default();
                self.source.update(cx, |input, cx| input.set_text("", cx));
            }
            return;
        }
        if self.file_image.generation == Some(generation) {
            return;
        }
        self.file_image = Slot { generation: Some(generation), ..Default::default() };
        let raw = text(&v["text"]);
        self.source.update(cx, |input, cx| input.set_text(raw.strip_suffix('\n').unwrap_or(raw), cx));
        let Some(encoded) = v["base64"].as_str() else { return };
        let encoded = encoded.to_owned();
        let svg = super::panels::svg_file(&self.s);
        let renderer = cx.svg_renderer();
        let decode_file =
            move || decode(&encoded, svg, |image| image.to_image_data(renderer)).map_err(|e| e.to_string());
        // An occluded macOS window can retain its first presented frame. A layout
        // capture waits for the same decoder before that first presentation.
        #[cfg(debug_assertions)]
        if cx.try_global::<LayoutObserver>().is_some() {
            self.file_image.result = Some(decode_file());
            return;
        }
        let work = cx.background_executor().spawn(async move { decode_file() });
        self.file_image.loading = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |ui, cx| {
                if ui.file_image.generation == Some(generation) {
                    ui.file_image.result = Some(result);
                    cx.notify();
                }
            });
        }));
    }
}

impl Picture {
    pub fn fitted(&self, width: f32, height: f32, max: f32) -> Size<Pixels> {
        let w = self.width as f32;
        let h = self.height as f32;
        let k = max.min(width / w).min(height / h);
        size(px((w * k).round().max(1.)), px((h * k).round().max(1.)))
    }
    pub fn display(&self, dimensions: Size<Pixels>) -> Div {
        let image = img(self.image.clone()).w(dimensions.width).h(dimensions.height);
        div().flex_none().w(dimensions.width).h(dimensions.height).child(image)
    }
}
pub fn checks() -> impl IntoElement {
    canvas(
        |_, _, _| (),
        |bounds, _, w, _| {
            w.paint_quad(fill(bounds, rgb(0x151618)));
            for i in 0..(f32::from(bounds.size.height) / 8.).ceil() as i32 {
                for j in (1 - i % 2..(f32::from(bounds.size.width) / 8.).ceil() as i32).step_by(2) {
                    let origin = bounds.origin + point(px(8. * j as f32), px(8. * i as f32));
                    w.paint_quad(fill(Bounds::new(origin, size(px(8.), px(8.))), rgb(0x1b1c1f)));
                }
            }
        },
    )
    .absolute()
    .inset_0()
}

#[cfg(test)]
mod tests {
    use super::{Picture, px, size, vector};
    #[cfg(target_os = "macos")]
    #[test]
    fn a_color_emoji_does_not_replace_the_caption_with_missing_glyphs() {
        let caption = r##"<svg xmlns="http://www.w3.org/2000/svg" width="600" height="60">
            <text x="300" y="42" text-anchor="middle" font-family="Georgia, serif" font-size="22" fill="#4a6b3f">A pelican riding a bicycle 🚲</text>
            </svg>"##;
        let (image, _, _) = vector(caption.as_bytes()).unwrap();
        let pixels = image.as_bytes(0).unwrap().as_chunks::<4>().0;
        let mut ink = [false; 600];
        let mut color = false;
        for (i, p) in pixels.iter().enumerate().filter(|(_, p)| p[3] > 128) {
            let x = i % 2400 / 4;
            ink[x] = true;
            color |= x > 400 && p[0] > p[1];
        }
        assert!(!ink[..100].contains(&true));
        assert!(ink[175..375].iter().filter(|&&on| on).count() > 100);
        assert!(color, "the bicycle should have its own colors");
    }
    #[test]
    fn svg_preserves_color_alpha_text_and_dimensions() {
        let (image,width,height)=vector(br##"<svg xmlns="http://www.w3.org/2000/svg" width="80" height="32"><rect width="8" height="8" fill="#ff3300" fill-opacity=".5"/><text x="12" y="21" font-family="sans-serif" font-size="14">Text</text></svg>"##).unwrap();
        assert_eq!((width, height), (80, 32));
        let bytes = image.as_bytes(0).unwrap();
        assert_eq!(bytes[0], 0);
        assert!(bytes[2] >= 254 && (127..=128).contains(&bytes[3]));
        assert!(bytes.as_chunks::<4>().0.iter().enumerate().any(|(i, p)| i % 320 > 48 && p[3] > 128));
        let picture = Picture { image, width, height, bytes: 0 };
        assert_eq!(picture.fitted(500., 500., 2.), size(px(160.), px(64.)));
        assert_eq!(picture.fitted(100., 20., 2.), size(px(50.), px(20.)));
    }
}

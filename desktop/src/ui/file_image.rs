// Project images are untrusted documents. Decode them off the UI thread without following file references.
use super::*;
use ::image::{Frame, RgbaImage};
use basalt_desktop::svg;
use base64::{Engine, engine::general_purpose::STANDARD};
use resvg::{tiny_skia, usvg};
use sha2::{Digest, Sha256};
use std::sync::LazyLock;

/// The most pixels a picture may have to be decoded.
const PIXELS_MAX: u64 = 64 * 1024 * 1024;

#[derive(Clone)]
pub struct Picture {
    pub image: Arc<RenderImage>,
    pub width: u32,
    pub height: u32,
    pub bytes: usize,
}

/// How large a drawing is painted.
#[derive(Clone, Copy)]
pub(super) struct SvgTarget {
    pub density: f32,
    /// The space it is fitted into; its own size without one.
    pub room: Option<Size<f32>>,
}
impl SvgTarget {
    fn panel(density: f32, zoom: bool, width: f32) -> Self {
        Self { density, room: (!zoom).then(|| size(panels::preview_width(width), f32::INFINITY)) }
    }
    fn scale(self, width: f32, height: f32) -> f32 {
        let fit = self.room.map_or(1., |room| (room.width / width).min(room.height / height).min(2.));
        (fit * self.density).min(4096. / width.max(height))
    }
}

/// Draw an SVG within `limits`. No drawing may take the app down.
pub(super) fn vector(
    text: &str,
    target: SvgTarget,
    limits: &svg::Limits,
) -> anyhow::Result<(Arc<RenderImage>, u32, u32)> {
    svg::on_own_stack(|| draw(text, target, limits))
}

/// A picture inside a drawing, when it is one of a size that may be decoded.
fn inner_picture(mime: &str, data: Arc<Vec<u8>>, o: &usvg::Options, r: &usvg::Resolvers) -> Option<usvg::ImageKind> {
    let reader = ::image::ImageReader::new(std::io::Cursor::new(&data[..])).with_guessed_format().ok()?;
    if reader.format().is_some() {
        let (width, height) = reader.into_dimensions().ok()?;
        if u64::from(width) * u64::from(height) > PIXELS_MAX {
            return None;
        }
    } else {
        svg::read(std::str::from_utf8(&data).ok()?, &svg::SKETCH, &usvg::Resolvers::default()).ok()?;
    }
    usvg::ImageHrefResolver::default_data_resolver()(mime, data, o, r)
}

fn draw(text: &str, target: SvgTarget, limits: &svg::Limits) -> anyhow::Result<(Arc<RenderImage>, u32, u32)> {
    static FONTS: LazyLock<usvg::FontdbResolver> = LazyLock::new(|| {
        usvg::FontdbResolver::new(|| {
            let mut db = usvg::fontdb::Database::new();
            db.load_system_fonts();
            if cfg!(target_os = "macos") {
                // LastResort claims every character. A single missing emoji can
                // otherwise make the shaper replace the whole run with boxes.
                let mut faces: Vec<_> =
                    db.faces().filter(|face| face.post_script_name != "LastResort").cloned().collect();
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
            } else {
                // Arial, the default sans-serif here, is not installed everywhere.
                db.load_font_data(include_bytes!("../../assets/geist.ttf").to_vec());
                db.set_sans_serif_family("Geist");
            }
            db
        })
    });
    let resolvers = usvg::Resolvers {
        font: &*FONTS,
        image_href: usvg::ImageHrefResolver {
            resolve_string: Box::new(|_, _, _| None),
            resolve_data: Box::new(inner_picture),
        },
    };
    let tree = svg::read(text, limits, &resolvers)?;
    let size = tree.size();
    let (width, height) = (size.width(), size.height());
    let scale = target.scale(width, height);
    svg::affordable(&tree, scale, limits)?;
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
    svg: Option<SvgTarget>,
    render: impl FnOnce(Image) -> anyhow::Result<Arc<RenderImage>>,
) -> anyhow::Result<Picture> {
    let data = STANDARD.decode(encoded)?;
    let bytes = data.len();
    let (image, width, height) = if let Some(target) = svg {
        vector(std::str::from_utf8(&data)?, target, &svg::FILE)?
    } else {
        let reader = ::image::ImageReader::new(std::io::Cursor::new(&data)).with_guessed_format()?;
        let format = reader.format().ok_or_else(|| anyhow::anyhow!("Unknown image type"))?;
        let (width, height) = reader.into_dimensions()?;
        anyhow::ensure!(u64::from(width) * u64::from(height) <= PIXELS_MAX, "Image is too large");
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

#[derive(Clone, Copy, PartialEq)]
struct PreviewKey {
    digest: [u8; 32],
    density: f32,
}

#[derive(Default)]
pub struct Slot {
    recent: Option<(PreviewKey, Picture)>,
    generation: Option<u64>,
    /// The answer an open output was drawn from.
    answer: u64,
    zoomed: bool,
    /// The density the shown image was asked for.
    density: f32,
    loading: Option<Task<()>>,
    pub result: Option<Result<Picture, String>>,
}
impl Slot {
    fn reset(&mut self, generation: Option<u64>) {
        *self = Self { generation, recent: self.recent.take(), ..Default::default() };
    }
}

impl Desktop {
    fn image_ready(&mut self, key: Option<PreviewKey>, result: Result<Picture, String>, cx: &mut Cx) {
        if let (Some(key), Ok(picture)) = (key, &result) {
            self.file_image.recent = Some((key, picture.clone()));
        }
        if let Err(error) = &result
            && self.file_image.zoomed
            && self.file_image.result.is_some()
        {
            self.s.error = format!("Could not enlarge this image. {error}");
            self.sync_toast(cx);
        } else {
            self.file_image.result = Some(result);
        }
        cx.notify();
    }

    pub fn sync_file(&mut self, density: f32, window: &Window, cx: &mut Cx) {
        let v = self.s.data("viewer");
        let generation = self.s.project.viewer_generation;
        if v.is_null() {
            if self.file_image.generation.is_some() {
                self.file_image.reset(None);
                self.source.update(cx, |input, cx| input.set_text("", cx));
            }
            return;
        }
        if let Some(answer) = v["answer"].as_u64() {
            let more = self.file_image.generation == Some(generation);
            if !more {
                self.file_image.reset(Some(generation));
            }
            if self.file_image.answer != answer {
                self.file_image.answer = answer;
                let raw = text(&v["text"]).trim_end().to_owned();
                self.source.update(cx, |input, cx| input.set_output(raw, more, cx));
            }
            return;
        }
        let zoom = self.s.modal.as_deref() == Some("file-zoom");
        let panel_width = panels::panel_width(&self.s, window, cx);
        let svg = panels::svg_file(&self.s).then(|| SvgTarget::panel(density, zoom, panel_width));
        if self.file_image.generation != Some(generation) {
            // a file that is read again stays in view until the new one is ready
            let again = self.file_image.generation.is_some();
            let shown = self.file_image.result.take().filter(|_| again);
            self.file_image.reset(Some(generation));
            self.file_image.result = shown;
            let raw = text(&v["text"]);
            let lexer = basalt_desktop::highlight::Lexer::of_file(self.s.field("view-path"));
            let line = self.s.project.line.filter(|_| !again);
            self.source.update(cx, |input, cx| {
                let raw = raw.strip_suffix('\n').unwrap_or(raw);
                if again {
                    input.refresh_text(raw, cx)
                } else {
                    input.set_text(raw, cx)
                }
                input.set_language(lexer);
                if let Some(line) = line {
                    input.jump_to_line(line, cx);
                }
            });
        } else if svg.is_none() || density <= self.file_image.density {
            // Keep the panel image on screen while rendering the larger zoom texture.
            if !zoom || self.file_image.zoomed || svg.is_none() {
                return;
            }
            let Some(Ok(preview)) = &self.file_image.result else { return };
            if preview.width as f32 <= panels::preview_width(panel_width) {
                return;
            }
        }
        self.file_image.zoomed = zoom;
        self.file_image.density = density;
        let Some(encoded) = v["base64"].as_str() else { return };
        // Retain one panel texture in memory. A path alone cannot identify an edited file.
        let key = svg
            .filter(|_| !zoom && encoded.len() <= 1024 * 1024)
            .map(|_| PreviewKey { digest: Sha256::digest(encoded.as_bytes()).into(), density });
        if let (Some(key), Some((cached, picture))) = (key, &self.file_image.recent)
            && key == *cached
        {
            self.file_image.result = Some(Ok(picture.clone()));
            return;
        }
        let encoded = encoded.to_owned();
        let renderer = cx.svg_renderer();
        let decode_file =
            move || decode(&encoded, svg, |image| image.to_image_data(renderer)).map_err(|e| e.to_string());
        // An occluded macOS window can retain its first presented frame. A layout
        // capture waits for the same decoder before that first presentation.
        #[cfg(debug_assertions)]
        if cx.try_global::<LayoutObserver>().is_some() {
            self.image_ready(key, decode_file(), cx);
            return;
        }
        let work = cx.background_executor().spawn(async move { decode_file() });
        self.file_image.loading = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |ui, cx| {
                if ui.file_image.generation == Some(generation) {
                    ui.image_ready(key, result, cx);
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
            for i in 0..(length(bounds.size.height) / 8.).ceil() as i32 {
                for j in (1 - i % 2..(length(bounds.size.width) / 8.).ceil() as i32).step_by(2) {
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
    use super::{Arc, Picture, RenderImage, SvgTarget, px, size, svg};
    fn vector(text: &str, target: SvgTarget) -> anyhow::Result<(Arc<RenderImage>, u32, u32)> {
        super::vector(text, target, &svg::FILE)
    }

    #[test]
    fn displacement_uses_the_svg_scale_once_at_each_display_density() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64">
            <filter id="shift" filterUnits="userSpaceOnUse" x="0" y="0" width="64" height="64">
                <feFlood flood-color="white" result="white"/>
                <feDisplacementMap in="SourceGraphic" in2="white" scale="4"/>
            </filter>
            <rect x="16" y="16" width="20" height="20" filter="url(#shift)"/>
        </svg>"##;
        for density in [1, 2] {
            let target = SvgTarget::panel(density as f32, true, 400.);
            let (image, _, _) = vector(svg, target).unwrap();
            let pixels = image.as_bytes(0).unwrap().as_chunks::<4>().0;
            let first = pixels.iter().position(|pixel| pixel[3] > 128).unwrap();
            // White has alpha one, so the displacement is half of the specified scale.
            let stride = 64 * density;
            assert_eq!((first % stride, first / stride), (14 * density, 14 * density));
        }
    }

    #[test]
    fn svg_raster_budget_tracks_display_size_and_keeps_intrinsic_dimensions() {
        let svg =
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 800 600"><rect width="800" height="600"/></svg>"#;
        for (target, expected) in [
            (SvgTarget::panel(2., false, 400.), (712, 534)),
            (SvgTarget::panel(2., true, 400.), (1600, 1200)),
            (SvgTarget::panel(1., false, 400.), (356, 267)),
            (SvgTarget { density: 1., room: Some(size(600., 300.)) }, (400, 300)),
        ] {
            let (image, w, h) = vector(svg, target).unwrap();
            assert_eq!((w, h), (800, 600));
            assert_eq!(image.as_bytes(0).unwrap().len(), expected.0 * expected.1 * 4);
        }
        assert_eq!(SvgTarget::panel(2., false, 400.).scale(32., 32.), 4.);
        assert_eq!(SvgTarget::panel(2., false, 400.).scale(1., 8192.), 0.5);
    }
    #[gpui::test]
    fn reopen_reuses_only_matching_panel_pixels_and_zoom_keeps_them_visible(cx: &mut gpui::TestAppContext) {
        use super::super::{Page, Panel, window_tests::window};
        use super::{Engine, STANDARD};
        let (view, win) = window(cx, Page::Chat);
        let open = |win: &mut gpui::VisualTestContext, color: &str| {
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 800 600"><rect width="800" height="600" fill="{color}"/></svg>"#
            );
            win.update(|w, app| {
                view.update(app, |ui, cx| {
                    ui.s.panel = Panel::Files;
                    ui.s.modal = None;
                    ui.s.clear_project_item("viewer");
                    ui.sync(w, cx);
                    ui.s.project.viewer_generation += 1;
                    ui.s.fields.insert("view-path", "same.svg".into());
                    ui.s.cache.insert("viewer".into(), serde_json::json!({"base64":STANDARD.encode(svg)}));
                    ui.sync(w, cx);
                })
            });
            win.run_until_parked();
            win.update(|_, app| view.read(app).file_image.result.as_ref().unwrap().as_ref().unwrap().image.clone())
        };
        let first = open(win, "red");
        win.update(|w, app| {
            view.update(app, |ui, cx| {
                ui.s.modal = Some("file-zoom".into());
                ui.sync(w, cx);
                let pending = ui.file_image.result.as_ref().unwrap().as_ref().unwrap();
                assert!(Arc::ptr_eq(&first, &pending.image));
            })
        });
        win.run_until_parked();
        win.update(|_, app| {
            let zoom = view.read(app).file_image.result.as_ref().unwrap().as_ref().unwrap();
            assert!(zoom.image.as_bytes(0).unwrap().len() > first.as_bytes(0).unwrap().len());
        });
        assert!(Arc::ptr_eq(&first, &open(win, "red")));
        // an open drawing stays on screen and is drawn again when the app is zoomed in
        let shown = |win: &mut gpui::VisualTestContext| {
            win.update(|_, app| view.read(app).file_image.result.as_ref().unwrap().as_ref().unwrap().image.clone())
        };
        win.simulate_resize(size(gpui::px(2560.), gpui::px(1600.)));
        win.update(|w, app| {
            view.update(app, |ui, cx| {
                ui.s.zoom = basalt_desktop::zoom::Zoom(150);
                ui.sync(w, cx);
            })
        });
        assert!(Arc::ptr_eq(&first, &shown(win)));
        win.run_until_parked();
        assert!(shown(win).as_bytes(0).unwrap().len() > first.as_bytes(0).unwrap().len());
        win.update(|w, app| {
            view.update(app, |ui, cx| {
                ui.s.zoom = Default::default();
                ui.sync(w, cx);
            })
        });
        assert!(!Arc::ptr_eq(&first, &open(win, "blue")));
    }

    #[test]
    fn a_picture_inside_a_drawing_is_decoded_only_at_a_size_a_picture_may_have() {
        let png = |width: u32| {
            let mut out = std::io::Cursor::new(vec![]);
            let red = ::image::RgbaImage::from_pixel(4, 4, ::image::Rgba([255, 0, 0, 255]));
            red.write_to(&mut out, ::image::ImageFormat::Png).unwrap();
            let mut data = out.into_inner();
            data[16..20].copy_from_slice(&width.to_be_bytes());
            super::Engine::encode(&super::STANDARD, data)
        };
        let inner = super::Engine::encode(
            &super::STANDARD,
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"><rect width="4" height="4"/></svg>"#,
        );
        let red = |data: String| {
            let text = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><image width="8" height="8" href="data:{data}"/></svg>"#
            );
            vector(&text, SvgTarget::panel(1., true, 400.)).unwrap().0.as_bytes(0).unwrap()[4 * 36 + 3]
        };
        assert_eq!(red(format!("image/png;base64,{}", png(4))), 255);
        assert_eq!(red(format!("image/svg+xml;base64,{inner}")), 255);
        assert_eq!(red(format!("image/png;base64,{}", png(1 << 30))), 0);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_color_emoji_does_not_replace_the_caption_with_missing_glyphs() {
        let caption = r##"<svg xmlns="http://www.w3.org/2000/svg" width="600" height="60">
            <text x="300" y="42" text-anchor="middle" font-family="Georgia, serif" font-size="22" fill="#4a6b3f">A pelican riding a bicycle 🚲</text>
            </svg>"##;
        let (image, _, _) = vector(caption, SvgTarget::panel(4., true, 400.)).unwrap();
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
        let (image,width,height)=vector(r##"<svg xmlns="http://www.w3.org/2000/svg" width="80" height="32"><rect width="8" height="8" fill="#ff3300" fill-opacity=".5"/><text x="12" y="21" font-family="sans-serif" font-size="14">Text</text></svg>"##, SvgTarget::panel(2., false, 400.)).unwrap();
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

use super::{shell::*, *};
use basalt_desktop::card;
use std::sync::LazyLock;

// The buttons rest over the image. This small alpha mask stays in the window
// layer, so the PNG on disk or the clipboard never contains controls.
fn shade(bgr: [u8; 3], opacity: impl Fn(f32, f32) -> f32) -> Arc<RenderImage> {
    use ::image::{Frame, Rgba, RgbaImage};
    let [b, g, r] = bgr;
    let pixels = RgbaImage::from_fn(128, 128, |x, y| {
        let alpha = opacity(x as f32 / 127., y as f32 / 127.);
        Rgba([b, g, r, (alpha * 255.).round() as u8])
    });
    Arc::new(RenderImage::new([Frame::new(pixels)]))
}
static FOOTER_FADE: LazyLock<Arc<RenderImage>> = LazyLock::new(|| shade([18, 15, 12], |x, y| x * (y / 0.4).min(1.)));

// GPUI 0.2 only offers text on Linux. Keep the clipboard owner alive after
// the modal closes so X11 and Wayland clients can still request the image.
#[cfg(all(target_os = "linux", not(test)))]
fn copy_png(png: &Image) -> anyhow::Result<()> {
    thread_local! {
        static OWNER: std::cell::RefCell<Option<arboard::Clipboard>> = const { std::cell::RefCell::new(None) };
    }
    let pixels = resvg::tiny_skia::Pixmap::decode_png(png.bytes())?;
    OWNER.with_borrow_mut(|owner| {
        if owner.is_none() {
            *owner = Some(arboard::Clipboard::new()?);
        }
        owner.as_mut().unwrap().set_image(arboard::ImageData {
            width: pixels.width() as usize,
            height: pixels.height() as usize,
            bytes: std::borrow::Cow::Owned(pixels.take()),
        })?;
        Ok(())
    })
}

/// The card is as wide as the window allows in whole screen pixels for each of Salty's, with room over and under it for the
/// close button and the note.
fn card_zoom(window: &Window) -> u32 {
    let view = window.viewport_size();
    let wide = if view.width <= px(900.) { view.width - px(40.) } else { view.width * 0.65 };
    let high = (view.height - px(120.)) * (card::WIDTH as f32 / card::HEIGHT as f32);
    card::zoom(f32::from(wide.min(high).min(px(900.))) * window.scale_factor())
}

#[derive(Default)]
pub struct Card {
    task: Option<Task<()>>,
    copied: Option<Task<()>>,
    png: Option<Arc<Image>>,
    preview: Option<Arc<RenderImage>>,
    /// Salty over the preview, and how many screen pixels his have in it.
    motion: Option<card::Motion>,
    zoom: u32,
    moving: Option<Task<()>>,
    note: String,
    pose: Option<usize>,
    last: Option<usize>,
}
impl Desktop {
    pub fn sync_card(&mut self, cx: &mut Cx) {
        if self.s.modal.as_deref() != Some("bench-result") {
            if let Some(preview) = std::mem::take(&mut self.card).preview {
                cx.drop_image(preview, None);
            }
        } else if self.card.task.is_none() && self.card.png.is_none() && self.card.note.is_empty() {
            self.draw_card(None, 0, cx);
        }
    }
    fn draw_card(&mut self, pose: Option<usize>, zoom: u32, cx: &mut Cx) {
        self.card.note.clear();
        self.card.copied = None;
        let result = self.s.bench.result.clone();
        let renderer = cx.svg_renderer();
        let seed = rand::random::<u32>();
        // Stable terrain for visual regression captures.
        #[cfg(debug_assertions)]
        let seed = if cx.try_global::<LayoutObserver>().is_some() { 0x60000000 } else { seed };
        self.card.task = Some(cx.spawn(async move |this, cx| {
            // Publish the texture and export bytes together, even on a style switch.
            let decoded = cx
                .background_executor()
                .spawn(async move {
                    let bytes = card::render(&result, pose, seed).map_err(|e| e.to_string())?;
                    let png = Arc::new(Image::from_bytes(ImageFormat::Png, bytes));
                    let preview = match pose {
                        Some(pose) => {
                            let mut screen = card::screen(&result, pose, zoom).map_err(|e| e.to_string())?;
                            screen.pixels_mut().for_each(|p| p.0.swap(0, 2));
                            Arc::new(RenderImage::new([::image::Frame::new(screen)]))
                        }
                        None => png.to_image_data(renderer).map_err(|e| e.to_string())?,
                    };
                    Ok::<_, String>((png, preview))
                })
                .await;
            let _ = this.update(cx, |ui, cx| {
                ui.card.task = None;
                ui.card.zoom = zoom;
                match decoded {
                    Ok((png, preview)) => {
                        ui.card.png = Some(png);
                        if let Some(old) = ui.card.preview.replace(preview) {
                            cx.drop_image(old, None);
                        }
                        if pose.is_none() || ui.card.pose != pose {
                            ui.move_salty(pose, cx);
                        }
                        ui.card.pose = pose;
                        if pose.is_some() {
                            ui.card.last = pose;
                        }
                    }
                    Err(e) => ui.card.note = format!("Could not draw the card. {e}"),
                }
                cx.notify();
            });
        }));
        cx.notify()
    }
    /// Salty moves on screen while the window is in front; the shared image has his still frame.
    fn move_salty(&mut self, pose: Option<usize>, cx: &mut Cx) {
        self.card.motion = pose.map(card::Motion::new);
        self.card.moving = self.card.motion.filter(|_| !steps::reduce_motion()).map(|motion| {
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(motion.delay()).await;
                    let step = this.update(cx, |ui, cx| {
                        if let Some(motion) = ui.card.motion.as_mut().filter(|_| cx.active_window().is_some()) {
                            motion.step();
                            cx.notify();
                        }
                    });
                    if step.is_err() {
                        return;
                    }
                }
            })
        });
    }
    fn save_card(&self, image: Arc<Image>, cx: &mut Cx) {
        let model = text(&self.s.bench.result["model"]).to_ascii_lowercase();
        let slug =
            model.split(|c: char| !c.is_ascii_alphanumeric()).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("-");
        let style = if self.card.pose.is_some() { "-salty" } else { "" };
        let name = format!("basalt-{}{style}.png", if slug.is_empty() { "card" } else { &slug });
        let dir = dirs::download_dir().or_else(dirs::home_dir).unwrap_or_default();
        let path = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn(async move |this, cx| {
            let result = match path.await {
                Ok(Ok(Some(path))) => {
                    let bytes = image.clone();
                    cx.background_executor()
                        .spawn(async move {
                            std::fs::write(&path, bytes.bytes())
                                .map(|_| format!("Saved to {}", path.display()))
                                .map_err(|e| e.to_string())
                        })
                        .await
                }
                Ok(Err(e)) => Err(e.to_string()),
                _ => return,
            };
            let _ = this.update(cx, |ui, cx| {
                if ui.card.png.as_ref().is_some_and(|p| Arc::ptr_eq(p, &image)) {
                    ui.card.note = result.unwrap_or_else(|e| format!("Could not save the card. {e}"));
                    cx.notify()
                }
            });
        })
        .detach()
    }
    fn copy_card(&mut self, cx: &mut Cx) {
        let Some(png) = &self.card.png else { return };
        #[cfg(all(target_os = "linux", not(test)))]
        if let Err(e) = copy_png(png) {
            self.card.note = format!("Could not copy the card. {e}");
            cx.notify();
            return;
        }
        #[cfg(any(not(target_os = "linux"), test))]
        cx.write_to_clipboard(ClipboardItem::new_image(png));
        self.card.note.clear();
        let delay = cx.background_executor().timer(std::time::Duration::from_millis(1500));
        self.card.copied = Some(cx.spawn(async move |this, cx| {
            delay.await;
            let _ = this.update(cx, |ui, cx| {
                ui.card.copied = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn card_actions(&self, compact: bool, cx: &Cx) -> Div {
        let button = |id: &'static str, symbol: &'static str, title: &'static str| {
            let face = page_button_frame(0xe9eaec)
                .h(px(34.))
                .px(px(if compact { 9.75 } else { 13.75 }))
                .gap(px(8.))
                .bg(rgb(0x090b0d))
                .text_size(px(14.))
                .line_height(px(21.7))
                .hover(|d| d.border_color(rgb(0x404146)).text_color(rgb(0xffffff)))
                .when(!symbol.is_empty(), |d| d.child(icon(symbol).size(px(16.)).text_color(rgb(0xe9eaec))))
                .child(title);
            div().flex_none().child(face).measure(id, cx).id(id).tab_index(0).cursor_pointer()
        };
        let (label, symbol) =
            if self.card.copied.is_some() { ("Copied", "card-check") } else { ("Copy image", "card-copy") };
        let pad = if compact { 8. } else { 16. };
        let fade = px(if compact { 56. } else { 96. });
        row()
            .absolute()
            .bottom_0()
            .right_0()
            .pt(px(if compact { 28. } else { 34. }))
            .pr(px(pad))
            .pb(px(if compact { 8. } else { 10. }))
            .gap(px(if compact { 6. } else { 10. }))
            .child(img(FOOTER_FADE.clone()).absolute().left(-fade).top_0().h_full().w(fade).object_fit(ObjectFit::Fill))
            .child(div().absolute().inset_0().bg(linear_gradient(
                180.,
                linear_color_stop(rgba(0x0c0f1200), 0.),
                linear_color_stop(rgb(0x0c0f12), 0.4),
            )))
            .child(button("again-card", "", "Run again").on_click(cx.listener(|ui, _, w, cx| {
                ui.s.prepare_benchmark();
                ui.sync(w, cx);
            })))
            .child(button("card-style", "card-swap", "Switch style").on_click(cx.listener(|ui, _, w, cx| {
                if ui.card.task.is_some() {
                    return;
                }
                let next = ui.card.pose.is_none().then(|| card::next_pose(ui.card.last));
                ui.draw_card(next, card_zoom(w), cx);
            })))
            .child(button("copy-card", symbol, label).on_click(cx.listener(|ui, _, _, cx| ui.copy_card(cx))))
            .child(button("save-card", "card-down", "Save").on_click(cx.listener(|ui, _, _, cx| {
                if let Some(png) = ui.card.png.clone() {
                    ui.save_card(png, cx);
                }
            })))
    }

    /// The preview in the screen's own pixels, and Salty on it in whole ones.
    fn card_face(&self, preview: Arc<RenderImage>, motion: card::Motion, cx: &Cx) -> Canvas<()> {
        let (view, drawn, busy) = (cx.entity().downgrade(), self.card.zoom, self.card.task.is_some());
        canvas(
            |_, _, _| {},
            move |bounds, _, window, cx| {
                let (scale, zoom) = (window.scale_factor(), card_zoom(window));
                let whole = |v: Pixels| (f32::from(v) * scale).round();
                let (left, top) = (whole(bounds.origin.x), whole(bounds.origin.y));
                let place = |x: u32, y: u32, w: u32, h: u32| {
                    let at = point(gpui::px((left + x as f32) / scale), gpui::px((top + y as f32) / scale));
                    Bounds::new(at, size(gpui::px(w as f32 / scale), gpui::px(h as f32 / scale)))
                };
                let (w, h) = card::screen_size(zoom);
                let face = place(0, 0, w, h);
                let _ = window.paint_image(face, face, Corners::default(), preview, 0, false);
                for (x, y, w, color) in motion.runs() {
                    window.paint_quad(fill(place(x * zoom, y * zoom, w * zoom, zoom), rgba(color)));
                }
                // The window has another size or is on another screen: the preview is drawn anew.
                if zoom != drawn && !busy {
                    cx.defer(move |cx| {
                        let _ = view.update(cx, |ui, cx| {
                            if ui.card.task.is_none() && ui.card.pose.is_some() {
                                ui.draw_card(ui.card.pose, zoom, cx);
                            }
                        });
                    });
                }
            },
        )
    }

    pub(super) fn card_dialog(&self, window: &Window, cx: &Cx) -> Div {
        let (width, height) = card::screen_size(card_zoom(window));
        let whole = |v: u32| gpui::px(v as f32 / window.scale_factor());
        let (width, height) = (whole(width), whole(height));
        let compact = width <= px(640.);
        let close = row()
            .size(px(32.))
            .justify_center()
            .opacity(0.5)
            .hover(|d| d.opacity(1.))
            .child(icon("card-close").size(px(16.)).text_color(rgb(0xe9eaec)));
        let face = col()
            .relative()
            .w_full()
            .h(height)
            .flex_none()
            .bg(rgb(0x0c0f12))
            .measure("bench-card", cx)
            .when(self.card.png.is_none() && self.card.task.is_some(), |d| {
                d.child(row().absolute().inset_0().justify_center().child(label("Drawing the card…", 14., SOFT)))
            })
            .when_some(self.card.preview.clone(), |d, preview| {
                let face = div().absolute().inset_0().measure("bench-png", cx);
                d.child(match self.card.motion {
                    Some(motion) => face.child(self.card_face(preview, motion, cx).size_full()),
                    None => face.child(img(preview).size_full().object_fit(ObjectFit::Fill)),
                })
            })
            .child(div().absolute().inset(-px(1.)).border_1().border_color(rgba(0xffffff12)))
            .child(self.card_actions(compact, cx));
        let note = if self.card.note.is_empty() { &self.s.error } else { &self.card.note };
        let panel = col()
            .w(width)
            .gap(px(12.))
            .occlude()
            .on_mouse_down_out(cx.listener(|ui, _, w, cx| {
                ui.s.close_benchmark();
                ui.sync(w, cx);
            }))
            .child(
                row().justify_end().mr(-px(8.)).mb(-px(6.)).child(
                    action(cx, "close-card", close, State::close_benchmark)
                        .tab_index(0)
                        .debug_selector(|| "close-card".into()),
                ),
            )
            .child(face)
            .child(
                label(note.clone(), 12.5, 0x84878e)
                    .line_height(px(17.5))
                    .min_h(px(18.))
                    .text_center()
                    .measure("card-note", cx),
            );
        dialog_layer(panel)
    }
}

#[cfg(test)]
mod tests {
    use super::{Page, json, window_tests};
    use gpui::{ClipboardEntry, TestAppContext};
    #[gpui::test]
    fn export_and_cancel_use_the_rendered_png(cx: &mut TestAppContext) {
        let (view, cx) = window_tests::window(cx, Page::Models);
        cx.update(|w, app| {
            view.update(app, |ui, cx| {
                ui.s.bench.saved = json!({"model":"qwen4","gpu":"RTX 5060 Ti","build":"v0.8.0","at":1797350400000_i64,
                    "rows":{"conv":{"tps":133.4},"struct":{"tps":344.9},"prose":{"tps":63.6},"prefill":{"tps":2417}}});
                ui.s.open_benchmark();
                ui.sync(w, cx);
            })
        });
        cx.run_until_parked();
        let preview = |app: &gpui::App| {
            let card = &view.read(app).card;
            let png = card.png.clone().expect("generated benchmark");
            assert!(card.preview.is_some());
            assert_eq!(::image::load_from_memory(png.bytes()).unwrap().to_rgba8().dimensions(), (1200, 630));
            png
        };
        let standard = cx.update(|_, app| preview(app));
        let style = cx.debug_bounds("card-style").unwrap().center();
        cx.simulate_click(style, Default::default());
        cx.run_until_parked();
        let image = cx.update(|_, app| {
            assert!(view.read(app).card.pose.is_some());
            preview(app)
        });
        // Salty moves on the screen, over a preview in the screen's own pixels. The image to share stays as it is.
        let motion = cx.update(|_, app| view.read(app).card.motion.unwrap());
        cx.update(|w, app| {
            w.activate_window();
            let card = &view.read(app).card;
            let size = card.preview.as_ref().unwrap().size(0);
            assert_eq!((size.width.0 as u32, size.height.0 as u32), basalt_desktop::card::screen_size(card.zoom));
        });
        cx.background_executor.advance_clock(motion.delay());
        cx.run_until_parked();
        cx.update(|_, app| {
            assert_ne!(view.read(app).card.motion, Some(motion));
            assert_eq!(preview(app).bytes(), image.bytes());
        });
        let (close, face) = (cx.debug_bounds("close-card").unwrap(), cx.debug_bounds("card-style").unwrap());
        assert!(close.bottom() < face.top());
        assert_ne!(standard.bytes(), image.bytes());
        let copy = cx.debug_bounds("copy-card").unwrap().center();
        cx.simulate_click(copy, Default::default());
        cx.update(|_, app| {
            let item = app.read_from_clipboard().unwrap();
            assert!(matches!(item.entries(),[ClipboardEntry::Image(png)] if png.bytes()==image.bytes()));
        });
        cx.update(|_, app| assert!(view.read(app).card.copied.is_some()));
        cx.background_executor.advance_clock(std::time::Duration::from_millis(1501));
        cx.run_until_parked();
        cx.update(|_, app| assert!(view.read(app).card.copied.is_none()));
        let path = std::env::temp_dir().join(format!(
            "basalt-card-{}-{}.png",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        for save in [false, true] {
            let button = cx.debug_bounds("save-card").unwrap().center();
            cx.simulate_click(button, Default::default());
            assert!(cx.did_prompt_for_new_path());
            cx.simulate_new_path_selection(|_| save.then(|| path.clone()));
            cx.run_until_parked();
            assert_eq!(path.exists(), save);
        }
        assert_eq!(std::fs::read(&path).unwrap(), image.bytes());
        std::fs::remove_file(path).unwrap();
        cx.simulate_click(style, Default::default());
        cx.run_until_parked();
        cx.update(|_, app| {
            assert!(view.read(app).card.pose.is_none());
            assert_ne!(image.bytes(), preview(app).bytes());
        });
        for action in ["escape", "close-card", "outside", "again-card"] {
            cx.update(|w, app| {
                view.update(app, |ui, cx| {
                    ui.s.modal = Some("bench-result".into());
                    ui.card.png = Some(image.clone());
                    ui.sync(w, cx);
                })
            });
            cx.run_until_parked();
            match action {
                "escape" => cx.simulate_keystrokes("escape"),
                "outside" => cx.simulate_click(gpui::point(gpui::px(100.), gpui::px(80.)), Default::default()),
                id => {
                    let pos = cx.debug_bounds(id).unwrap().center();
                    cx.simulate_click(pos, Default::default())
                }
            }
            cx.run_until_parked();
            cx.update(|_, app| {
                let ui = view.read(app);
                assert!(ui.card.png.is_none(), "{action}");
                assert_eq!(ui.s.modal.as_deref(), (action == "again-card").then_some("bench-check"));
                assert_eq!(ui.s.page, Page::Models);
            });
        }
    }
}

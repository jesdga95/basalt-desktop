use super::{shell::*, *};
use basalt_desktop::card;

#[derive(Default)]
pub struct Card {
    view: Option<wry::WebView>,
    task: Option<Task<()>>,
    png: Option<Arc<Image>>,
    note: String,
    pose: Option<usize>,
    last: Option<usize>,
}
impl Desktop {
    pub fn sync_card(&mut self, w: &mut Window, cx: &mut Cx) {
        if self.s.modal.as_deref() != Some("bench-result") {
            self.card = Card::default();
        } else if self.card.task.is_none() && self.card.png.is_none() && self.card.note.is_empty() {
            self.draw_card(w, cx);
        }
    }
    fn draw_card(&mut self, w: &mut Window, cx: &mut Cx) {
        let (tx, rx) = async_channel::bounded(1);
        self.card.note.clear();
        self.card.png = None;
        let view = card::builder(&self.s.bench.result, self.card.pose, tx.clone()).build_as_child(w);
        match view {
            Ok(view) => self.card.view = Some(view),
            Err(e) => {
                self.card.note = e.to_string();
                cx.notify();
                return;
            }
        }
        self.card.task = Some(cx.spawn(async move |this, cx| {
            let timer = cx.background_executor().spawn(async move {
                Timer::after(std::time::Duration::from_secs(15)).await;
                let _ = tx.try_send("The card took too long to draw.".into());
            });
            let result = rx.recv().await.unwrap_or_default();
            drop(timer);
            let _ = this.update(cx, |ui, cx| {
                ui.card.view = None;
                ui.card.png = attachments::image_data(&result);
                if ui.card.png.is_none() {
                    ui.card.note = format!("Could not draw the card. {}", result.chars().take(180).collect::<String>());
                }
                cx.notify();
            });
        }));
        cx.notify()
    }
    fn save_card(&self, image: Arc<Image>, cx: &mut Cx) {
        let model = text(&self.s.bench.result["model"]).to_ascii_lowercase();
        let slug =
            model.split(|c: char| !c.is_ascii_alphanumeric()).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("-");
        let style = if self.card.pose.is_some() { "-salty" } else { "" };
        let name = format!("basalt-{}{style}.png", if slug.is_empty() { "card" } else { &slug });
        let dir = std::env::home_dir().unwrap_or_default().join("Downloads");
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
    pub fn card_dialog(&self, cx: &Cx) -> (String, Div) {
        let mut body = section();
        let mut buttons = row().gap(px(10.)).justify_end().child(button(cx, "Run again", State::prepare_benchmark));
        if let Some(image) = self.card.png.clone() {
            body = body.child(img(image.clone()).w_full().h(px(458.)).object_fit(ObjectFit::Contain));
            let copy = image.clone();
            buttons = buttons
                .child(
                    control("copy", "Copy image")
                        .id("copy-card")
                        .debug_selector(|| "copy-card".into())
                        .cursor_pointer()
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_image(&copy));
                            ui.card.note = "Copied".into();
                            cx.notify();
                        })),
                )
                .child(
                    control("down", "Save")
                        .id("save-card")
                        .debug_selector(|| "save-card".into())
                        .cursor_pointer()
                        .on_click(cx.listener(move |ui, _, _, cx| ui.save_card(image.clone(), cx))),
                );
        } else if self.card.note.is_empty() {
            body = body.child(label("Drawing the card…", 14., SOFT));
        }
        if self.card.view.is_none() {
            buttons = buttons.child(control("", "Switch style").id("card-style").cursor_pointer().on_click(
                cx.listener(|ui, _, w, cx| {
                    if ui.card.pose.take().is_none() {
                        ui.card.last = Some(card::next_pose(ui.card.last));
                        ui.card.pose = ui.card.last;
                    }
                    ui.draw_card(w, cx);
                }),
            ));
        }
        body = body.child(buttons);
        if !self.card.note.is_empty() {
            body = body.child(label(self.card.note.clone(), 14., SOFT));
        }
        ("Benchmark".into(), body)
    }
}

#[cfg(test)]
mod tests {
    use super::{Page, attachments, json, window_tests};
    use gpui::{ClipboardEntry, TestAppContext};
    #[gpui::test]
    fn export_and_cancel_use_the_rendered_png(cx: &mut TestAppContext) {
        let (view, cx) = window_tests::window(cx, Page::Models);
        let image=attachments::image_data("data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=").unwrap();
        cx.update(|w, app| {
            view.update(app, |ui, cx| {
                ui.s.modal = Some("bench-result".into());
                ui.s.bench.result = json!({"model":"Fixture"});
                ui.card.png = Some(image.clone());
                ui.sync(w, cx);
            })
        });
        cx.run_until_parked();
        let copy = cx.debug_bounds("copy-card").unwrap().center();
        cx.simulate_click(copy, Default::default());
        cx.update(|_, app| {
            let item = app.read_from_clipboard().unwrap();
            assert!(matches!(item.entries(),[ClipboardEntry::Image(png)] if png.bytes()==image.bytes()));
        });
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
        cx.simulate_keystrokes("escape");
        cx.update(|_, app| assert!(view.read(app).card.png.is_none()));
    }
}

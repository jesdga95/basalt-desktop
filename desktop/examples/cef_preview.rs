//! GPUI sink for the optional Linux CEF probe. See tools/browser-cef.
use gpui::{prelude::*, *};
use std::{io::Read, sync::Arc};

#[derive(Default)]
struct Preview(Option<Arc<RenderImage>>);

impl Render for Preview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .when_some(self.0.clone(), |d, frame| d.child(img(frame).size_full().object_fit(ObjectFit::Contain)))
    }
}

fn main() {
    let (tx, rx) = async_channel::bounded(1);
    std::thread::spawn(move || {
        let mut input = std::io::stdin().lock();
        loop {
            let mut data = vec![0u8; 960 * 540 * 4];
            if input.read_exact(&mut data).is_err() {
                break;
            }
            let Some(pixels) = ::image::RgbaImage::from_raw(960, 540, data) else { break };
            if tx.send_blocking(::image::Frame::new(pixels)).is_err() {
                break;
            }
        }
    });
    gpui_platform::application().run(move |cx: &mut App| {
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let window = cx.open_window(WindowOptions::default(), move |_, cx| {
            cx.new(|cx: &mut Context<Preview>| {
                cx.spawn(async move |this, cx| {
                    while let Ok(frame) = rx.recv().await {
                        if this
                            .update(cx, |view, cx| {
                                view.0 = Some(Arc::new(RenderImage::new([frame])));
                                cx.notify();
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                    cx.update(|cx| cx.quit());
                })
                .detach();
                Preview::default()
            })
        });
        cx.spawn(async move |cx| {
            if let Err(e) = window.await {
                eprintln!("Could not open CEF preview window. {e}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
}

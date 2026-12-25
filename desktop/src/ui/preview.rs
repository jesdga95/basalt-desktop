use super::*;
use std::{cell::RefCell, rc::Rc};
use wry::{
    Rect, WebView,
    dpi::{LogicalPosition, LogicalSize},
};
#[derive(Default)]
pub struct Preview {
    view: Option<WebView>,
    key: Option<u64>,
    /// The zoom the page is shown at.
    zoom: f32,
}
pub type Slot = Rc<RefCell<Preview>>;
fn active(s: &State) -> bool {
    s.page == Page::Chat
        && s.panel == Panel::Files
        && matches!(s.modal.as_deref(), None | Some("chat-options"))
        && s.data("preview-html").is_string()
        && !s.data("viewer")["too_large"].as_bool().unwrap_or(false)
        && html(s)
        && s.data("view-source") != true
}
pub fn html(s: &State) -> bool {
    basalt_desktop::html::page(s.field("view-path"))
}
fn rect(bounds: Bounds<Pixels>) -> Rect {
    Rect {
        position: LogicalPosition::new(f64::from(bounds.origin.x), f64::from(bounds.origin.y)).into(),
        size: LogicalSize::new(f64::from(bounds.size.width), f64::from(bounds.size.height)).into(),
    }
}
impl Desktop {
    pub fn reconcile_preview(&self) {
        if !active(&self.s) {
            *self.preview.borrow_mut() = Preview::default();
        }
    }
    pub fn preview_area(&self, cx: &Cx) -> Div {
        let slot = self.preview.clone();
        let weak = cx.weak_entity();
        let key = self.s.project.viewer_generation;
        let needs_load = slot.borrow().key.as_ref() != Some(&key);
        let body = needs_load.then(|| text(self.s.data("preview-html")).to_owned());
        if !active(&self.s) {
            return label("Preparing preview…", 14., shell::SOFT).flex_1();
        }
        div().flex_1().min_h_0().w_full().child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, app| {
                    let mut state = slot.borrow_mut();
                    let result = if let Some(body) = body {
                        *state = Preview::default();
                        basalt_desktop::web_preview::builder(&body)
                            .with_bounds(rect(bounds))
                            .build_as_child(window)
                            .map(|view| {
                                state.key = Some(key);
                                state.view = Some(view);
                            })
                    } else if let Some(view) = &state.view {
                        view.set_bounds(rect(bounds))
                    } else {
                        return;
                    };
                    // the page is a system view and does not follow the app's own lengths
                    let zoom = zoom::factor();
                    let result = result.and_then(|()| match &state.view {
                        Some(view) if state.zoom != zoom => view.zoom(f64::from(zoom)),
                        _ => Ok(()),
                    });
                    state.zoom = zoom;
                    if let Err(e) = result {
                        window.defer(app, move |w, app| {
                            let _ = weak.update(app, |ui, cx| {
                                ui.s.error = format!("Unable to open the HTML preview. {e}");
                                ui.s.cache.insert("view-source".into(), json!(true));
                                ui.sync(w, cx);
                            });
                        });
                    }
                },
            )
            .size_full(),
        )
    }
}

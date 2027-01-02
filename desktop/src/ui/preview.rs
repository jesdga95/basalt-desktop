use super::*;
use basalt_desktop::web_preview::Preview;
use std::{cell::RefCell, rc::Rc};
use wry::{
    Rect,
    dpi::{LogicalPosition, LogicalSize},
};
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
        let key = self.s.project.preview_generation;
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
                    let page = body.as_deref().map(|body| (key, body));
                    let result = state.show(window, page, rect(bounds), zoom::factor());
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

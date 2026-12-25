//! His menu, and the switch that takes him off the text fields.
use super::super::{pages, shell::*, sidebar::menu_row};
use super::*;

const WIDTH: f32 = 200.;

impl Desktop {
    /// Above him, wherever he is.
    pub(in super::super) fn buddy_menu(&self, window: &Window, cx: &Cx) -> Option<impl IntoElement + use<>> {
        let (place, head) = self.buddy.as_ref()?.read(cx).head(window)?;
        let entry = |id: &'static str, symbol: &'static str, title: &'static str, on: bool| {
            menu_row(symbol)
                .debug_selector(move || id.into())
                .child(label(title, 14., 0xe9eaec).flex_1())
                .when(on, |d| d.child(icon("check").size(px(16.)).text_color(rgb(ACCENT))))
        };
        let shows = !self.s.buddy.hidden;
        let mut menu = col().gap(px(1.));
        if place == Place::Panel {
            let row = entry("buddy-shows", "eye", "On the text fields", shows);
            menu = menu.child(action(cx, "buddy-shows", row, State::toggle_buddy));
        } else {
            if place == Place::Main {
                menu = menu.child(action(cx, "buddy-ask", entry("buddy-ask", "hex", "Ask Salty", false), |s| {
                    s.modal = None;
                    s.show_panel(Panel::Salty);
                }));
            }
            let still = entry("buddy-still", "pause", "Stay put", self.s.buddy.still);
            menu = menu.child(action(cx, "buddy-still", still, State::toggle_buddy_still));
            menu = menu.child(action(cx, "buddy-hide", entry("buddy-hide", "x", "Hide", false), State::toggle_buddy));
        }
        let left = (head.x - px(WIDTH / 2.)).min(window.viewport_size().width - px(WIDTH + 12.)).max(px(12.));
        let bottom = window.viewport_size().height - head.y + px(8.);
        let menu = overlays::popover(menu, cx).w(px(WIDTH)).measure("buddy-menu", cx);
        Some(deferred(div().absolute().left(left).bottom(bottom).child(menu)))
    }
    pub(in super::super) fn buddy_setting(&self, cx: &Cx) -> impl IntoElement + use<> {
        action(
            cx,
            "buddy-setting",
            pages::card_foot()
                .measure("buddy-setting", cx)
                .child(pages::line_text("Salty on the text fields", "Shows what a chat is doing"))
                .child(toggle_switch(!self.s.buddy.hidden, false)),
            State::toggle_buddy,
        )
    }
}
impl Buddy {
    /// Where he is and the top of his head, for what opens above him.
    fn head(&self, window: &Window) -> Option<(Place, Point<Pixels>)> {
        let scale = zoom::density(window);
        let top = self.y - (TALL as f32 + 4. - self.sink) * self.k as f32;
        self.place.map(|place| (place, point(px(self.x / scale), px(top / scale))))
    }
}

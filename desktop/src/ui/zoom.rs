//! The zoom of the whole window. Every length in the UI is a plain number in the app's own units, and `px` turns it
//! into the window's pixels at the current zoom. A length read back from the window goes through `length` first.
use super::Desktop;
use basalt_desktop::zoom::Zoom;
use gpui::{Pixels, Window, point};
use std::cell::Cell;

thread_local! {
    static FACTOR: Cell<f32> = const { Cell::new(1.) };
}

/// The window's pixels for `value` of the app's units.
pub(super) fn px(value: f32) -> Pixels {
    gpui::px(value * factor())
}
/// The app's units for a length in the window's pixels.
pub(super) fn length(value: Pixels) -> f32 {
    f32::from(value) / factor()
}
pub(super) fn factor() -> f32 {
    FACTOR.get()
}
/// The screen's own pixels to one of the app's units, for what is drawn on whole ones.
pub(super) fn density(window: &Window) -> f32 {
    window.scale_factor() * factor()
}
/// The macOS window buttons, centered in the top bar.
pub(super) fn window_buttons() -> gpui::Point<Pixels> {
    point(gpui::px(18.), px(26.) - gpui::px(6.))
}
/// The space for them to the left of what stands beside them. They keep their size at every zoom.
pub(super) fn beside_buttons(value: f32) -> Pixels {
    px(value).max(gpui::px(value))
}

/// The least room a page needs, in the app's units. With less, the buttons at the right edge leave the window.
const LEAST: (f32, f32) = (640., 420.);

impl Desktop {
    /// Draw at the zoom the state asks for, as far as the window has room for it.
    pub(super) fn sync_zoom(&mut self, w: &mut Window) {
        let view = w.viewport_size();
        let room = (f32::from(view.width) / LEAST.0).min(f32::from(view.height) / LEAST.1);
        self.s.zoom_room = Some((room * 100.) as u32);
        let Zoom(percent) = self.s.shown_zoom();
        let wanted = percent as f32 / 100.;
        if factor() == wanted {
            return;
        }
        FACTOR.set(wanted);
        w.set_rem_size(px(16.));
        #[cfg(target_os = "macos")]
        w.set_traffic_light_position(window_buttons());
    }
}

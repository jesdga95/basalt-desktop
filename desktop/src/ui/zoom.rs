//! The zoom of the whole window. Every length in the UI is a plain number in the app's own units, and `px` turns it
//! into the window's pixels at the current zoom. A length read back from the window goes through `length` first.
use super::{Cx, Desktop};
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

impl Desktop {
    /// Draw at the zoom the state asks for.
    pub(super) fn sync_zoom(&self, w: &mut Window, cx: &mut Cx) {
        let Zoom(percent) = self.s.zoom;
        let wanted = percent as f32 / 100.;
        if factor() == wanted {
            return;
        }
        FACTOR.set(wanted);
        w.set_rem_size(px(16.));
        #[cfg(target_os = "macos")]
        w.set_traffic_light_position(window_buttons());
        // the inputs are views of their own
        w.refresh();
        cx.notify();
    }
}

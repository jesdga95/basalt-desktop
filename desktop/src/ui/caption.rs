//! Windows caption strip: Basalt draws its own title bar and Windows treats the marked areas as real caption
//! buttons (Snap Layouts, double-click to maximize, drag, Aero Snap). Linux windows with client-side decorations
//! draw the same strip and buttons; `linux_frame` gives them their behaviour.
//!
//! Every marked area also occludes: the window's root tracks focus and calls `prevent_default` on any mouse
//! down it can see, and GPUI then swallows `WM_NCLBUTTONDOWN` instead of letting Windows start the drag or
//! press the caption button.
use super::*;
use gpui::WindowControlArea;

pub(super) const STRIP_HEIGHT: f32 = 32.;
pub(super) const BUTTON_WIDTH: f32 = 46.;
const GLYPH: u32 = 0xc4c6ca;
const HOVER: u32 = 0xffffff14;
const DIVIDER: u32 = 0x2a2b2f;
const CLOSE: u32 = 0xc42b1c;

fn button(id: &'static str, glyph: &'static str, area: WindowControlArea) -> Div {
    let close = area == WindowControlArea::Close;
    let d = row();
    #[cfg(target_os = "linux")]
    let d = super::linux_frame::press(d, area);
    d.group(id)
        .debug_selector(|| id.to_string())
        .w(px(BUTTON_WIDTH))
        .h_full()
        .flex_none()
        .justify_center()
        .occlude()
        .window_control_area(area)
        .hover(move |d| d.bg(if close { rgb(CLOSE) } else { rgba(HOVER) }))
        .child(
            svg()
                .path(glyph)
                .size(px(10.))
                .text_color(rgb(GLYPH))
                .group_hover(id, move |s| s.text_color(rgb(0xffffff))),
        )
}

/// Minimize, maximize/restore and close, `height` tall: the full strip, or the page's own top bar.
pub(super) fn buttons(maximized: bool, height: f32) -> Div {
    row()
        .flex_none()
        .h(px(height))
        .child(button("caption-min", "cap-min", WindowControlArea::Min))
        .child(button("caption-max", if maximized { "cap-restore" } else { "cap-max" }, WindowControlArea::Max))
        .child(button("caption-close", "cap-close", WindowControlArea::Close))
}

/// Thin divider between a page's own top-right controls and the caption buttons.
pub(super) fn divider() -> Div {
    div().flex_none().w(px(1.)).h(px(20.)).bg(rgb(DIVIDER))
}

/// Standalone strip for pages without a top bar of their own.
pub(super) fn strip(maximized: bool, background: u32) -> Div {
    row()
        .debug_selector(|| "caption".into())
        .w_full()
        .h(px(STRIP_HEIGHT))
        .flex_none()
        .bg(rgb(background))
        .child(
            drag_area()
                .debug_selector(|| "caption-drag".into())
                .h_full()
                .flex_1()
                .occlude()
                .window_control_area(WindowControlArea::Drag),
        )
        .child(buttons(maximized, STRIP_HEIGHT))
}

#[cfg(not(target_os = "linux"))]
fn drag_area() -> Div {
    div()
}
#[cfg(target_os = "linux")]
fn drag_area() -> Div {
    super::linux_frame::drag(div())
}

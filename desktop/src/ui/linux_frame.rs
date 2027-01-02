//! Linux client-side decorations. When the compositor leaves the frame to the app (GNOME on Wayland draws no
//! server-side decorations), Basalt draws the same caption buttons as on Windows, moves the window from its
//! caption areas (double-click maximizes or restores, right-click opens the window menu) and resizes it from
//! thin bands along the free edges. With server-side decorations (X11, KDE) nothing extra is drawn.
use super::*;
use gpui::{CursorStyle, Decorations, ResizeEdge, Tiling, WindowControlArea};
use std::cell::Cell;

/// Resize band along each free edge, and the square at each free corner.
pub(super) const EDGE: f32 = 5.;
pub(super) const CORNER: f32 = 12.;

/// Window operations the frame asks the compositor for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Op {
    Minimize,
    Zoom,
    Close,
    Move,
    Resize(ResizeEdge),
    Menu,
}

thread_local! {
    /// Caption area that took the left press: a move starts only when that press drags.
    static DRAG_ARMED: Cell<bool> = const { Cell::new(false) };
    /// Caption button under the left press: it acts on release over the same button.
    static PRESSED: Cell<Option<WindowControlArea>> = const { Cell::new(None) };
}

/// The tiled edges when the app draws its own frame; None when the compositor draws it.
pub(super) fn client(window: &Window) -> Option<Tiling> {
    #[cfg(test)]
    if let Some(forced) = tests::FORCED.get() {
        return forced;
    }
    match window.window_decorations() {
        Decorations::Client { tiling } => Some(tiling),
        Decorations::Server => None,
    }
}

fn perform(op: Op, window: &mut Window, cx: &mut App, position: Point<Pixels>) {
    #[cfg(test)]
    {
        let _ = (window, cx, position);
        tests::OPS.with_borrow_mut(|ops| ops.push(op));
    }
    #[cfg(not(test))]
    match op {
        Op::Minimize => window.minimize_window(),
        Op::Zoom => window.zoom_window(),
        Op::Close if super::may_close(window, cx) => window.remove_window(),
        Op::Close => {}
        Op::Move => window.start_window_move(),
        Op::Resize(edge) => window.start_window_resize(edge),
        Op::Menu => window.show_window_menu(position),
    }
}

/// Caption area behaviour: drag moves, double-click maximizes or restores, right-click opens the window menu.
pub(super) fn drag(d: Div) -> Div {
    d.on_mouse_down(MouseButton::Left, |e, w, cx| {
        DRAG_ARMED.set(e.click_count < 2);
        if e.click_count == 2 {
            perform(Op::Zoom, w, cx, e.position)
        }
    })
    .on_mouse_move(|e, w, cx| {
        if DRAG_ARMED.get() && e.pressed_button == Some(MouseButton::Left) {
            DRAG_ARMED.set(false);
            perform(Op::Move, w, cx, e.position)
        }
    })
    .on_mouse_up(MouseButton::Left, |_, _, _| DRAG_ARMED.set(false))
    .on_mouse_up_out(MouseButton::Left, |_, _, _| DRAG_ARMED.set(false))
    .on_mouse_down(MouseButton::Right, |e, w, cx| perform(Op::Menu, w, cx, e.position))
}

/// Caption button behaviour: press and release over the same button.
pub(super) fn press(d: Div, area: WindowControlArea) -> Div {
    let op = match area {
        WindowControlArea::Min => Op::Minimize,
        WindowControlArea::Max => Op::Zoom,
        _ => Op::Close,
    };
    d.on_mouse_down(MouseButton::Left, move |_, _, _| PRESSED.set(Some(area)))
        .on_mouse_up(MouseButton::Left, move |e, w, cx| {
            if PRESSED.take() == Some(area) {
                perform(op, w, cx, e.position)
            }
        })
        .on_mouse_up_out(MouseButton::Left, move |_, _, _| {
            if PRESSED.get() == Some(area) {
                PRESSED.set(None)
            }
        })
}

fn cursor(edge: ResizeEdge) -> CursorStyle {
    match edge {
        ResizeEdge::Top | ResizeEdge::Bottom => CursorStyle::ResizeUpDown,
        ResizeEdge::Left | ResizeEdge::Right => CursorStyle::ResizeLeftRight,
        ResizeEdge::TopLeft | ResizeEdge::BottomRight => CursorStyle::ResizeUpLeftDownRight,
        ResizeEdge::TopRight | ResizeEdge::BottomLeft => CursorStyle::ResizeUpRightDownLeft,
    }
}

fn name(edge: ResizeEdge) -> &'static str {
    match edge {
        ResizeEdge::Top => "resize-top",
        ResizeEdge::Bottom => "resize-bottom",
        ResizeEdge::Left => "resize-left",
        ResizeEdge::Right => "resize-right",
        ResizeEdge::TopLeft => "resize-top-left",
        ResizeEdge::TopRight => "resize-top-right",
        ResizeEdge::BottomLeft => "resize-bottom-left",
        ResizeEdge::BottomRight => "resize-bottom-right",
    }
}

/// The edges and corners the user can resize from: none while maximized or fullscreen, and never a tiled side.
pub(super) fn resize_edges(tiling: Tiling, maximized: bool) -> Vec<ResizeEdge> {
    if maximized {
        return vec![];
    }
    let (t, b, l, r) = (!tiling.top, !tiling.bottom, !tiling.left, !tiling.right);
    [
        (t, ResizeEdge::Top),
        (b, ResizeEdge::Bottom),
        (l, ResizeEdge::Left),
        (r, ResizeEdge::Right),
        (t && l, ResizeEdge::TopLeft),
        (t && r, ResizeEdge::TopRight),
        (b && l, ResizeEdge::BottomLeft),
        (b && r, ResizeEdge::BottomRight),
    ]
    .into_iter()
    .filter_map(|(free, edge)| free.then_some(edge))
    .collect()
}

/// Invisible resize bands laid over the window's free edges. Corners come last so they sit on top of the edges.
pub(super) fn edges(window: &Window) -> Option<Div> {
    let tiling = client(window)?;
    let edges = resize_edges(tiling, window.is_maximized() || window.is_fullscreen());
    if edges.is_empty() {
        return None;
    }
    // the same at every zoom: a larger corner would cover the close button
    let (edge, corner) = (gpui::px(EDGE), gpui::px(CORNER));
    Some(div().absolute().inset_0().children(edges.into_iter().map(move |e| {
        let d = div().absolute().debug_selector(move || name(e).into());
        let d = match e {
            ResizeEdge::Top => d.top_0().left_0().w_full().h(edge),
            ResizeEdge::Bottom => d.bottom_0().left_0().w_full().h(edge),
            ResizeEdge::Left => d.top_0().left_0().h_full().w(edge),
            ResizeEdge::Right => d.top_0().right_0().h_full().w(edge),
            ResizeEdge::TopLeft => d.top_0().left_0().size(corner),
            ResizeEdge::TopRight => d.top_0().right_0().size(corner),
            ResizeEdge::BottomLeft => d.bottom_0().left_0().size(corner),
            ResizeEdge::BottomRight => d.bottom_0().right_0().size(corner),
        };
        d.occlude()
            .cursor(cursor(e))
            .on_mouse_down(MouseButton::Left, move |ev, w, cx| perform(Op::Resize(e), w, cx, ev.position))
    })))
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use std::cell::RefCell;
    thread_local! {
        /// Decorations the frame reports in tests: test windows always report server-side ones.
        pub(in super::super) static FORCED: Cell<Option<Option<Tiling>>> = const { Cell::new(None) };
        pub(in super::super) static OPS: RefCell<Vec<Op>> = const { RefCell::new(Vec::new()) };
    }
}

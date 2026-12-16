use super::caption::{BUTTON_WIDTH, STRIP_HEIGHT};
use super::linux_frame::{self, CORNER, EDGE, Op, tests::*};
use super::window_tests::window;
use super::{Page, caption};
use gpui::{
    Context, IntoElement, Modifiers, MouseButton, MouseDownEvent, Render, ResizeEdge, TestAppContext, Tiling,
    VisualTestContext, Window, px,
};

/// Reports client-side decorations with `tiling` (None = server-side) for the test's windows.
fn decorations(tiling: Option<Tiling>) {
    FORCED.set(Some(tiling));
    OPS.with_borrow_mut(Vec::clear);
}
fn ops() -> Vec<Op> {
    OPS.with_borrow_mut(std::mem::take)
}
fn none() -> Modifiers {
    Modifiers::none()
}

struct Strip;
impl Render for Strip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        caption::strip(false, 0x0f1011)
    }
}

#[gpui::test]
fn caption_buttons_minimize_maximize_and_close(cx: &mut TestAppContext) {
    decorations(Some(Tiling::default()));
    let (_, cx) = cx.add_window_view(|_, _| Strip);
    cx.run_until_parked();
    for (id, op) in [("caption-min", Op::Minimize), ("caption-max", Op::Zoom), ("caption-close", Op::Close)] {
        let b = cx.debug_bounds(id).expect(id);
        assert_eq!((b.size.width, b.size.height), (px(BUTTON_WIDTH), px(STRIP_HEIGHT)), "{id}");
        cx.simulate_click(b.center(), none());
        assert_eq!(ops(), [op], "{id}");
    }
    // A press that leaves the button before release does nothing, and never reaches the drag area behind it.
    let close = cx.debug_bounds("caption-close").unwrap();
    let drag = cx.debug_bounds("caption-drag").unwrap();
    cx.simulate_mouse_down(close.center(), MouseButton::Left, none());
    cx.simulate_mouse_move(drag.center(), MouseButton::Left, none());
    cx.simulate_mouse_up(drag.center(), MouseButton::Left, none());
    assert_eq!(ops(), []);
}

#[gpui::test]
fn caption_drag_moves_and_double_click_maximizes(cx: &mut TestAppContext) {
    decorations(Some(Tiling::default()));
    let (_, cx) = cx.add_window_view(|_, _| Strip);
    cx.run_until_parked();
    let at = cx.debug_bounds("caption-drag").expect("drag area").center();
    // A click without movement moves nothing.
    cx.simulate_click(at, none());
    cx.simulate_mouse_move(at, None, none());
    assert_eq!(ops(), []);
    // Press and drag starts the compositor move once.
    cx.simulate_mouse_down(at, MouseButton::Left, none());
    cx.simulate_mouse_move(at + gpui::point(px(4.), px(0.)), MouseButton::Left, none());
    cx.simulate_mouse_move(at + gpui::point(px(8.), px(0.)), MouseButton::Left, none());
    cx.simulate_mouse_up(at, MouseButton::Left, none());
    assert_eq!(ops(), [Op::Move]);
    // Double-click toggles maximize.
    cx.simulate_click(at, none());
    cx.simulate_event(MouseDownEvent {
        position: at,
        modifiers: none(),
        button: MouseButton::Left,
        click_count: 2,
        first_mouse: false,
    });
    cx.simulate_mouse_up(at, MouseButton::Left, none());
    assert_eq!(ops(), [Op::Zoom]);
    // Right-click opens the window menu.
    cx.simulate_mouse_down(at, MouseButton::Right, none());
    assert_eq!(ops(), [Op::Menu]);
}

fn edge_ids(cx: &mut VisualTestContext) -> Vec<&'static str> {
    [
        "resize-top",
        "resize-bottom",
        "resize-left",
        "resize-right",
        "resize-top-left",
        "resize-top-right",
        "resize-bottom-left",
        "resize-bottom-right",
    ]
    .into_iter()
    .filter(|id| cx.debug_bounds(id).is_some())
    .collect()
}

#[gpui::test]
fn welcome_pages_get_the_strip_and_resize_edges_with_client_decorations(cx: &mut TestAppContext) {
    decorations(Some(Tiling::default()));
    let (_, cx) = window(cx, Page::Welcome);
    let strip = cx.debug_bounds("caption").expect("caption strip");
    assert_eq!((strip.origin.y, strip.size.height), (px(0.), px(STRIP_HEIGHT)));
    let close = cx.debug_bounds("caption-close").expect("close");
    assert_eq!(close.right(), strip.right());
    assert_eq!(edge_ids(cx).len(), 8);
    let size = cx.update(|w, _| w.viewport_size());
    let top = cx.debug_bounds("resize-top").unwrap();
    assert_eq!((top.origin.y, top.size.width, top.size.height), (px(0.), size.width, px(EDGE)));
    let corner = cx.debug_bounds("resize-bottom-right").unwrap();
    assert_eq!((corner.right(), corner.bottom(), corner.size.width), (size.width, size.height, px(CORNER)));
    // The resize band wins over the caption buttons under it, the button below the band still works.
    cx.simulate_mouse_down(gpui::point(close.center().x, px(1.)), MouseButton::Left, none());
    cx.simulate_mouse_up(gpui::point(close.center().x, px(1.)), MouseButton::Left, none());
    assert_eq!(ops(), [Op::Resize(ResizeEdge::Top)]);
    cx.simulate_click(close.center(), none());
    assert_eq!(ops(), [Op::Close]);
}

#[gpui::test]
fn shell_top_bar_carries_the_caption_buttons_with_client_decorations(cx: &mut TestAppContext) {
    decorations(Some(Tiling::default()));
    let (_, cx) = window(cx, Page::Chat);
    assert!(cx.debug_bounds("caption").is_none(), "no extra strip above the top bar");
    let top = cx.debug_bounds("top").expect("top bar");
    for id in ["caption-min", "caption-max", "caption-close"] {
        let b = cx.debug_bounds(id).expect(id);
        assert_eq!((b.size.width, b.size.height), (px(BUTTON_WIDTH), px(52.)), "{id}");
    }
    assert_eq!(cx.debug_bounds("caption-close").unwrap().right(), top.right());
    // Dragging the bar moves the window.
    let at = gpui::point(top.center().x - px(200.), top.center().y);
    cx.simulate_mouse_down(at, MouseButton::Left, none());
    cx.simulate_mouse_move(at + gpui::point(px(6.), px(0.)), MouseButton::Left, none());
    cx.simulate_mouse_up(at, MouseButton::Left, none());
    assert_eq!(ops(), [Op::Move]);
}

#[gpui::test]
fn server_decorations_draw_nothing_extra(cx: &mut TestAppContext) {
    decorations(None);
    for page in [Page::Welcome, Page::Chat] {
        let (_, cx) = window(cx, page);
        assert!(cx.debug_bounds("caption").is_none(), "{page:?}");
        assert!(cx.debug_bounds("caption-close").is_none(), "{page:?}");
        assert_eq!(edge_ids(cx), Vec::<&str>::new(), "{page:?}");
    }
}

#[gpui::test]
fn tiled_sides_get_no_resize_band(cx: &mut TestAppContext) {
    decorations(Some(Tiling { left: true, top: true, bottom: true, right: false }));
    let (_, cx) = window(cx, Page::Welcome);
    assert_eq!(edge_ids(cx), ["resize-right"]);
    assert!(cx.debug_bounds("caption-close").is_some(), "tiled windows keep their buttons");
}

#[test]
fn resize_edges_follow_tiling_and_maximize() {
    assert_eq!(linux_frame::resize_edges(Tiling::default(), false).len(), 8);
    assert_eq!(linux_frame::resize_edges(Tiling::default(), true), []);
    assert_eq!(linux_frame::resize_edges(Tiling::tiled(), false), []);
    let left_half = Tiling { left: true, top: true, bottom: true, right: false };
    assert_eq!(linux_frame::resize_edges(left_half, false), [ResizeEdge::Right]);
}

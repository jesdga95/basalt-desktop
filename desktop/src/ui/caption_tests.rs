use super::caption::{self, BUTTON_WIDTH, STRIP_HEIGHT};
use gpui::{Context, IntoElement, Render, TestAppContext, Window, px};

#[test]
fn main_window_titlebar_is_transparent_and_basalt_draws_the_caption_buttons() {
    let titlebar = super::launch::main_titlebar();
    assert_eq!(titlebar.title.as_ref().map(|title| title.as_str()), Some("Basalt"));
    // Windows: the strip below replaces the hidden native caption. Mac and Linux keep the transparent bar.
    assert!(titlebar.appears_transparent);
    assert_eq!(titlebar.traffic_light_position, Some(gpui::point(px(18.), px(20.))));
}

struct Strip(bool);
impl Render for Strip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        caption::strip(self.0, 0x0f1011)
    }
}

#[gpui::test]
fn caption_strip_has_drag_area_and_three_46px_buttons(cx: &mut TestAppContext) {
    let (_, cx) = cx.add_window_view(|_, _| Strip(false));
    cx.run_until_parked();
    let strip = cx.debug_bounds("caption").expect("caption strip");
    assert_eq!(strip.size.height, px(STRIP_HEIGHT));
    let drag = cx.debug_bounds("caption-drag").expect("drag area");
    let (min, max, close) = ["caption-min", "caption-max", "caption-close"]
        .map(|id| {
            let b = cx.debug_bounds(id).expect(id);
            assert_eq!((b.size.width, b.size.height), (px(BUTTON_WIDTH), px(STRIP_HEIGHT)), "{id}");
            b
        })
        .into();
    // Drag fills the left, the buttons sit flush right in minimize, maximize, close order.
    assert_eq!(drag.origin.x, strip.origin.x);
    assert_eq!(drag.right(), min.origin.x);
    assert_eq!(min.right(), max.origin.x);
    assert_eq!(max.right(), close.origin.x);
    assert_eq!(close.right(), strip.right());
}

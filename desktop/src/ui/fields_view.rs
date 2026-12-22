//! Shared value menus for settings fields and compact inline preferences.
use super::{shell::*, *};
pub(super) const DIM: u32 = 0x74777e;
pub(super) const FIELD: u32 = 0x1e1f23;
pub(super) fn word(value: impl Into<SharedString>, size: f32, color: u32) -> Div {
    label(value, size, color).line_height(px(size * 1.55))
}
pub(super) struct Choice {
    pub key: String,
    pub label: String,
    pub hint: String,
    pub picked: bool,
    pub disabled: bool,
}
impl Choice {
    pub fn new(key: impl Into<String>, label: impl Into<String>, hint: impl Into<String>, picked: bool) -> Self {
        Self { key: key.into(), label: label.into(), hint: hint.into(), picked, disabled: false }
    }
}
pub(super) fn chevron() -> impl IntoElement {
    canvas(
        |_, _, _| (),
        |bounds, _, window, _| {
            let points = [(3., 4.5), (6., 7.5), (9., 4.5)].map(|(x, y)| bounds.origin + point(px(x), px(y)));
            steps::stroke(window, &points, 1.4, rgb(SOFT), false);
        },
    )
    .size(px(12.))
    .flex_none()
}
fn choice_row(c: &Choice, compact: bool, tight: bool) -> Div {
    let mut desc = col()
        .min_w_0()
        .flex_1()
        .gap(px(1.))
        .when(tight, |d| d.flex_row().items_center().justify_between().gap(px(12.)))
        .child(
            word(c.label.clone(), if compact { 13. } else { 14. }, if compact && !c.picked { SOFT } else { FG })
                .truncate(),
        );
    if !compact {
        desc = desc.child(word(c.hint.clone(), 12., DIM).truncate())
    }
    row()
        .items_start()
        .flex_none()
        .w_full()
        .when(compact, |d| d.h(px(32.5)))
        .px(px(if compact { 6. } else { 8. }))
        .py(px(if compact {
            5.
        } else if tight {
            6.
        } else {
            7.
        }))
        .gap(px(8.))
        .rounded(px(4.))
        .child(
            div()
                .w(px(16.))
                .mt(px(3.))
                .flex_none()
                .when(c.picked, |d| d.child(icon("check").size(px(14.)).text_color(rgb(ACCENT)))),
        )
        .child(desc)
}
pub(super) struct Select {
    pub key: &'static str,
    pub id: &'static str,
    pub display: String,
    pub hint: String,
    pub items: Vec<Choice>,
}
impl Select {
    pub fn field(self, s: &State, cx: &Cx, compact: bool, choose: fn(&mut State, &str, &str)) -> Div {
        let Self { key, id, display, hint, items } = self;
        let open = s.data("field-menu") == key;
        let (height, width) = if compact {
            (30., if matches!(key, "models-sort" | "log-filter" | "request-filter") { 134. } else { 96. })
        } else {
            (36., 350.)
        };
        let face = row()
            .w_full()
            .h(px(height))
            .rounded(px(if compact { 6. } else { 8. }))
            .bg(rgb(if compact { HOVER } else { FIELD }))
            .hover(|d| d.bg(rgb(if compact { 0x303136 } else { HOVER })))
            .gap(px(if compact { 6. } else { 10. }))
            .px(px(if compact { 8. } else { 12. }))
            .child(
                word(display, if compact { 13. } else { 14. }, FG).min_w_0().truncate().when(compact, |d| d.flex_1()),
            )
            .when(!compact, |d| d.child(word(hint, 12., DIM).flex_1().min_w_0().text_right().truncate()))
            .child(chevron());
        let field = action(cx, id, face, move |s| {
            if open {
                s.cache.remove("field-menu");
            } else {
                s.cache.insert("field-menu".into(), json!(key));
            }
        })
        .debug_selector(move || id.into());
        let mut root = div().w(px(width)).h(px(height)).flex_none().relative().child(field);
        if open {
            let tight = key == "gpu" && items.len() > 2;
            let mut menu = col()
                .w(px(width))
                .max_h(px(if tight { 300. } else { 364. }))
                .bg(rgb(SIDE))
                .border_1()
                .border_color(rgb(HOVER))
                .p(px(4.))
                .rounded(px(6.))
                .shadow(vec![BoxShadow {
                    color: rgba(0x00000099).into(),
                    offset: point(px(0.), px(12.)),
                    blur_radius: px(28.),
                    spread_radius: px(0.),
                    inset: false,
                }])
                .occlude()
                .id(SharedString::from(format!("menu-{key}")))
                .overflow_y_scroll()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_down_out(cx.listener(move |ui, _, w, cx| {
                    if ui.s.data("field-menu") == key {
                        ui.s.cache.remove("field-menu");
                        ui.sync(w, cx)
                    }
                }));
            for (i, c) in items.into_iter().enumerate() {
                let face = choice_row(&c, compact, tight);
                if c.disabled {
                    menu = menu.child(face.opacity(0.45));
                    continue;
                }
                let name = SharedString::from(format!("{id}-choice-{i}"));
                menu = menu.child(
                    action(cx, name.clone(), face.hover(|d| d.bg(rgb(FIELD))), move |s| {
                        if key != "gpu" {
                            s.cache.remove("field-menu");
                        }
                        choose(s, key, &c.key)
                    })
                    .debug_selector(move || name.to_string()),
                );
            }
            let anchor = if compact { Anchor::TopRight } else { Anchor::TopLeft };
            root = root.child(
                div()
                    .absolute()
                    .top(px(height + if compact { 4. } else { 6. }))
                    .when(compact, |d| d.right_0())
                    .when(!compact, |d| d.left_0())
                    .child(deferred(
                        anchored()
                            .anchor(anchor)
                            .snap_to_window_with_margin(Edges::all(px(8.)))
                            .child(div().measure("ms-menu", cx).child(menu)),
                    )),
            );
        }
        root
    }
}

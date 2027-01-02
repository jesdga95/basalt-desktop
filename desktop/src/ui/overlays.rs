use super::{shell::*, *};

#[derive(Clone, PartialEq)]
struct Toast {
    message: String,
    error: bool,
}
impl Toast {
    fn current(s: &State) -> Option<Self> {
        let error = !s.error.is_empty();
        if !s.page.shell() || (s.modal.is_some() && !(error && s.config_dialog_open())) {
            return None;
        }
        let message = if error { &s.error } else { &s.notice };
        (!message.is_empty()).then(|| Self { message: message.clone(), error })
    }
}
#[derive(Default)]
pub struct Notifications {
    visible: Option<Toast>,
    timer: Option<Task<()>>,
}
impl Desktop {
    pub fn copy_text(&mut self, value: String, notice: &str, cx: &mut Cx) {
        cx.write_to_clipboard(ClipboardItem::new_string(value));
        self.s.notice = notice.into();
        // Restart the timer even when consecutive copies have the same message.
        if self.s.error.is_empty() {
            self.notifications.visible = None;
        }
        self.sync_toast(cx);
        cx.notify();
    }

    pub fn sync_toast(&mut self, cx: &mut Cx) {
        let current = Toast::current(&self.s);
        if self.notifications.visible == current {
            return;
        }
        self.notifications.visible = current.clone();
        self.notifications.timer = current.map(|toast| {
            let delay =
                cx.background_executor().timer(std::time::Duration::from_millis(if toast.error { 9000 } else { 2500 }));
            cx.spawn(async move |this, cx| {
                delay.await;
                let _ = this.update(cx, |ui, cx| {
                    if Toast::current(&ui.s).as_ref() == Some(&toast) {
                        ui.s.error.clear();
                        ui.s.notice.clear();
                        ui.notifications.visible = None;
                        cx.notify()
                    }
                });
            })
        });
    }
    pub fn toast_layer(&self, window: &Window, cx: &Cx) -> Div {
        let Some(t) = &self.notifications.visible else { return div() };
        let prefix = if t.error { "That did not work. " } else { "" };
        let message = format!("{prefix}{}", t.message);
        let runs = [(prefix, "BasaltMedium", FG), (t.message.as_str(), "Geist", SOFT)]
            .into_iter()
            .filter(|(part, _, _)| !part.is_empty())
            .map(|(part, face, color)| TextRun {
                len: part.len(),
                font: font(face),
                color: rgb(color).into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            })
            .collect();
        // A native web view composites above the GPUI layer.
        let right = if self.s.panel == Panel::Files
            && self.s.data("preview-html").is_string()
            && self.s.data("view-source") != true
        {
            super::panels::panel_width(&self.s, window, cx) + 20.
        } else {
            20.
        };
        div().absolute().right(px(right)).bottom(px(20.)).max_w(px(420.)).child(action(
            cx,
            "dismiss",
            div()
                .text_size(px(14.))
                .line_height(px(21.7))
                .child(StyledText::new(message).with_runs(runs))
                .debug_selector(|| "toast".into())
                .px(px(16.))
                .py(px(12.))
                .rounded(px(10.))
                .bg(rgb(0x1e1f23))
                .shadow_lg()
                .occlude(),
            |s| {
                s.error.clear();
                s.notice.clear()
            },
        ))
    }
}
// The shared popover dismisses on outside mouse-down. An open trigger must not
// queue another click for mouse-up after that dismissal has re-rendered it.
pub fn menu_trigger(
    cx: &Cx,
    id: impl Into<SharedString>,
    body: Div,
    open: bool,
    show: impl Fn(&mut State) + 'static,
) -> Stateful<Div> {
    let id = id.into();
    if open { body.measure(id.clone(), cx).id(id).cursor_pointer() } else { action(cx, id, body, show) }
}
/// The surface of every small menu.
pub fn popover_face() -> Div {
    col()
        .bg(rgb(0x1e1f23))
        .rounded(px(10.))
        .shadow(vec![BoxShadow {
            color: rgba(0x00000080).into(),
            offset: point(px(0.), px(12.)),
            blur_radius: px(40.),
            spread_radius: px(0.),
            inset: false,
        }])
        .p(px(6.))
        .occlude()
}
pub fn popover(content: Div, cx: &Cx) -> Div {
    popover_face()
        .w(px(300.))
        .max_w_full()
        .debug_selector(|| "popover".into())
        .on_mouse_down_out(cx.listener(|ui, _, w, cx| {
            ui.s.modal = None;
            ui.s.menu = false;
            ui.sync(w, cx)
        }))
        .child(content)
}
pub fn menu_option(symbol: &'static str, title: impl Into<SharedString>, hint: &'static str, selected: bool) -> Div {
    row()
        .items_start()
        .gap(px(12.))
        .px(px(12.))
        .py(px(10.))
        .rounded(px(8.))
        .when(selected, |d| d.bg(rgb(HOVER)))
        .hover(|d| d.bg(rgb(HOVER)))
        .child(icon(symbol).mt(px(2.)).size(px(16.)).text_color(rgb(0x84878e)))
        .child(
            col()
                .min_w_0()
                .child(label(title, 14., 0xe9eaec).font_family("BasaltMedium").line_height(px(21.7)))
                .when(!hint.is_empty(), |d| d.child(label(hint, 13., SOFT).line_height(px(20.15)))),
        )
}

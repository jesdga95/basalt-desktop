use super::{shell::*, *};

#[derive(Clone, PartialEq)]
struct Toast {
    message: String,
    error: bool,
}
impl Toast {
    fn current(s: &State) -> Option<Self> {
        if !s.page.shell() || s.modal.is_some() {
            return None;
        }
        let error = !s.error.is_empty();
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
    pub fn sync_toast(&mut self, cx: &mut Cx) {
        let current = Toast::current(&self.s);
        if self.notifications.visible == current {
            return;
        }
        self.notifications.visible = current.clone();
        self.notifications.timer = current.map(|toast| {
            cx.spawn(async move |this, cx| {
                Timer::after(std::time::Duration::from_millis(if toast.error { 9000 } else { 2500 })).await;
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
    pub fn toast_layer(&self, cx: &Cx) -> Div {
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
        div().absolute().right(px(20.)).bottom(px(20.)).max_w(px(420.)).child(action(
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
pub fn popover(content: Div, cx: &Cx) -> Div {
    col()
        .w(px(300.))
        .max_w_full()
        .bg(rgb(0x1e1f23))
        .rounded(px(10.))
        .shadow_lg()
        .p(px(6.))
        .occlude()
        .debug_selector(|| "popover".into())
        .on_mouse_down_out(cx.listener(|ui, _, w, cx| {
            ui.s.modal = None;
            ui.s.menu = false;
            ui.sync(w, cx)
        }))
        .child(content)
}
pub fn menu_option(symbol: &'static str, title: &'static str, hint: &'static str, selected: bool) -> Div {
    row()
        .items_start()
        .gap(px(12.))
        .px(px(12.))
        .py(px(10.))
        .rounded(px(8.))
        .when(selected, |d| d.bg(rgb(HOVER)))
        .hover(|d| d.bg(rgb(HOVER)))
        .child(icon(symbol).mt(px(2.)).size(px(15.)))
        .child(
            col()
                .min_w_0()
                .child(label(title, 14., FG).font_family("BasaltMedium"))
                .when(!hint.is_empty(), |d| d.child(label(hint, 13., SOFT).mt(px(2.)))),
        )
}

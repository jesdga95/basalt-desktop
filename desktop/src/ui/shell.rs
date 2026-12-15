use super::*;
use Page::*;
pub const SIDE: u32 = 0x141517;
pub const CARD: u32 = 0x18191c;
pub const HOVER: u32 = 0x26272c;
pub const SOFT: u32 = 0x9c9fa6;
pub const GREEN: u32 = 0x7fbf8e;
pub const RED: u32 = 0xe0786c;
pub fn icon(name: &'static str) -> Svg {
    svg().path(name).size(px(17.)).flex_none().text_color(rgb(0x676a71))
}
// Measure against the final flex allocation so a long line ends with a complete ellipsis.
pub(super) fn ellipsized(value: String, family: &'static str, size: f32, color: u32) -> impl IntoElement {
    canvas(
        move |bounds, window, _| {
            let shape = |text: SharedString| {
                let mut run = window.text_style().to_run(text.len());
                run.font = font(family);
                run.color = rgb(color).into();
                window.text_system().shape_line(text, px(size), &[run], None)
            };
            let line = shape(value.into());
            if line.width <= bounds.size.width {
                return line;
            }
            let dots = shape("…".into());
            let end = line.index_for_x(bounds.size.width - dots.width).unwrap_or(0);
            shape(format!("{}…", &line.text[..end]).into())
        },
        |bounds, line, window, cx| {
            let _ = line.paint(bounds.origin, bounds.size.height, window, cx);
        },
    )
    .min_w_0()
    .flex_1()
    .h(px(size * 1.55))
}
pub fn control(name: &'static str, title: impl Into<SharedString>) -> Div {
    let title = title.into();
    row()
        .gap(px(9.))
        .px(px(9.))
        .h(px(32.))
        .rounded(px(7.))
        .hover(|d| d.bg(rgb(HOVER)))
        .when(!name.is_empty(), |d| d.child(icon(name)))
        .when(!title.is_empty(), |d| d.child(label(title, 14., FG).truncate()))
}
pub fn button(cx: &Cx, title: &'static str, f: impl Fn(&mut State) + 'static) -> Stateful<Div> {
    action(cx, title, control("", title).border_1().border_color(rgb(0x333539)), f)
}
pub fn compact_button(title: &'static str, primary: bool) -> Div {
    let face = row()
        .flex_none()
        .justify_center()
        .h(px(32.))
        .rounded(px(8.))
        .font_family("BasaltMedium")
        .text_size(px(13.))
        .line_height(px(20.))
        .child(title);
    if primary {
        face.px(px(12.75))
            .bg(rgb(ACCENT))
            .text_color(rgb(0x111111))
            .hover(|d| d.bg(rgb(0xff8645)).text_color(rgb(0x131313)))
    } else {
        face.px(px(11.75))
            .border_1()
            .border_color(rgb(0x3a3b40))
            .text_color(rgb(0xe9eaec))
            .hover(|d| d.border_color(rgb(0x404146)).text_color(rgb(0xffffff)))
    }
}
pub(super) fn underlined_label(title: &'static str, size: f32, color: u32) -> Div {
    label(title, size, color)
        .border_b_1()
        .border_color(rgb(0x343e48))
        .hover(|d| d.text_color(rgb(FG)).border_color(rgb(MUTED)))
}

pub fn head(s: impl Into<SharedString>) -> Div {
    label(s, 19., FG).font_family("BasaltSemibold")
}
pub fn section() -> Div {
    col().w_full().gap(px(10.)).mb(px(18.))
}
pub fn scroll(id: &'static str) -> Stateful<Div> {
    col().flex_1().min_h_0().min_w_0().id(id).overflow_y_scroll()
}
pub(super) fn diff_rows(source: &str) -> impl Iterator<Item = &str> {
    source.split_terminator('\n').filter(|line| {
        !["---", "+++", "\\", "diff --git", "index ", "new file mode"].iter().any(|prefix| line.starts_with(prefix))
    })
}
pub(super) fn diff_line(line: &str) -> Div {
    let (color, tint) = if line.starts_with('+') {
        (GREEN, 0x7fbf8e14)
    } else if line.starts_with('-') {
        (RED, 0xe0786c14)
    } else if line.starts_with("@@") {
        (0x74777e, 0)
    } else {
        (SOFT, 0)
    };
    label(if line.is_empty() { " " } else { line }.to_owned(), 12.5, color)
        .line_height(px(21.25))
        .flex_none()
        .px(px(16.))
        .bg(rgba(tint))
}

pub fn code_block(body: &str) -> Div {
    col().w_full().bg(rgb(0x121315)).rounded_md().p(px(10.)).font_family("Geist Mono").children(body.lines().map(
        |line| {
            label(
                line.to_owned(),
                13.,
                if line.starts_with('+') {
                    GREEN
                } else if line.starts_with('-') {
                    RED
                } else {
                    FG
                },
            )
        },
    ))
}
pub(super) fn drag() -> Div {
    row().h(px(52.)).flex_none().on_mouse_down(MouseButton::Left, |_, w, _| w.start_window_move())
}
impl Desktop {
    pub fn shell(&self, window: &Window, cx: &Cx) -> Div {
        let s = &self.s;
        let title = if s.page != Chat || s.chat.turns.is_empty() {
            String::new()
        } else if !s.chat.title.is_empty() {
            s.chat.title.clone()
        } else {
            s.chat
                .turns
                .iter()
                .find(|t| t["role"] == "user")
                .and_then(|t| t["content"].as_str())
                .filter(|t| !t.is_empty())
                .unwrap_or("New chat")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(60)
                .collect()
        };
        let folder = if s.page == Chat { text(&s.chat.folder["name"]) } else { "" };
        let heading = row()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .gap(px(8.))
            .when(!title.is_empty(), |d| {
                d.child(
                    label(title, 15., 0xe9eaec)
                        .font_family("BasaltMedium")
                        .line_height(px(19.5))
                        .measure("chat-title", cx)
                        .truncate(),
                )
            })
            .when(!folder.is_empty(), |d| {
                d.child(
                    label(folder.to_owned(), 15., 0x74777e).line_height(px(19.5)).measure("chat-folder", cx).truncate(),
                )
            });
        let bar = drag()
            .measure("top", cx)
            .relative()
            .child(div().absolute().bottom_0().w_full().left_0().h(px(1.)).bg(rgb(0x1c1d20)))
            .pl(px(28.))
            .pr(px(12.))
            .gap(px(12.))
            .when(s.side_off, |d| {
                d.pl(px(if cfg!(target_os = "macos") && !window.is_fullscreen() { 92. } else { 12. }))
                    .child(self.side_toggle(true, cx))
            })
            .child(heading)
            .child(
                row().flex_none().gap(px(2.)).measure("chat-tools", cx).children(
                    [
                        (Panel::Files, "folder", "Files"),
                        (Panel::Changes, "branch", "Changes"),
                        (Panel::Salty, "hex", "Salty"),
                    ]
                    .into_iter()
                    .filter(|(p, _, _)| *p == Panel::Salty || s.page == Chat)
                    .map(|(p, i, t)| {
                        let count = if p == Panel::Changes { basalt_desktop::changes::count(s.data("git")) } else { 0 };
                        counted_panel_tool(cx, t, i, t, s.panel == p, count, move |ui, _| ui.s.show_panel(p))
                    }),
                ),
            );
        let body = if s.page == Chat { self.conversation(false, window, cx) } else { self.server_page(window, cx) };
        let mut root = row()
            .size_full()
            .relative()
            .bg(rgb(0x0f1011))
            .when(!s.side_off, |d| d.child(self.sidebar(window, cx)))
            .child(
                col().size_full().min_w_0().child(bar).child(
                    row()
                        .flex_1()
                        .min_h_0()
                        .child(body)
                        .when(s.panel != Panel::Closed, |d| d.child(self.panel(window, cx))),
                ),
            );
        if s.menu && !s.side_off {
            root = root.child(self.servers(window, cx));
        }
        root = root.child(self.toast_layer(window, cx));
        if let Some(mode) = s.modal.as_deref() {
            if matches!(mode, "mode" | "think" | "plus" | "branches" | "git-menu" | "chat-options") {
                return root;
            }
            if matches!(mode, "rename-chat" | "delete-chat") {
                return root.child(self.history_dialog(mode, cx));
            }
            if matches!(mode, "server-folder" | "server-pack" | "folder" | "attach") {
                return root.child(self.picker_view(mode, window, cx));
            }
            if mode == "file-zoom" {
                let view = window.viewport_size();
                let mut cover = row().absolute().inset_0().occlude().bg(rgb(0x070708)).justify_center();
                if let Some(Ok(image)) = &self.file_image.result {
                    let fitted = image.fitted(f32::from(view.width) * 0.9, f32::from(view.height) * 0.86, 1.);
                    cover =
                        cover.child(image.display(fitted).rounded(px(10.)).overflow_hidden().measure("zoom-image", cx));
                }
                return root.child(action(cx, "exit-zoom", cover, |s| s.modal = None));
            }
            #[cfg(target_os = "macos")]
            if mode == "bench-result" {
                return root.child(self.card_dialog(window, cx));
            }
            if mode.starts_with("bench-") {
                return root.child(self.bench_dialog(mode, cx));
            }
            if mode == "switch" {
                return root.child(self.switch_dialog(cx));
            }
            let (title, content) = match mode {
                "model-fit" => return root.child(self.fit_dialog(window, cx)),
                "model-settings" => return root.child(self.model_editor(window, cx)),
                "agent-settings" | "agent-edit" => return root.child(self.agent_dialog(mode, window, cx)),
                "new-branch" | "discard" | "switch-branch" | "undo-commit" => self.git_dialog(mode, cx),
                "share-port" | "share-regenerate" => self.share_dialog(mode, cx),
                "picture" => attachments::preview(s),
                "switcher" => self.switcher_view(cx),
                _ => self.server_dialog(mode, cx),
            };
            root = root.child(
                row().absolute().inset_0().occlude().bg(rgba(0x00000085)).justify_center().child(
                    col()
                        .w(px(680.))
                        .max_w(relative(0.95))
                        .max_h(relative(0.85))
                        .p(px(22.))
                        .bg(rgb(CARD))
                        .rounded(px(14.))
                        .border_1()
                        .border_color(rgb(0x35363a))
                        .gap(px(15.))
                        .child(row().justify_between().child(head(title)).child(action(
                            cx,
                            "close-modal",
                            control("x", ""),
                            |s| {
                                s.cache.remove("picture");
                                s.modal = None;
                                s.error.clear()
                            },
                        )))
                        .child(content)
                        .when(!s.error.is_empty(), |d| d.child(label(s.error.clone(), 14., RED))),
                ),
            );
        }
        root
    }
}

pub fn page_heading(title: &'static str, subtitle: String, cx: &Cx) -> Div {
    col()
        .flex_none()
        .gap(px(6.))
        .mb(px(24.))
        .child(label(title, 30., 0xe9eaec).line_height(px(33.)).font_family("BasaltDisplay").measure("page-title", cx))
        .child(label(subtitle, 15., SOFT).line_height(px(23.25)).measure("page-sub", cx))
}
pub(super) fn dialog_layer(card: Div) -> Div {
    row()
        .absolute()
        .inset_0()
        .occlude()
        .justify_center()
        .bg(rgba(0x070708b8))
        .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
        .child(card)
}

pub(super) fn number_field(input: Entity<Input>, width: f32, bg: u32) -> Div {
    row().w(px(width)).flex_none().h(px(28.)).px(px(8.)).rounded(px(6.)).bg(rgb(bg)).child(input)
}

pub(super) fn toggle_switch(on: bool, saving: bool) -> Div {
    row()
        .w(px(34.))
        .h(px(20.))
        .p(px(3.))
        .rounded(px(10.))
        .flex_none()
        .bg(rgb(if on { ACCENT } else { 0x2c2e33 }))
        .when(on, |d| d.justify_end())
        .child(
            div()
                .size(px(14.))
                .rounded_full()
                .bg(rgb(if on { 0xffffff } else { 0x9a9ca3 }))
                .when(saving, |d| d.debug_selector(|| "saving-switch".into()).child(steps::save_indicator(0x26272c))),
        )
}

pub(super) fn dialog_card() -> Div {
    col().w(px(520.)).max_w(relative(0.9)).p(px(24.)).rounded(px(12.)).gap(px(10.)).bg(rgb(CARD)).occlude()
}

pub(super) fn dialog_heading(title: impl Into<SharedString>) -> Div {
    label(title, 17., 0xe9eaec).line_height(px(22.1)).font_family("BasaltSemibold")
}

pub(super) fn dialog_actions() -> Div {
    row().justify_end().mt(px(12.)).gap(px(8.))
}

pub(super) fn dialog_accept(title: &'static str) -> Div {
    page_button(title, 0x111111)
        .bg(rgb(ACCENT))
        .border_color(rgb(ACCENT))
        .hover(|d| d.bg(rgb(0xff8643)).border_color(rgb(0xff8643)))
}

pub(super) fn dialog_cancel() -> Div {
    page_button("Cancel", 0xe9eaec).hover(|d| d.border_color(rgb(0x404146)))
}

pub(super) fn page_button(title: impl Into<SharedString>, ink: u32) -> Div {
    page_button_frame(ink).child(title.into())
}

pub(super) fn page_button_frame(ink: u32) -> Div {
    row()
        .flex_none()
        .justify_center()
        .px(px(17.75))
        .h(px(38.))
        .border_1()
        .rounded(px(8.))
        .border_color(rgb(0x3a3b40))
        .text_color(rgb(ink))
        .font_family("BasaltMedium")
        .text_size(px(15.))
        .line_height(px(23.25))
}

pub(super) fn quiet_button(title: impl Into<SharedString>) -> Div {
    page_button(title, SOFT).border_color(rgba(0)).text_color(rgb(SOFT)).hover(|d| d.text_color(rgb(0xe9eaec)))
}

pub fn primary_button(cx: &Cx, title: &'static str, f: impl Fn(&mut State) + 'static) -> Stateful<Div> {
    action(
        cx,
        title,
        row()
            .h(px(38.))
            .px(px(19.))
            .rounded(px(8.))
            .bg(rgb(ACCENT))
            .hover(|d| d.bg(rgb(0xff8a52)))
            .child(label(title, 15., BG).font_family("BasaltMedium")),
        f,
    )
}
pub struct Tip(pub SharedString);
impl Render for Tip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Tooltips are laid out as independent roots. Give the text a wrap
        // width before GPUI decides which side of the pointer it will fit on.
        let view = window.viewport_size();
        let limit = (view.width - px(24.)).clamp(px(24.), px(380.));
        let lines = ((f32::from(view.height) - 34.) / 19.5).floor().max(1.) as usize;
        label(self.0.clone(), 13., FG)
            .font_family("Geist")
            .max_w(limit)
            .whitespace_normal()
            .line_clamp(lines)
            .px(px(10.))
            .py(px(5.))
            .bg(rgb(HOVER))
            .rounded_md()
            .measure("tooltip", cx)
    }
}
pub fn icon_button(
    cx: &Cx,
    id: impl Into<ElementId>,
    symbol: &'static str,
    title: impl Into<SharedString>,
    f: impl Fn(&mut State) + 'static,
) -> Stateful<Div> {
    let title = title.into();
    action(
        cx,
        id,
        row()
            .flex_none()
            .size(px(32.))
            .justify_center()
            .rounded(px(7.))
            .hover(|d| d.bg(rgb(HOVER)))
            .child(icon(symbol)),
        f,
    )
    .tooltip(move |_, cx| cx.new(|_| Tip(title.clone())).into())
}

pub(super) fn workspace_width(s: &State, window: &Window) -> f32 {
    let side = if s.side_off { 0. } else { f32::from(sidebar::sidebar_width(s, window)) };
    let panel = if s.panel == Panel::Closed { 0. } else { panels::panel_width(compact_panel(s, window)) };
    f32::from(window.viewport_size().width) - side - panel
}
pub(super) fn compact_panel(s: &State, window: &Window) -> bool {
    s.panel != Panel::Closed && window.viewport_size().width <= px(1100.)
}
pub fn panel_button(
    cx: &Cx,
    id: &'static str,
    symbol: &'static str,
    title: &'static str,
    active: bool,
    f: impl Fn(&mut State) + 'static,
) -> Stateful<Div> {
    panel_tool(cx, id, symbol, title, active, move |ui, _| f(&mut ui.s))
}
pub fn panel_tool(
    cx: &Cx,
    id: &'static str,
    symbol: &'static str,
    title: &'static str,
    active: bool,
    f: impl Fn(&mut Desktop, &mut Cx) + 'static,
) -> Stateful<Div> {
    counted_panel_tool(cx, id, symbol, title, active, 0, f)
}
fn counted_panel_tool(
    cx: &Cx,
    id: &'static str,
    symbol: &'static str,
    title: &'static str,
    active: bool,
    count: usize,
    f: impl Fn(&mut Desktop, &mut Cx) + 'static,
) -> Stateful<Div> {
    let body = row()
        .h(px(36.))
        .min_w(px(36.))
        .px(px(8.))
        .gap(px(6.))
        .flex_none()
        .rounded(px(8.))
        .justify_center()
        .group("panel-button")
        .hover(|d| d.bg(rgb(if active { 0x1e1f23 } else { CARD })).text_color(rgb(0xe9eaec)))
        .when(active, |d| d.bg(rgb(0x1e1f23)))
        .child(
            icon(symbol)
                .size(px(20.))
                .text_color(rgb(if active { 0xe9eaec } else { 0x5f6268 }))
                .group_hover("panel-button", |d| d.text_color(rgb(0xe9eaec))),
        );
    let body = body.when(count > 0, |d| {
        d.child(
            label(count.to_string(), 13., if active { 0xe9eaec } else { 0x5f6268 })
                .group_hover("panel-button", |d| d.text_color(rgb(0xe9eaec))),
        )
    });
    body.measure(id, cx)
        .id(id)
        .cursor_pointer()
        .on_click(cx.listener(move |ui, _, w, cx| {
            f(ui, cx);
            ui.sync(w, cx)
        }))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .tooltip(move |_, cx| cx.new(|_| Tip(title.into())).into())
}

pub(super) use basalt_desktop::fit::grouped;

use super::*;
use Page::*;
pub const SIDE: u32 = 0x141517;
pub const CARD: u32 = 0x18191c;
pub const HOVER: u32 = 0x26272c;
pub const SOFT: u32 = 0x9c9fa6;
pub const GREEN: u32 = 0x7fbf8e;
pub const RED: u32 = 0xe0786c;
pub const WARN: u32 = 0xd9a35a;
pub fn icon(name: &'static str) -> Svg {
    svg().path(name).size(px(17.)).flex_none().text_color(rgb(0x676a71))
}
// Measure against the final flex allocation so a long line ends with a complete ellipsis.
pub(super) fn ellipsized(value: String, family: &'static str, size: f32, color: u32) -> impl IntoElement {
    fitted(value, family, size, color, Cut::End)
}
/// For paths: both ends stay and the middle gives way to "…".
pub(super) fn ellipsized_middle(value: String, family: &'static str, size: f32, color: u32) -> impl IntoElement {
    fitted(value, family, size, color, Cut::Middle)
}
/// For names in a list: the end gives way to "…", unless the part left would also start one of `others`;
/// then the middle gives way, so the ends that tell them apart stay.
pub(super) fn ellipsized_apart(
    value: String,
    others: Vec<String>,
    family: &'static str,
    size: f32,
    color: u32,
) -> impl IntoElement {
    // the line height of `label`, so the name sits on the same line as a label beside an icon
    fitted(value, family, size, color, Cut::Apart(others)).h(px(size * 1.5))
}
pub(super) enum Cut {
    End,
    Middle,
    Apart(Vec<String>),
}
/// `value` as one line: GPUI aborts on a line break in a shaped line (a command or a pasted name can hold several).
fn one_line(value: &str) -> String {
    value.split(['\r', '\n']).filter(|l| !l.trim().is_empty()).map(str::trim).collect::<Vec<_>>().join(" ")
}

fn fitted(value: String, family: &'static str, size: f32, color: u32, cut: Cut) -> Canvas<ShapedLine> {
    let value = if value.contains(['\r', '\n']) { one_line(&value) } else { value };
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
            let dots = shape("…".into()).width;
            shape(cut_to_fit(&line.text, &cut, bounds.size.width - dots, &line).into())
        },
        |bounds, line, window, cx| {
            let _ = line.paint(bounds.origin, bounds.size.height, TextAlign::Left, None, window, cx);
        },
    )
    .min_w_0()
    .flex_1()
    .h(px(size * 1.55))
}
/// `text` cut with "…" to fit `room` (the width less the "…").
pub(super) fn cut_to_fit(text: &str, cut: &Cut, room: Pixels, line: &ShapedLine) -> String {
    let end = line.index_for_x(room).unwrap_or(0);
    let middle = match cut {
        Cut::End => false,
        Cut::Middle => true,
        Cut::Apart(others) => others.iter().any(|o| o != text && o.starts_with(&text[..end])),
    };
    if !middle {
        return format!("{}…", &text[..end]);
    }
    // the tail (the folder's own name, "on <box>", a model's quant) gets a little more than half
    let split = line.index_for_x(line.width - room * 0.55).unwrap_or(0);
    let tail = text[split..].char_indices().nth(1).map_or(text.len(), |(i, _)| split + i);
    let head = line.index_for_x(room - (line.width - line.x_for_index(tail))).unwrap_or(0);
    let (mut head, mut tail) = (&text[..head], &text[tail..]);
    if matches!(cut, Cut::Apart(_)) {
        // names lose whole words: "Llama 4 Scout…Long Context Text"
        if !text[head.len()..].starts_with(' ') {
            head = head.rsplit_once(' ').map_or(head, |(h, _)| h);
        }
        if !text[..text.len() - tail.len()].ends_with(' ') {
            tail = tail.split_once(' ').map_or(tail, |(_, t)| t);
        }
        (head, tail) = (head.trim_end(), tail.trim_start());
    }
    format!("{head}…{tail}")
}
pub fn control(name: &'static str, title: impl Into<SharedString>) -> Div {
    plain_control(name, title).hover(|d| d.bg(rgb(HOVER)))
}
/// A control without its own hover colour: the row around it colours instead, so a mouse
/// crossing it does not notify twice for one highlight.
pub fn plain_control(name: &'static str, title: impl Into<SharedString>) -> Div {
    let title = title.into();
    row()
        .gap(px(9.))
        .px(px(9.))
        .h(px(32.))
        .rounded(px(7.))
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
pub fn scroll(id: &'static str) -> Stateful<Div> {
    col().flex_1().min_h_0().min_w_0().id(id).overflow_y_scroll()
}
#[cfg(not(target_os = "linux"))]
pub(super) fn drag() -> Div {
    row().h(px(52.)).flex_none().on_mouse_down(MouseButton::Left, |_, w, _| w.start_window_move())
}
/// Linux: drag moves, double-click maximizes or restores, right-click opens the window menu.
#[cfg(target_os = "linux")]
pub(super) fn drag() -> Div {
    super::linux_frame::drag(row().h(px(52.)).flex_none())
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
        // a chat that has not begun says its project in the composer
        let folder = if title.is_empty() { "" } else { text(&s.chat.folder["name"]) };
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
                    label(folder.to_owned(), 15., 0x84878e).line_height(px(19.5)).measure("chat-folder", cx).truncate(),
                )
            });
        let bar = drag()
            .measure("top", cx)
            .relative()
            .child(div().absolute().bottom_0().w_full().left_0().h(px(1.)).bg(rgb(0x1c1d20)))
            .pl(px(28.))
            .pr(px(if cfg!(windows) || linux_csd(window) { 0. } else { 12. }))
            .gap(px(12.))
            .when(s.side_off, |d| {
                let buttons = cfg!(target_os = "macos") && !window.is_fullscreen();
                d.pl(if buttons { zoom::beside_buttons(92.) } else { px(12.) }).child(self.side_toggle(true, cx))
            })
            // Full bar height: an empty heading (pages without a title) would otherwise collapse to nothing.
            .child(heading.when(cfg!(windows), |d| d.h_full().occlude().window_control_area(WindowControlArea::Drag)))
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
                        counted_panel_tool(
                            cx,
                            t,
                            i,
                            t,
                            s.panel == p || p == Panel::Salty && s.buddy.opening,
                            count,
                            move |ui, _| ui.s.show_panel(p),
                        )
                    }),
                ),
            )
            .when(cfg!(windows) || linux_csd(window), |d| {
                d.child(caption::divider()).child(caption::buttons(window.is_maximized(), 52.))
            });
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
        if s.modal.as_deref() == Some("salty-menu") {
            root = root.children(self.buddy_menu(window, cx));
        }
        if s.modal.as_deref() == Some("select-menu") {
            root = root.children(self.select_menu_view(cx));
        }
        if let Some(mode) = s.modal.as_deref() {
            if is_menu(mode) {
                return root;
            }
            if matches!(mode, "rename-chat" | "delete-chat") {
                return root.child(self.history_dialog(mode, cx));
            }
            if mode == "unsaved-draft" {
                return root.child(
                    dialog::DialogPrompt::new(
                        "A draft could not be saved",
                        "Cancel to keep working. Quitting now could lose unsaved text or attachments.",
                        "Quit anyway",
                        |s| s.quit = true,
                    )
                    .destructive()
                    .show(s, cx),
                );
            }
            if mode == basalt_desktop::jobs::QUIT {
                return root.child(self.quit_dialog(cx));
            }
            if mode == "remove-project" {
                return root.child(self.remove_project_dialog(cx));
            }
            if matches!(mode, "server-folder" | "server-pack" | "folder" | "project" | "attach") {
                return root.child(self.picker_view(mode, window, cx));
            }
            if mode == "file-zoom" {
                let view = window.viewport_size();
                let mut cover = row().absolute().inset_0().occlude().bg(rgb(0x070708)).justify_center();
                if let Some(Ok(image)) = &self.file_image.result {
                    let fitted = image.fitted(length(view.width) * 0.9, length(view.height) * 0.86, 1.);
                    cover =
                        cover.child(image.display(fitted).rounded(px(10.)).overflow_hidden().measure("zoom-image", cx));
                }
                return root.child(action(cx, "exit-zoom", cover, |s| s.modal = None));
            }
            if mode == "bench-result" {
                return root.child(self.card_dialog(window, cx));
            }
            if mode.starts_with("bench-") {
                return root.child(self.bench_dialog(mode, cx));
            }
            if mode == "engine-confirm" {
                return root.child(self.engine_confirmation(cx));
            }
            if mode == "engine-checks" {
                return root.child(engine_view::checks(s, window, cx));
            }
            if mode == "switch" {
                return root.child(self.switch_dialog(cx));
            }
            if mode == "uninstall" {
                return root.child(self.uninstall_dialog(cx));
            }
            let dialog = match mode {
                "model-fit" => self.fit_dialog(window, cx),
                "versions" => self.version_picker(window, cx),
                "model-settings" => self.model_editor(window, cx),
                "agent-settings" | "agent-edit" => self.agent_dialog(mode, window, cx),
                "new-branch" | "discard" | "switch-branch" | "undo-commit" | "commit-now" => {
                    self.git_dialog(mode).show(s, cx)
                }
                "share-port" | "share-regenerate" => self.share_dialog(mode).show(s, cx),
                "picture" => self.detail_dialog(attachments::preview(s), cx),
                "switcher" => self.detail_dialog(self.switcher_view(cx), cx),
                _ => self.server_dialog(mode, cx),
            };
            root = root.child(dialog);
        }
        // above everything that is drawn after the window, Salty on the text fields included
        root.child(deferred(self.toast_layer(window, cx)))
    }
}

/// Menus lie on the window; every other modal is a dialog over all of it.
pub(super) fn is_menu(mode: &str) -> bool {
    matches!(
        mode,
        "mode"
            | "model"
            | "think"
            | "plus"
            | "branches"
            | "git-menu"
            | "chat-options"
            | "project-options"
            | "project-menu"
            | "engine-model-menu"
            | "salty-menu"
            | "select-menu"
    )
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
        let lines = ((length(view.height) - 34.) / 19.5).floor().max(1.) as usize;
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

/// Clamp a requested sidebar/panel width between its content minimum and the
/// room left by the other sidebar and the composer. When the room is smaller
/// than the minimum, the room wins: the composer is never squeezed, and the
/// sidebar's own text truncates instead. No pixel limit is hardcoded here;
/// both bounds are derived by the callers from live layout metrics.
pub(super) fn resolve_width(requested: f32, minimum: f32, maximum: f32) -> f32 {
    let maximum = maximum.max(0.);
    if maximum <= minimum || !requested.is_finite() || requested <= 0. {
        return maximum;
    }
    requested.clamp(minimum, maximum)
}
/// The centre column the chat composer needs to keep its controls inside its
/// box; zero off the chat page, where the composer is not shown.
pub(super) fn composer_reserve(s: &State, cx: &Cx) -> f32 {
    if s.page == Page::Chat { super::composer_view::composer_min_width(s, cx) } else { 0. }
}
pub(super) fn workspace_width(s: &State, window: &Window, cx: &Cx) -> f32 {
    let side = if s.side_off { 0. } else { sidebar::sidebar_width_for(s, window, cx, s.sidebar_width) };
    let panel = if s.panel == Panel::Closed { 0. } else { panels::panel_width_for(s, window, cx, s.panel_width) };
    length(window.viewport_size().width) - side - panel
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ResizeSide {
    Left,
    Right,
}
#[derive(Clone, Copy)]
pub(super) struct ResizeDrag {
    pub side: ResizeSide,
    pub start_x: Pixels,
    pub start_width: f32,
}
impl Desktop {
    /// Dragging the inner edge of a sidebar: the width follows the pointer
    /// through the same resolver as rendering, so a drag can never push the
    /// composer out of its box. The root receives the moves, so the drag
    /// continues outside the thin handle.
    pub(super) fn resize_drag_move(&mut self, e: &MouseMoveEvent, w: &mut Window, cx: &mut Cx) {
        let Some(drag) = self.resize_drag else { return };
        if e.pressed_button != Some(MouseButton::Left) {
            return;
        }
        let delta = length(e.position.x - drag.start_x);
        match drag.side {
            ResizeSide::Left => {
                self.s.sidebar_width = Some(sidebar::sidebar_width_for(&self.s, w, cx, Some(drag.start_width + delta)))
            }
            ResizeSide::Right => {
                self.s.panel_width = Some(panels::panel_width_for(&self.s, w, cx, Some(drag.start_width - delta)))
            }
        }
        cx.notify();
    }
    pub(super) fn resize_drag_up(&mut self, _e: &MouseUpEvent, _w: &mut Window, cx: &mut Cx) {
        let Some(drag) = self.resize_drag.take() else { return };
        match drag.side {
            ResizeSide::Left => self.s.save_sidebar_width(),
            ResizeSide::Right => self.s.save_panel_width(),
        }
        cx.notify();
    }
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
                .text_color(rgb(if active { 0xe9eaec } else { 0x6c6f76 }))
                .group_hover("panel-button", |d| d.text_color(rgb(0xe9eaec))),
        );
    let body = body.when(count > 0, |d| {
        d.child(
            label(count.to_string(), 13., if active { 0xe9eaec } else { 0x6c6f76 })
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

#[cfg(test)]
mod resolve_width_tests {
    use super::resolve_width;
    #[test]
    fn within_bounds_is_kept_and_outside_is_clamped() {
        assert_eq!(resolve_width(300., 140., 500.), 300.);
        assert_eq!(resolve_width(100., 140., 500.), 140.);
        assert_eq!(resolve_width(900., 140., 500.), 500.);
    }
    #[test]
    fn room_smaller_than_the_minimum_lets_the_room_win() {
        // The composer reserve is what shrinks the room; the sidebar gives way.
        assert_eq!(resolve_width(300., 140., 90.), 90.);
        assert_eq!(resolve_width(300., 140., -10.), 0.);
    }
    #[test]
    fn invalid_requests_fall_back_to_the_room() {
        assert_eq!(resolve_width(f32::NAN, 140., 500.), 500.);
        assert_eq!(resolve_width(0., 140., 500.), 500.);
    }
}
#[cfg(test)]
mod one_line_tests {
    #[test]
    fn line_breaks_become_one_line() {
        assert_eq!(
            super::one_line("cargo build \\\n  --release\r\n\ncargo test"),
            "cargo build \\ --release cargo test"
        );
        assert_eq!(super::one_line("plain"), "plain");
    }
}

#[cfg(test)]
mod tests {
    use super::super::{fields_view::DIM, sidebar::ICON};
    /// The contrast of two colours as WCAG counts it, from 1 to 21.
    fn contrast(a: u32, b: u32) -> f64 {
        let light = |c: u32| {
            [(16, 0.2126), (8, 0.7152), (0, 0.0722)]
                .iter()
                .map(|(shift, weight)| {
                    let v = f64::from(c >> shift & 0xff) / 255.;
                    weight * if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
                })
                .sum::<f64>()
        };
        let (a, b) = (light(a), light(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }
    #[test]
    fn quiet_text_and_icons_can_be_read_on_every_surface() {
        for surface in [0x0f1011, 0x141517, 0x18191c, 0x1e1f23] {
            assert!(contrast(DIM, surface) >= 4.5, "text on {surface:06x}: {}", contrast(DIM, surface));
            assert!(contrast(ICON, surface) >= 3., "icons on {surface:06x}: {}", contrast(ICON, surface));
        }
    }
}

use super::*;
use Page::*;
use chrono::{Local, TimeZone};
pub const SIDE: u32 = 0x141517;
pub const CARD: u32 = 0x18191c;
pub const HOVER: u32 = 0x26272c;
pub const SOFT: u32 = 0x9c9fa6;
pub const GREEN: u32 = 0x7fbf8e;
pub const RED: u32 = 0xe0786c;
pub fn icon(name: &'static str) -> Svg {
    svg().path(name).size(px(17.)).flex_none().text_color(rgb(0x676a71))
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
pub fn head(s: impl Into<SharedString>) -> Div {
    label(s, 19., FG).font_family("BasaltSemibold")
}
pub fn section() -> Div {
    col().w_full().gap(px(10.)).mb(px(18.))
}
pub fn scroll(id: &'static str) -> Stateful<Div> {
    col().flex_1().min_h_0().min_w_0().id(id).overflow_y_scroll()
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
fn nav_item(name: &'static str, title: &'static str, active: bool) -> Div {
    row()
        .px(px(12.))
        .gap(px(10.))
        .h(px(36.))
        .rounded(px(8.))
        .hover(|d| d.bg(rgb(CARD)))
        .when(active, |d| d.bg(rgb(0x1e1f23)))
        .child(icon(name).size(px(16.)))
        .child(label(title, 15., if active { FG } else { SOFT }))
}
fn drag() -> Div {
    row().h(px(52.)).flex_none().on_mouse_down(MouseButton::Left, |_, w, _| w.start_window_move())
}
impl Desktop {
    fn sidebar(&self, window: &Window, cx: &Cx) -> Div {
        let s = &self.s;
        let show_logo = !cfg!(target_os = "macos") || window.is_fullscreen();
        let mut chats = scroll("history").gap(px(2.)).pt(px(6.));
        let today = Local::now().date_naive();
        let mut last = "";
        for c in list(&s.chats) {
            let age = Local
                .timestamp_millis_opt(c["updated"].as_i64().unwrap_or_default())
                .single()
                .map_or(2, |d| (today - d.date_naive()).num_days());
            let group = if age <= 0 {
                "Today"
            } else if age == 1 {
                "Yesterday"
            } else {
                "Earlier"
            };
            if last != group {
                chats = chats.child(label(group, 12., MUTED).px(px(10.)).mt(px(18.)).mb(px(5.)));
                last = group
            }
            let id = text(&c["id"]).to_owned();
            let title = text(&c["title"]);
            chats = chats.child(
                row()
                    .group("recent")
                    .rounded(px(8.))
                    .h(px(40.))
                    .hover(|d| d.bg(rgb(CARD)))
                    .when(s.chat.id == id && s.page == Chat, |d| d.bg(rgb(0x1e1f23)))
                    .flex_none()
                    .child(action(
                        cx,
                        SharedString::from(format!("chat-{id}")),
                        label(
                            if title.is_empty() { "New chat".to_owned() } else { title.to_owned() },
                            15.,
                            if s.chat.id == id && s.page == Chat { FG } else { SOFT },
                        )
                        .pl(px(12.))
                        .py(px(8.))
                        .truncate()
                        .flex_1()
                        .min_w_0(),
                        move |s| s.open_chat(id.clone()),
                    ))
                    .child({
                        let c = c.clone();
                        action(
                            cx,
                            SharedString::from(format!("options-{}", c["id"])),
                            control("dots", "").opacity(0.).group_hover("recent", |d| d.opacity(1.)),
                            move |s| {
                                s.modal = Some("chat-options".into());
                                s.fields.insert("rename", text(&c["title"]).into());
                                s.cache.insert("selected-chat".into(), c.clone());
                                s.focus = Some("rename")
                            },
                        )
                    }),
            );
        }
        col()
            .measure("sidebar", cx)
            .w(px(if compact_panel(s, window) { 220. } else { 260. }))
            .h_full()
            .flex_none()
            .bg(rgb(SIDE))
            .px(px(10.))
            .gap(px(2.))
            .pb(px(6.))
            .child(
                drag()
                    .pl(px(if show_logo { 6. } else { 88. }))
                    .gap(px(10.))
                    .when(show_logo, |d| d.child(img(self.logo.clone()).size(px(28.))))
                    .child(label("Basalt", 15., FG).font_family("BasaltSemibold"))
                    .child(div().flex_1())
                    .child(action(cx, "hide", control("side", ""), |s| s.side_off = true)),
            )
            .child(action(cx, "new", nav_item("plusc", "New chat", false), |s| s.open_chat(String::new())))
            .children(
                [(Models, "cube", "Models"), (Engine, "gauge", "Engine")]
                    .into_iter()
                    .map(|(page, i, title)| action(cx, title, nav_item(i, title, s.page == page), move |s| s.go(page))),
            )
            .child(chats)
            .child(
                row()
                    .py(px(10.))
                    .child(action(
                        cx,
                        "machines",
                        control(if s.machine["kind"] == "local" { "laptop" } else { "server" }, s.name().to_owned())
                            .child(steps::hexagon(if !s.connected {
                                RED
                            } else if s.server["state"] == "running" {
                                GREEN
                            } else if s.server["state"] == "starting" {
                                ACCENT
                            } else {
                                0x62646a
                            }))
                            .min_w_0()
                            .flex_1(),
                        State::toggle_servers,
                    ))
                    .child(action(cx, "settings", control("gear", ""), |s| s.go(Settings))),
            )
    }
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
                d.pl(px(if window.is_fullscreen() { 12. } else { 92. })).child(action(
                    cx,
                    "expand",
                    control("side", "").size(px(36.)).mr(px(4.)),
                    |s| s.side_off = false,
                ))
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
        let body = if s.page == Chat {
            self.conversation(false, window.viewport_size().height.into(), cx)
        } else {
            self.server_page(cx)
        };
        let mut root = row()
            .size_full()
            .relative()
            .bg(rgb(0x0f1011))
            .when(!s.side_off, |d| d.child(self.sidebar(window, cx)))
            .child(col().size_full().min_w_0().child(bar).child(
                row().flex_1().min_h_0().child(body).when(s.panel != Panel::Closed, |d| {
                    d.child(self.panel(window.viewport_size().height.into(), compact_panel(s, window), cx))
                }),
            ));
        if s.menu && !s.side_off {
            let content = col()
                .child(label("Servers", 12., SOFT).px(px(9.)).py(px(4.)))
                .children(list(&s.machines).iter().enumerate().map(|(i, m)| {
                    let current = m["id"] == s.machine["id"];
                    let status = s.server_status(m);
                    let kind = if m["kind"] == "local" { "laptop" } else { "server" };
                    let color = match status {
                        "Offline" | "failed" => RED,
                        "starting" => ACCENT,
                        "stopped" | "" => 0x62646a,
                        _ => GREEN,
                    };
                    let body = row()
                        .gap(px(10.))
                        .rounded(px(6.))
                        .px(px(10.))
                        .h(px(36.))
                        .hover(|d| d.bg(rgb(HOVER)))
                        .when(current, |d| d.bg(rgb(HOVER)))
                        .child(icon("check").size(px(15.)).text_color(rgb(ACCENT)).when(!current, |d| d.opacity(0.)))
                        .child(icon(kind))
                        .child(label(text(&m["name"]).to_owned(), 14., FG).flex_1().min_w_0().truncate())
                        .child(steps::hexagon(color));
                    let m = m.clone();
                    action(cx, ("machine", i), body, move |s| s.select(m.clone()))
                }))
                .when(s.can_add_local(), |d| {
                    d.child(action(cx, "local", control("laptop", "Use this PC"), State::local))
                })
                .child(div().h(px(1.)).my(px(6.)).bg(rgb(HOVER)))
                .child(action(cx, "add", control("plus", "Add server").h(px(36.)), State::add_server));
            root = root.child(
                div()
                    .absolute()
                    .measure("server-menu", cx)
                    .bottom(px(60.))
                    .left(px(10.))
                    .w(px(300.))
                    .child(overlays::popover(content, cx).bg(rgb(SIDE)).border_1().border_color(rgb(HOVER))),
            );
        }
        root = root.child(self.toast_layer(window, cx));
        if let Some(mode) = s.modal.as_deref() {
            if matches!(mode, "mode" | "think" | "plus" | "branches" | "git-menu") {
                return root;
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
            let (title, content) = match mode {
                "model-settings" => self.model_editor(cx),
                "agent-settings" | "agent-edit" => self.agent_dialog(mode, cx),
                "new-branch" | "discard" | "switch-branch" | "undo-commit" => self.git_dialog(mode, cx),
                "share-port" | "share-regenerate" => self.share_dialog(mode, cx),
                #[cfg(target_os = "macos")]
                "bench-result" => self.card_dialog(cx),
                m if m.starts_with("bench-") => self.bench_dialog(mode, cx),
                "picture" => attachments::preview(s),
                "switcher" => self.switcher_view(cx),
                "chat-options" | "delete-chat" => self.chat_dialog(mode, cx),
                _ => self.server_dialog(mode, cx),
            };
            root = root.child(
                row().absolute().inset_0().occlude().bg(rgba(0x00000085)).justify_center().child(
                    col()
                        .w(px(if matches!(mode, "model-settings" | "bench-result") { 920. } else { 680. }))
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
                                if s.modal.as_deref().is_some_and(|m| m.starts_with("bench-")) {
                                    s.close_benchmark();
                                    return;
                                }
                                if s.modal.as_deref() == Some("model-settings") {
                                    s.close_model();
                                    return;
                                }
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

pub fn page_heading(title: &'static str, subtitle: String) -> Div {
    col()
        .flex_none()
        .gap(px(6.))
        .mb(px(24.))
        .child(label(title, 30., FG).line_height(px(33.)).font_family("BasaltDisplay"))
        .child(label(subtitle, 15., SOFT))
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
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        label(self.0.clone(), 13., FG).px(px(10.)).py(px(5.)).bg(rgb(HOVER)).rounded_md()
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

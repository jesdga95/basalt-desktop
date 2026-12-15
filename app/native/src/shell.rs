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
    svg().path(name).size(px(17.)).flex_none().text_color(rgb(SOFT))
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
    label(s, 19., FG).font_weight(FontWeight::SEMIBOLD)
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
fn drag() -> Div {
    row().h(px(52.)).flex_none().on_mouse_down(MouseButton::Left, |_, w, _| w.start_window_move())
}
impl Desktop {
    fn sidebar(&self, cx: &Cx) -> Div {
        let s = &self.s;
        let mut chats = scroll("history").gap(px(2.));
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
                    .flex_none()
                    .child(action(
                        cx,
                        SharedString::from(format!("chat-{id}")),
                        control("", if title.is_empty() { "New chat".to_owned() } else { title.to_owned() })
                            .flex_1()
                            .min_w_0()
                            .when(s.chat.id == id && s.page == Chat, |d| d.bg(rgb(HOVER))),
                        move |s| s.open_chat(id.clone()),
                    ))
                    .child({
                        let c = c.clone();
                        action(cx, SharedString::from(format!("options-{}", c["id"])), control("dots", ""), move |s| {
                            s.modal = Some("chat-options".into());
                            s.fields.insert("rename", text(&c["title"]).into());
                            s.cache.insert("selected-chat".into(), c.clone());
                            s.focus = Some("rename")
                        })
                    }),
            );
        }
        col()
            .w(px(260.))
            .h_full()
            .flex_none()
            .bg(rgb(SIDE))
            .px(px(10.))
            .gap(px(3.))
            .child(drag().justify_end().child(action(cx, "hide", control("side", ""), |s| s.side_off = true)))
            .child(action(cx, "new", control("plusc", "New chat"), |s| s.open_chat(String::new())))
            .children([(Models, "cube", "Models"), (Engine, "gauge", "Engine")].into_iter().map(|(page, i, title)| {
                action(cx, title, control(i, title).when(s.page == page, |d| d.bg(rgb(HOVER))), move |s| s.go(page))
            }))
            .child(chats)
            .when(s.menu, |d| {
                d.child(
                    col()
                        .bg(rgb(CARD))
                        .rounded_md()
                        .p(px(6.))
                        .child(label("Servers", 12., SOFT).px(px(9.)).py(px(4.)))
                        .children(list(&s.machines).iter().enumerate().map(|(i, m)| {
                            let current = m["id"] == s.machine["id"];
                            let status = s.server_status(m);
                            let kind = if m["kind"] == "local" { "laptop" } else { "server" };
                            let body = control(kind, text(&m["name"]).to_owned())
                                .child(label(status.to_owned(), 12., SOFT).min_w_0().truncate())
                                .when(current, |d| d.child(icon("check")));
                            let m = m.clone();
                            action(cx, ("machine", i), body, move |s| s.select(m.clone()))
                        }))
                        .when(s.can_add_local(), |d| {
                            d.child(action(cx, "local", control("laptop", "Use this PC"), State::local))
                        })
                        .child(action(cx, "add", control("plus", "Add server"), State::add_server)),
                )
            })
            .child(
                row()
                    .py(px(10.))
                    .child(action(
                        cx,
                        "machines",
                        control(if s.machine["kind"] == "local" { "laptop" } else { "server" }, s.name().to_owned())
                            .min_w_0()
                            .flex_1(),
                        State::toggle_servers,
                    ))
                    .child(action(cx, "settings", control("gear", ""), |s| s.go(Settings))),
            )
    }
    pub fn shell(&self, cx: &Cx) -> Div {
        let s = &self.s;
        let title = match s.page {
            Chat => s.chat.title.as_str(),
            Engine => "Engine",
            Models => "Models",
            Settings => "Settings",
            _ => unreachable!(),
        };
        let bar = drag()
            .px(px(15.))
            .gap(px(6.))
            .when(s.side_off, |d| {
                d.pl(px(88.)).child(action(cx, "expand", control("side", ""), |s| s.side_off = false))
            })
            .child(label(title.to_owned(), 14., FG).font_weight(FontWeight::MEDIUM).truncate().flex_1())
            .children(
                [
                    (Panel::Files, "folder", "Files"),
                    (Panel::Changes, "branch", "Changes"),
                    (Panel::Salty, "hex", "Salty"),
                ]
                .into_iter()
                .filter(|(p, _, _)| *p == Panel::Salty || s.page == Chat && !s.chat.folder.is_null())
                .map(|(p, i, t)| {
                    action(cx, t, control(i, t).when(s.panel == p, |d| d.bg(rgb(HOVER))), move |s| s.show_panel(p))
                }),
            );
        let body = if s.page == Chat { self.conversation(false, cx) } else { self.server_page(cx) };
        let mut root =
            row().size_full().relative().bg(rgb(0x0f1011)).when(!s.side_off, |d| d.child(self.sidebar(cx))).child(
                col()
                    .size_full()
                    .min_w_0()
                    .child(bar)
                    .when(s.modal.is_none() && (!s.error.is_empty() || !s.notice.is_empty()), |d| {
                        d.child(action(
                            cx,
                            "dismiss",
                            row()
                                .px(px(18.))
                                .py(px(6.))
                                .justify_between()
                                .child(if s.error.is_empty() {
                                    label(s.notice.clone(), 14., GREEN)
                                } else {
                                    label(s.error.clone(), 14., RED)
                                })
                                .child(icon("x")),
                            |s| {
                                s.error.clear();
                                s.notice.clear()
                            },
                        ))
                    })
                    .child(
                        row()
                            .flex_1()
                            .min_h_0()
                            .child(body)
                            .when(s.panel != Panel::Closed, |d| d.child(self.panel(cx))),
                    ),
            );
        if let Some(mode) = s.modal.as_deref() {
            let (title, content) = match mode {
                "server-folder" | "server-pack" | "folder" | "attach" => self.picker_view(mode, cx),
                "model-settings" => self.model_editor(cx),
                "agent-settings" | "agent-edit" => self.agent_dialog(mode, cx),
                "branches" | "git-menu" | "new-branch" | "discard" | "switch-branch" | "undo-commit" => {
                    self.git_dialog(mode, cx)
                }
                "share-port" | "share-regenerate" => self.share_dialog(mode, cx),
                #[cfg(target_os = "macos")]
                "bench-result" => self.card_dialog(cx),
                m if m.starts_with("bench-") => self.bench_dialog(mode, cx),
                "picture" => attachments::preview(s),
                "switcher" => self.switcher_view(cx),
                "plus" | "chat-options" | "delete-chat" | "think" | "mode" => self.chat_dialog(mode, cx),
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

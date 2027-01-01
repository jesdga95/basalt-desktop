use super::{shell::*, *};
use Page::*;
use basalt_desktop::groups::{Mark, Row};
use gpui::CursorStyle;

const INK: u32 = 0xe9eaec;
const DIM: u32 = 0x84878e;
pub(super) const ICON: u32 = 0x6c6f76;
const SELECTED: u32 = 0x1e1f23;
const SIDEBAR_INSET: f32 = 10.;
/// A row of the list with the gap above it.
const ROW_HEIGHT: f32 = 38.;

fn chat_option(s: &mut State, index: usize) {
    match index {
        0 => s.chat_action(false),
        1 => s.toggle_pin(),
        2 => s.chat_action(true),
        _ => (),
    }
}
const DOTS: f32 = 28.;
const DOTS_TOP: f32 = (ROW_HEIGHT - 2. - DOTS) * 0.5;

type Press = Box<dyn Fn(&mut State)>;
/// What a row of the list does and says, besides its face.
struct Item {
    id: String,
    tip: String,
    active: bool,
    menu: Option<Div>,
    mark: Option<Mark>,
    press: Press,
    options: Option<Press>,
}
/// Projects stand apart: a little below a folded one, more below the last chat of an open one.
fn room_below(row: &Row) -> f32 {
    match row {
        Row::Project { open: false, .. } => 2.,
        Row::Chat { last: true, .. } | Row::More { .. } | Row::Less { .. } => 10.,
        _ => 0.,
    }
}
fn more_row(cx: &Cx, group: usize, title: String, keyboard: bool) -> Stateful<Div> {
    let face = row()
        .mt(px(2.))
        .h(px(ROW_HEIGHT - 2.))
        .flex_none()
        .pl(px(39.))
        .rounded(px(8.))
        .text_size(px(15.))
        .line_height(px(23.25))
        .text_color(rgb(DIM))
        .hover(|d| d.bg(rgb(CARD)).text_color(rgb(INK)))
        .child(title);
    tab_stop(action(cx, ("more-chats", group), face, move |s| s.toggle_whole(group)), keyboard)
}
/// A line of a small menu, up to its text.
pub(super) fn menu_row(symbol: &'static str) -> Div {
    menu_line(symbol).hover(|d| d.bg(rgb(HOVER)))
}
/// The same line where it cannot be chosen: nothing lights up under the pointer.
pub(super) fn menu_line(symbol: &'static str) -> Div {
    row().px(px(10.)).py(px(8.)).gap(px(10.)).rounded(px(7.)).child(icon(symbol).size(px(16.)).text_color(rgb(DIM)))
}

/// Width before the first drag sets an absolute one. Only a seed: the
/// resolver clamps it against the derived minimum and room, like a drag.
const SIDEBAR_DEFAULT: f32 = 260.;
/// The widest fixed row in the sidebar: a nav item (its longest label, icon,
/// padding and gaps) or the machine row (icon, status mark, settings button).
/// Chat titles truncate and the machine name truncates, so they add nothing.
pub(super) fn sidebar_min_width(cx: &Cx) -> f32 {
    let nav = ["New chat", "Models", "Engine"]
        .iter()
        .map(|title| super::composer_view::text_width(cx, title, 15.))
        .fold(0., f32::max);
    let nav = 2. * SIDEBAR_INSET + 2. * 12. + 17. + 10. + nav;
    let machine = 2. * SIDEBAR_INSET + 2. * 12. + 20. + 12. + 17. + 34. + 4.;
    nav.max(machine)
}
pub(super) fn sidebar_width_for(s: &State, window: &Window, cx: &Cx, requested: Option<f32>) -> f32 {
    let viewport = length(window.viewport_size().width);
    let other = if s.panel == Panel::Closed { 0. } else { super::panels::panel_min_width(s) };
    let maximum = viewport - other - composer_reserve(s, cx);
    resolve_width(requested.unwrap_or(SIDEBAR_DEFAULT), sidebar_min_width(cx), maximum)
}
pub(super) fn sidebar_width(s: &State, window: &Window, cx: &Cx) -> Pixels {
    px(sidebar_width_for(s, window, cx, s.sidebar_width))
}

pub(super) struct Keys {
    machine: FocusHandle,
    cancel: FocusHandle,
    confirm: FocusHandle,
    server_open: bool,
    consumed_key: Option<String>,
    index: usize,
    pub(super) keyboard: bool,
    hovered: Option<String>,
    server_scroll: ScrollHandle,
    heights: rows::Heights,
}
impl Keys {
    pub fn new(cx: &App) -> Self {
        Self {
            machine: cx.focus_handle().tab_index(0).tab_stop(true),
            cancel: cx.focus_handle(),
            confirm: cx.focus_handle(),
            server_open: false,
            consumed_key: None,
            index: 0,
            keyboard: false,
            hovered: None,
            server_scroll: Default::default(),
            heights: Default::default(),
        }
    }
}
fn focus_ring(d: StyleRefinement) -> StyleRefinement {
    d.shadow(focus_shadow())
}
fn focus_shadow() -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: rgb(ACCENT).into(),
        offset: Default::default(),
        blur_radius: px(0.),
        spread_radius: px(2.),
        inset: false,
    }]
}
pub(super) fn tab_stop(button: Stateful<Div>, keyboard: bool) -> Stateful<Div> {
    button.tab_index(0).when(keyboard, |d| d.focus(focus_ring))
}
pub(super) fn icon_control(symbol: &'static str, width: f32, height: f32, size: f32, hover: u32) -> Div {
    row()
        .w(px(width))
        .h(px(height))
        .flex_none()
        .justify_center()
        .rounded(px(8.))
        .group("sidebar-icon")
        .hover(move |d| d.bg(rgb(hover)))
        .child(
            icon(symbol).size(px(size)).text_color(rgb(ICON)).group_hover("sidebar-icon", |d| d.text_color(rgb(INK))),
        )
}
/// The small card above the machine row for an app or Manager update: its mark in the machine icon's column, a label
/// lined up with the machine name, and a quiet second line.
fn update_card(mark: impl IntoElement, title: &'static str, detail: String) -> Div {
    row()
        .flex_none()
        .gap(px(12.))
        .px(px(12.))
        .py(px(9.))
        .mb(px(6.))
        .rounded(px(8.))
        .bg(rgb(SELECTED))
        .child(div().size(px(20.)).flex_none().flex().items_center().justify_center().child(mark))
        .child(
            col()
                .min_w_0()
                .child(label(title, 14., INK).line_height(px(20.)).font_family("BasaltMedium").truncate())
                .child(label(detail, 13., SOFT).line_height(px(18.)).truncate()),
        )
}
fn update_icon(name: &'static str, color: u32) -> Svg {
    icon(name).size(px(20.)).text_color(rgb(color))
}
fn nav_item(name: &'static str, title: &'static str, selected: bool) -> Div {
    row()
        .px(px(12.))
        .gap(px(10.))
        .h(px(36.))
        .rounded(px(8.))
        .line_height(px(23.25))
        .text_size(px(15.))
        .text_color(rgb(if selected { INK } else { SOFT }))
        .when(selected, |d| d.bg(rgb(SELECTED)))
        .when(!selected, |d| d.hover(|d| d.bg(rgb(CARD)).text_color(rgb(INK))))
        .child(icon(name).text_color(rgb(if selected { SOFT } else { ICON })))
        .child(title)
}

impl Desktop {
    pub(super) fn side_toggle(&self, show: bool, cx: &Cx) -> Stateful<Div> {
        let name = if show { "Show" } else { "Hide" };
        let key = if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" };
        let body = icon_control("side", 36., 36., 20., CARD)
            .when(show, |d| d.mr(px(4.)))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        tab_stop(
            action(cx, if show { "expand" } else { "hide" }, body, State::toggle_sidebar),
            self.sidebar_keys.keyboard,
        )
        .tooltip(move |_, cx| cx.new(|_| Tip(format!("{name} sidebar ({key}+B)").into())).into())
    }
    pub(super) fn sidebar(&self, window: &Window, cx: &Cx) -> Div {
        let s = &self.s;
        let keyboard = self.sidebar_keys.keyboard;
        let show_logo = !cfg!(target_os = "macos") || window.is_fullscreen();
        let header = drag()
            // Windows moves and maximizes the window itself, where this says so; the button occludes it
            .when(cfg!(windows), |d| d.window_control_area(WindowControlArea::Drag))
            .pl(if show_logo { px(6.) } else { zoom::beside_buttons(88.) })
            .gap(px(10.))
            .when(show_logo, |d| d.child(img(self.logo.clone()).size(px(20.))))
            .child(
                label("Basalt", 15., INK)
                    .line_height(px(23.25))
                    .font_family("BasaltSemibold")
                    .flex_1()
                    .measure("brand", cx),
            )
            .child(self.side_toggle(false, cx));
        let nav = col()
            .flex_none()
            .mt(px(4.))
            .mb(px(10.))
            .gap(px(2.))
            .child(tab_stop(
                action(cx, "new", nav_item("plusc", "New chat", false), |s| s.open_chat(String::new())),
                keyboard,
            ))
            .children([(Models, "cube", "Models"), (Engine, "gauge", "Engine")].into_iter().map(
                |(page, symbol, title)| {
                    tab_stop(action(cx, title, nav_item(symbol, title, s.page == page), move |s| s.go(page)), keyboard)
                },
            ));
        let projects = row()
            .flex_none()
            .h(px(34.))
            .pl(px(12.))
            .pr(px(4.))
            .child(label("Projects", 13., DIM).line_height(px(20.15)).flex_1().measure("projects", cx))
            .child(
                tab_stop(
                    action(cx, "add-project", icon_control("fplus", 28., 28., 17., HOVER), |s| s.picker("project")),
                    keyboard,
                )
                .debug_selector(|| "add-project".into())
                .tooltip(|_, cx| cx.new(|_| Tip("Add a folder".into())).into()),
            );
        let rows = s.sidebar_rows();
        let marks = s.project_marks();
        let width = length(sidebar_width(s, window, cx)) - 2. * SIDEBAR_INSET;
        // rows of one height share a key: folding a project moves the others and measures none of them again
        let keys = rows.iter().map(|row| (ROW_HEIGHT + room_below(row)) as u64).collect::<Vec<_>>();
        let build = cx.processor(move |ui: &mut Desktop, i: usize, _, cx| {
            let row = &rows[i];
            let body = match *row {
                Row::Project { group, open } => ui.project_row(group, open, marks.get(group).copied(), cx),
                Row::Chat { at, .. } => ui.history_row(at, cx),
                Row::More { group, count } => {
                    more_row(cx, group, format!("Show {count} more"), ui.sidebar_keys.keyboard)
                }
                Row::Less { group } => more_row(cx, group, "Show less".into(), ui.sidebar_keys.keyboard),
            };
            div().mb(px(room_below(row))).child(body).into_any_element()
        });
        // the Tab key goes through every row
        let history = scroll("history")
            .measure("chat-list", cx)
            .mb(px(8.))
            .child(rows::measured(&self.sidebar_keys.heights, width, keys.into_iter(), build).all(keyboard));
        col()
            .measure("sidebar", cx)
            .relative()
            .w(sidebar_width(s, window, cx))
            .h_full()
            .flex_none()
            .bg(rgb(SIDE))
            .px(px(SIDEBAR_INSET))
            .pb(px(12.))
            .child(header)
            .child(nav)
            .child(projects)
            .child(history)
            .when_some(self.manager_update_row(cx), Div::child)
            .when(s.update_ready(), |d| {
                let next = text(&s.update["version"]).to_owned();
                d.child(action(
                    cx,
                    "update-ready",
                    update_card(update_icon("update", ACCENT), "Update ready", next).hover(|d| d.bg(rgb(HOVER))),
                    |s| s.open_tab(ServerTab::About),
                ))
            })
            .child(self.machine_row(cx))
            .child(self.sidebar_resize_handle(cx))
    }
    /// Drag strip on the sidebar's inner edge. The moves and release are
    /// handled on the root, so the drag keeps working outside the strip.
    fn sidebar_resize_handle(&self, cx: &Cx) -> Div {
        div()
            .absolute()
            .right_0()
            .top_0()
            .bottom_0()
            .w(px(6.))
            .cursor(CursorStyle::ResizeLeftRight)
            .hover(|d| d.bg(rgba(0xffffff14)))
            .debug_selector(|| "sidebar-resize".into())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|ui, e: &MouseDownEvent, w, cx| {
                    ui.resize_drag = Some(ResizeDrag {
                        side: ResizeSide::Left,
                        start_x: e.position.x,
                        start_width: sidebar_width_for(&ui.s, w, cx, ui.s.sidebar_width),
                    });
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
    }
    /// While the current machine's Manager updates: a hex loader and the version it installs. While it waits for the
    /// engine: that it is pending, or what to do, opening the Engine page.
    fn manager_update_row(&self, cx: &Cx) -> Option<Stateful<Div>> {
        match self.s.manager_updating()? {
            "updating" => {
                let loader = steps::small_spinner();
                let version = env!("CARGO_PKG_VERSION").to_owned();
                Some(update_card(loader, "Updating Manager", version).id("manager-updating"))
            }
            "busy" => {
                Some(update_card(update_icon("clock", DIM), "Update pending", "Engine busy".into()).id("manager-busy"))
            }
            "waiting" => Some(action(
                cx,
                "manager-waiting",
                update_card(update_icon("stop", ACCENT), "Stop engine", "To update Manager".into())
                    .hover(|d| d.bg(rgb(HOVER))),
                |s| s.go(Engine),
            )),
            _ => None,
        }
    }
    /// A row of the list: its face, then at the end what it has to say, or its menu while it is the open chat, under
    /// the pointer, or in use.
    fn list_row(&self, item: Item, face: Div, cx: &Cx) -> Stateful<Div> {
        let Item { id, tip, active, menu, mark, press, options } = item;
        let open = menu.is_some();
        let hovered = self.sidebar_keys.hovered.as_ref() == Some(&id);
        let key = self.sidebar_keys.keyboard;
        let full = open || hovered || active || mark.is_some();
        let face = face
            .size_full()
            .rounded(px(8.))
            .pr(px(if full && options.is_some() { 36. } else { 12. }))
            .when(active, |d| d.bg(rgb(SELECTED)))
            .when(!active, |d| d.group_hover("recent", |d| d.bg(rgb(CARD))));
        let name = id.clone();
        let button = tab_stop(action(cx, SharedString::from(id.clone()), face, press), key)
            .debug_selector(move || name)
            .when(!tip.is_empty(), |d| d.tooltip(move |_, cx| cx.new(|_| Tip(tip.clone().into())).into()));
        let slot = || row().absolute().right(px(4.)).top(px(DOTS_TOP)).size(px(DOTS)).justify_center();
        let more = options.map(|options| {
            let ink = if open { INK } else { ICON };
            let dots = row()
                .size(px(DOTS))
                .justify_center()
                .group("sidebar-icon")
                .hover(|d| d.bg(rgb(HOVER)))
                .child(
                    icon("dots")
                        .size(px(16.))
                        .text_color(rgb(ink))
                        .group_hover("sidebar-icon", |d| d.text_color(rgb(INK))),
                )
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .absolute()
                .right(px(4.))
                .top(px(DOTS_TOP))
                .rounded(px(7.))
                .when(open, |d| d.bg(rgb(HOVER)))
                .when(open || hovered, |d| d.measure(format!("options-{id}"), cx))
                .when(!open && !active, |d| d.opacity(0.).group_hover("recent", |d| d.opacity(1.)));
            overlays::menu_trigger(cx, format!("more-{id}"), dots, open, options)
                .tab_index(0)
                .when(key, |d| d.focus(|d| focus_ring(d.opacity(1.))))
        });
        let mark = mark.filter(|_| !active && !open && !hovered).map(|mark| {
            slot().measure(format!("mark-{id}"), cx).child(match mark {
                Mark::Waiting => steps::pulsing_hexagon(WARN, 10., 11.),
                Mark::Running => steps::small_spinner().into_any_element(),
                Mark::Commands(n) => row()
                    .gap(px(1.))
                    .child(icon("run").size(px(14.)).text_color(rgb(DIM)))
                    .when(n > 1, |d| d.child(label(n.to_string(), 12., DIM)))
                    .into_any_element(),
            })
        });
        div()
            .relative()
            .mt(px(2.))
            .h(px(ROW_HEIGHT - 2.))
            .flex_none()
            .group("recent")
            .id(SharedString::from(format!("recent-{id}")))
            .on_hover(cx.listener(move |ui, on, _, cx| {
                let hover = &mut ui.sidebar_keys.hovered;
                if *on {
                    *hover = Some(id.clone());
                } else if hover.as_ref() == Some(&id) {
                    *hover = None;
                }
                cx.notify()
            }))
            .child(button)
            .children(mark)
            .children(more)
            .when_some(menu, |d, items| {
                d.child(
                    div().absolute().top(px(DOTS_TOP + DOTS + 4.)).right(px(4.)).child(deferred(
                        anchored()
                            .anchor(Anchor::TopRight)
                            .snap_to_window_with_margin(Edges { bottom: px(11.6), ..Default::default() })
                            .child(items),
                    )),
                )
            })
    }
    fn history_row(&self, at: usize, cx: &Cx) -> Stateful<Div> {
        let s = &self.s;
        let chat = &s.chats[at];
        let id = text(&chat["id"]).to_owned();
        let title = text(&chat["title"]).to_owned();
        let active = s.page == Chat && s.chat.id == id;
        let open = s.modal.as_deref() == Some("chat-options") && s.data("selected-chat")["id"] == id;
        let row_id = format!("chat-{id}");
        let ink = if active || self.sidebar_keys.hovered.as_ref() == Some(&row_id) { INK } else { SOFT };
        let face = row()
            .pl(px(39.))
            .when(s.pinned(&id), |d| d.child(icon("star").size(px(13.)).mr(px(5.)).text_color(rgb(ACCENT))))
            .child(ellipsized(title.clone(), "Geist", 15., ink));
        let target = id.clone();
        let item = Item {
            tip: title,
            active,
            menu: open.then(|| {
                self.row_menu(
                    [
                        ("rename-chat", "edit", "Rename"),
                        ("pin-chat", "star", if s.pinned(&id) { "Unpin" } else { "Pin" }),
                        ("delete-chat", "trash", "Delete"),
                    ],
                    chat_option,
                    cx,
                )
            }),
            mark: s.chat_mark(&id),
            press: Box::new(move |s| s.open_chat(id.clone())),
            options: Some(Box::new(move |s| s.open_chat_menu(&target))),
            id: row_id,
        };
        self.list_row(item, face, cx)
    }
    fn project_row(&self, group: usize, open: bool, mark: Option<Option<Mark>>, cx: &Cx) -> Stateful<Div> {
        let s = &self.s;
        let g = &s.groups()[group];
        let id = text(&g.folder["id"]).to_owned();
        // chats saved without a folder are kept together, and leave one by one
        let loose = g.folder.is_null();
        let name = if loose { "No folder" } else { text(&g.folder["name"]) }.to_owned();
        let face = row()
            .gap(px(10.))
            .pl(px(12.))
            .child(icon(if open { "folder-open" } else { "folder" }).text_color(rgb(ICON)))
            .map(|d| {
                if g.parent.is_empty() {
                    return d.child(ellipsized(name, "Geist", 15., INK));
                }
                d.child(label(name, 15., INK).line_height(px(23.25)).min_w_0().truncate()).child(
                    label(g.parent.clone(), 15., DIM)
                        .line_height(px(23.25))
                        .flex_none()
                        .max_w(relative(0.45))
                        .truncate(),
                )
            });
        let menu = s.modal.as_deref() == Some("project-options") && s.groups.selected == id && !loose;
        let target = id.clone();
        let item = Item {
            id: format!("project-{id}"),
            tip: start_view::project_path(text(&g.folder["path"])),
            active: false,
            menu: menu.then(|| {
                self.row_menu(
                    [("new-chat-here", "plusc", "New chat here"), ("remove-project", "trash", "Remove")],
                    |s, i| s.project_action(i == 1),
                    cx,
                )
            }),
            // an open project shows its chats, and they say it themselves
            mark: mark.flatten().filter(|_| !open),
            press: Box::new(move |s| s.toggle_fold(group)),
            options: (!loose).then(|| Box::new(move |s: &mut State| s.open_project_menu(&target)) as Press),
        };
        self.list_row(item, face, cx)
    }
    fn row_menu<const N: usize>(
        &self,
        choices: [(&'static str, &'static str, &'static str); N],
        pick: fn(&mut State, usize),
        cx: &Cx,
    ) -> Div {
        let items = col().gap(px(1.)).children(choices.into_iter().enumerate().map(|(i, (id, symbol, title))| {
            let body = menu_row(symbol)
                .when(self.sidebar_keys.keyboard && self.sidebar_keys.index == i, |d| d.shadow(focus_shadow()))
                .child(label(title, 14., INK).line_height(px(21.7)));
            action(cx, id, body, move |s| pick(s, i)).debug_selector(move || id.into())
        }));
        overlays::popover(items, cx).w(px(200.)).measure("chat-menu", cx)
    }
    pub(super) fn remove_project_dialog(&self, cx: &Cx) -> Div {
        let s = &self.s;
        let Some(g) = s.selected_project() else { return div() };
        let (chats, running) = s.project_chats(g);
        let its = match chats {
            0 => String::new(),
            1 => "1 chat and ".into(),
            n => format!("{n} chats and "),
        };
        let end = match running {
            0 => String::new(),
            1 => " One chat is still running and will stop.".into(),
            n => format!(" {n} chats are still running and will stop."),
        };
        let body = dialog_body()
            .child(dialog_heading(format!("Remove {}?", text(&g.folder["name"]))).measure("dialog-heading", cx))
            .child(dialog_summary(format!(
                "Its {its}allowed commands are deleted from Basalt. The files in the folder stay.{end}"
            )));
        let actions = dialog_actions()
            .child(self.dialog_action(cx, "chat-cancel", dialog_cancel(), false, |s| s.modal = None))
            .child(self.dialog_action(
                cx,
                "chat-confirm",
                dialog_danger("Remove"),
                true,
                State::confirm_remove_project,
            ));
        action_dialog(dialog_card().measure("chat-dialog", cx), body, actions, cx)
    }
    pub(super) fn history_dialog(&self, mode: &str, cx: &Cx) -> Div {
        let deleting = mode == "delete-chat";
        let title = text(&self.s.data("selected-chat")["title"]);
        let ends = match self.s.jobs_of(text(&self.s.data("selected-chat")["id"])).len() {
            0 => String::new(),
            1 => " The command it runs in the background ends.".into(),
            n => format!(" The {n} commands it runs in the background end."),
        };
        let (heading, body, yes) = if deleting {
            let title = if title.is_empty() { "this chat" } else { title };
            (
                "Delete this chat?",
                format!("\"{title}\" and its replies are deleted. Files it changed stay as they are.{ends}"),
                "Delete",
            )
        } else {
            ("Rename this chat", "The name shows in the sidebar and the title bar.".into(), "Rename")
        };
        let invalid = !deleting && self.s.field("rename").trim().is_empty();
        let cancel = self.dialog_action(cx, "chat-cancel", dialog_cancel(), false, |s| s.modal = None);
        let accept = if invalid {
            dialog_disabled(yes)
        } else if deleting {
            dialog_danger(yes)
        } else {
            dialog_accept(yes)
        };
        let body = dialog_body()
            .child(dialog_heading(heading).mr(px(12.)).measure("dialog-heading", cx))
            .child(dialog_summary(body))
            .when(!deleting, |d| {
                d.child(
                    col().gap(px(6.)).mt(px(6.)).child(label("Name", 13., SOFT).line_height(px(20.15))).child(
                        row()
                            .measure("chat-name", cx)
                            .h(px(38.))
                            .bg(rgb(SELECTED))
                            .px(px(12.))
                            .rounded(px(8.))
                            .child(self.inputs["rename"].clone()),
                    ),
                )
            })
            .when(invalid, |d| d.child(label("Give it a name.", 14., RED).line_height(px(21.7))));
        let actions = dialog_actions().child(cancel).child(
            self.dialog_action(cx, "chat-confirm", accept, true, State::confirm_chat_action)
                .when(invalid, |d| d.cursor_default()),
        );
        action_dialog(dialog_card().measure("chat-dialog", cx), body, actions, cx)
    }

    pub(super) fn dialog_action(
        &self,
        cx: &Cx,
        id: &'static str,
        face: Div,
        primary: bool,
        f: impl Fn(&mut State) + 'static,
    ) -> Stateful<Div> {
        let keys = &self.sidebar_keys;
        action(cx, id, div().rounded(px(8.)).child(face), f)
            .track_focus(if primary { &keys.confirm } else { &keys.cancel })
            .debug_selector(move || id.into())
            .when(keys.keyboard, |d| d.focus(focus_ring))
    }
}
fn machine_icon(m: &V) -> &'static str {
    if m["kind"] == "local" { "laptop" } else { "server" }
}
fn status_mark(s: &State, m: &V) -> AnyElement {
    use basalt_desktop::machines::ServerStatus::*;
    let status = s.server_status(m);
    let color = match status {
        Ready => GREEN,
        Starting => 0xd9a35a,
        Idle => ICON,
        Offline => RED,
    };
    if status == Starting {
        steps::pulsing_hexagon(color, 10., 11.)
    } else {
        steps::status_hexagon(color).into_any_element()
    }
}
fn pick_server(s: &mut State, index: usize) {
    if let Some(m) = list(&s.machines).get(index) {
        s.select(m.clone());
    } else if index == list(&s.machines).len() && s.can_add_local() {
        s.local();
    } else {
        s.add_server();
    }
}
impl Desktop {
    fn machine_row(&self, cx: &Cx) -> Div {
        let s = &self.s;
        let keys = &self.sidebar_keys;
        let machine = row()
            .flex_1()
            .min_w_0()
            .rounded(px(8.))
            .gap(px(12.))
            .px(px(12.))
            .py(px(10.))
            .child(icon(machine_icon(&s.machine)).size(px(20.)).text_color(rgb(DIM)))
            .child(
                row()
                    .min_w_0()
                    .gap(px(8.))
                    .child(
                        label(if s.machine.is_null() { "No server" } else { s.name() }.to_owned(), 15., INK)
                            .line_height(px(23.25))
                            .font_family("BasaltMedium")
                            .min_w_0()
                            .truncate()
                            .measure("machine-name", cx),
                    )
                    // Optically center the mark on the server name's lowercase letters.
                    .child(div().flex_none().relative().top(px(1.)).child(status_mark(s, &s.machine))),
            );
        let trigger = overlays::menu_trigger(cx, "machines", machine, s.menu, State::toggle_servers)
            .track_focus(&keys.machine)
            .when(keys.keyboard && !s.menu, |d| d.focus(focus_ring));
        let settings =
            action(cx, "settings", icon_control("gear", 34., 32., 18., HOVER).mr(px(4.)), |s| s.go(Settings))
                .tooltip(|_, cx| cx.new(|_| Tip("Settings".into())).into());
        row()
            .measure("machine-row", cx)
            .flex_none()
            .rounded(px(8.))
            .hover(|d| d.bg(rgb(CARD)))
            .when(s.menu, |d| d.bg(rgb(CARD)))
            .when(keys.keyboard, |d| d.in_focus(|d| d.bg(rgb(CARD))))
            .child(trigger)
            .child(tab_stop(settings, keys.keyboard))
    }
    pub(super) fn servers(&self, window: &Window, cx: &Cx) -> Div {
        let s = &self.s;
        let keys = &self.sidebar_keys;
        let machines = list(&s.machines);
        let row_for = |i: usize, machine: Option<&V>, symbol: &'static str, title: &str| {
            let current = machine.is_some_and(|m| m["id"] == s.machine["id"]);
            let focused = keys.keyboard && keys.index == i;
            let mut item = row()
                .flex_none()
                .px(px(8.))
                .py(px(7.))
                .gap(px(10.))
                .rounded(px(4.))
                .when(current, |d| d.bg(rgb(HOVER)))
                .when(focused && !current, |d| d.bg(rgb(SELECTED)))
                .when(!current, |d| d.hover(|d| d.bg(rgb(SELECTED))))
                .when(focused && current, |d| {
                    d.relative().child(div().absolute().inset_0().rounded(px(4.)).border_1().border_color(rgb(ICON)))
                })
                .when(machine.is_some(), |d| {
                    d.child(icon("check").size(px(16.)).text_color(rgb(ACCENT)).when(!current, |d| d.opacity(0.)))
                })
                .child(icon(symbol).size(px(16.)).text_color(rgb(ICON)))
                .child(ellipsized(title.to_owned(), "Geist", 14., INK));
            if let Some(m) = machine {
                item = item.child(div().pl(px(8.)).flex_none().child(status_mark(s, m)));
            }
            let id = match machine {
                Some(_) if current => "server-current".into(),
                Some(m) => format!("server-{}", text(&m["id"])),
                None if symbol == "plus" => "server-add".into(),
                None => "add-local".into(),
            };
            action(cx, SharedString::from(id), item, move |s| pick_server(s, i))
        };
        let content = col()
            .id("server-list")
            .overflow_y_scroll()
            .track_scroll(&keys.server_scroll)
            .max_h(window.viewport_size().height - px(90.))
            .gap(px(2.))
            .child(label("Servers", 12., DIM).px(px(8.)).pt(px(6.)).pb(px(4.)).line_height(px(18.6)).flex_none())
            .children(machines.iter().enumerate().map(|(i, m)| row_for(i, Some(m), machine_icon(m), text(&m["name"]))))
            .child(div().h(px(1.)).my(px(4.)).mx(px(2.)).bg(rgb(HOVER)).flex_none())
            .when(s.can_add_local(), |d| d.child(row_for(machines.len(), None, "laptop", "Use this PC")))
            .child(row_for(machines.len() + usize::from(s.can_add_local()), None, "plus", "Add server"));
        div()
            .absolute()
            .bottom(px(61.25))
            .left(px(SIDEBAR_INSET))
            .w(sidebar_width(s, window, cx) - px(2. * SIDEBAR_INSET))
            .measure("server-menu", cx)
            .child(
                overlays::popover(div().child(content), cx)
                    .w_full()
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
                    }]),
            )
    }
    pub(super) fn sync_sidebar(&mut self, w: &mut Window, cx: &mut Cx) {
        let keys = &mut self.sidebar_keys;
        if self.s.menu && !keys.server_open {
            keys.index =
                list(&self.s.machines).iter().position(|m| m["id"] == self.s.machine["id"]).unwrap_or_default();
            keys.machine.focus(w, cx);
            keys.server_scroll.scroll_to_item(keys.index + 1);
        }
        keys.server_open = self.s.menu;
        if self.s.modal != self.focused_modal {
            match self.s.modal.as_deref() {
                Some("chat-options" | "project-options") => {
                    keys.index = 0;
                    self.focus.focus(w, cx);
                }
                Some("delete-chat" | "remove-project" | "bench-confirm" | "bench-failed" | "switch") => {
                    keys.confirm.focus(w, cx)
                }
                Some("bench-running" | "engine-confirm") => keys.cancel.focus(w, cx),
                _ => (),
            }
        }
        if self.s.side_off {
            keys.hovered = None;
        }
    }
    pub(super) fn dialog_tab(&mut self, reverse: bool, w: &mut Window, cx: &mut Cx) {
        let k = &mut self.sidebar_keys;
        k.keyboard = true;
        let mut controls = Vec::new();
        let rename = self.s.modal.as_deref() == Some("rename-chat");
        if rename {
            controls.push(self.inputs["rename"].focus_handle(cx));
        }
        controls.push(k.cancel.clone());
        if !rename || !self.s.field("rename").trim().is_empty() {
            controls.push(k.confirm.clone());
        }
        let n = controls.len();
        let index = controls.iter().position(|h| h.is_focused(w)).unwrap_or(0);
        controls[(index + if reverse { n - 1 } else { 1 }) % n].focus(w, cx);
    }
    pub(super) fn mouse_sidebar(&mut self, _: &MouseDownEvent, _: &mut Window, cx: &mut Cx) {
        self.sidebar_keys.consumed_key = None;
        if self.sidebar_keys.keyboard {
            self.sidebar_keys.keyboard = false;
            cx.notify();
        }
    }
    // GPUI activates focused buttons on key-up. A menu choice handled on key-down
    // must not also activate the new dialog default or the restored trigger.
    pub(super) fn sidebar_key_up(&mut self, e: &KeyUpEvent, w: &mut Window, cx: &mut Cx) {
        if self.sidebar_keys.consumed_key.as_deref() == Some(e.keystroke.key.as_str()) {
            self.sidebar_keys.consumed_key = None;
            w.prevent_default();
            cx.stop_propagation();
        }
    }
    pub(super) fn sidebar_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Cx) -> bool {
        let handled = self.handle_sidebar_key(e, w, cx);
        self.sidebar_keys.consumed_key =
            (handled && matches!(e.keystroke.key.as_str(), "enter" | "space")).then(|| e.keystroke.key.clone());
        handled
    }
    fn handle_sidebar_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Cx) -> bool {
        let s = &mut self.s;
        if !s.page.shell() {
            return false;
        }
        let k = &mut self.sidebar_keys;
        let key = e.keystroke.key.as_str();
        let shift = e.keystroke.modifiers.shift;
        let modal = s.modal.as_deref();
        if matches!(modal, Some("switch" | "engine-confirm")) {
            match key {
                "tab" => self.dialog_tab(shift, w, cx),
                "enter" | "space" if k.cancel.is_focused(w) => s.modal = None,
                "enter" | "space" if modal == Some("engine-confirm") => s.confirm_engine(),
                "enter" | "space" => s.confirm_switch(),
                _ => return false,
            }
            return true;
        }
        if matches!(modal, Some("bench-confirm" | "bench-failed" | "bench-running")) {
            match key {
                "tab" if modal != Some("bench-running") => self.dialog_tab(shift, w, cx),
                "tab" => k.keyboard = true,
                "enter" | "space" if modal == Some("bench-confirm") && !k.cancel.is_focused(w) => s.run_benchmark(),
                "enter" | "space" => s.close_benchmark(),
                _ => return false,
            }
            return true;
        }
        if matches!(modal, Some("rename-chat" | "delete-chat" | "remove-project")) {
            match key {
                "tab" => self.dialog_tab(shift, w, cx),
                "enter" | "space" => {
                    if k.cancel.is_focused(w) {
                        s.modal = None
                    } else if modal == Some("remove-project") {
                        s.confirm_remove_project()
                    } else {
                        s.confirm_chat_action()
                    }
                }
                _ => return false,
            }
            return true;
        }
        if matches!(modal, Some("chat-options" | "project-options")) {
            match key {
                "tab" => {
                    let count = if modal == Some("chat-options") { 3 } else { 2 };
                    let step = if shift { count - 1 } else { 1 };
                    k.index = if k.keyboard {
                        (k.index + step) % count
                    } else if shift {
                        count - 1
                    } else {
                        0
                    };
                    k.keyboard = true;
                }
                "enter" | "space" if k.keyboard && modal == Some("chat-options") => chat_option(s, k.index),
                "enter" | "space" if k.keyboard => s.project_action(k.index == 1),
                _ => return false,
            }
            return true;
        }
        if modal.is_some() {
            return false;
        }
        if s.menu {
            let len = list(&s.machines).len();
            let last = len + usize::from(s.can_add_local());
            k.index = match key {
                "up" => k.index.saturating_sub(1),
                "down" => (k.index + 1).min(last),
                "home" => 0,
                "end" => last,
                "escape" => {
                    s.menu = false;
                    k.machine.focus(w, cx);
                    return true;
                }
                "enter" | "space" => {
                    pick_server(s, k.index);
                    return true;
                }
                "tab" => {
                    s.menu = false;
                    if shift {
                        w.focus_prev(cx)
                    } else {
                        w.focus_next(cx)
                    }
                    return true;
                }
                _ => return false,
            };
            k.keyboard = true;
            k.server_scroll.scroll_to_item(k.index + if k.index >= len { 2 } else { 1 });
            return true;
        }
        if matches!(key, "up" | "down") && k.machine.is_focused(w) && !s.side_off {
            k.keyboard = true;
            s.toggle_servers();
            return true;
        }
        if key == "tab" {
            k.keyboard = true;
            if shift {
                w.focus_prev(cx)
            } else {
                w.focus_next(cx)
            }
            return true;
        }
        false
    }
}

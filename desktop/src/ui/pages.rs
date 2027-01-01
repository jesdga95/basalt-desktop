use super::{shell::*, *};
use basalt_desktop::model_names::file_name;

const RAISED: u32 = 0x1e1f23;
/// The corner radius of `card()`. `overflow_hidden` clips to the rectangle, not the rounded corners, so a child
/// that paints its own background at the card's edge takes this radius on the corners it shares with the card.
const CARD_RADIUS: f32 = 10.;

pub(super) fn line_card() -> Div {
    row().w_full().gap(px(12.)).min_h(px(68.)).py(px(12.)).border_b_1().border_color(rgba(0xffffff10)).flex_none()
}

/// A solid rounded card for one block that belongs together: About's version card, a status summary, a group of
/// settings. Rows inside keep their faint separators, except the last one.
pub(super) fn card() -> Div {
    col().w_full().flex_none().rounded(px(CARD_RADIUS)).bg(rgb(CARD)).overflow_hidden()
}
/// A card's raised footer strip, such as the version card's Auto-download row. It is always the card's last child.
pub(super) fn card_foot() -> Div {
    row().w_full().flex_none().gap(px(12.)).px(px(20.)).py(px(12.)).bg(rgb(RAISED)).rounded_b(px(CARD_RADIUS))
}
/// A list of rows inside a card: side padding, and no separator under the last row.
pub(super) fn card_rows(rows: Vec<Div>) -> Div {
    let n = rows.len();
    card().px(px(20.)).children(rows.into_iter().enumerate().map(|(i, r)| r.when(i + 1 == n, |d| d.border_b_0())))
}

pub(super) fn line_name(name: impl Into<SharedString>) -> Div {
    label(name, 15., 0xe9eaec).line_height(px(23.25)).font_family("BasaltMedium").truncate()
}

/// A row's label over its 13px secondary line.
pub(super) fn line_text(name: impl Into<SharedString>, detail: impl Into<SharedString>) -> Div {
    col().flex_1().min_w_0().child(line_name(name)).child(line_detail(detail))
}
pub(super) fn line_detail(detail: impl Into<SharedString>) -> Div {
    label(detail, 13., SOFT).line_height(px(20.15)).truncate()
}
/// The file of the pack at `path`, as a row's secondary line. A long one gives way in the middle: the end is often what
/// tells two packs of a model apart. Hovered, it is whole, with `more` after it.
pub(super) fn pack_line(id: impl Into<ElementId>, path: &str, more: &str) -> Stateful<Div> {
    let file = file_name(path).to_owned();
    let whole = SharedString::from(if more.is_empty() { file.clone() } else { format!("{file} · {more}") });
    row()
        .id(id)
        .min_w_0()
        .flex_1()
        .child(ellipsized_middle(file, "Geist", 13., SOFT))
        .tooltip(move |_, cx| cx.new(|_| Tip(whole.clone())).into())
}
pub(crate) fn line(name: impl Into<SharedString>, detail: impl Into<SharedString>) -> Div {
    line_card().child(line_text(name, detail))
}
pub(super) fn section_title(name: &'static str) -> Div {
    label(name, 16., FG).font_family("BasaltSemibold").line_height(px(23.)).flex_none()
}
pub(super) fn meter(fraction: f64, color: u32) -> Div {
    div()
        .w_full()
        .flex_none()
        .h(px(4.))
        .rounded(px(2.))
        .overflow_hidden()
        .bg(rgb(0x2c2e32))
        .child(div().h_full().rounded(px(2.)).w(relative(fraction.clamp(0., 1.) as f32)).bg(rgb(color)))
}
pub(super) fn tool(title: &'static str, symbol: Option<&'static str>) -> Div {
    row()
        .h(px(36.))
        .gap(px(8.))
        .px(px(14.))
        .flex_none()
        .bg(rgb(0x202125))
        .border_1()
        .border_color(rgb(0x36373b))
        .rounded(px(8.))
        .hover(|d| d.bg(rgb(0x2a2b30)))
        .when_some(symbol, |d, k| d.child(icon(k).size(px(16.)).text_color(rgb(SOFT))))
        .text_size(px(14.))
        .text_color(rgb(FG))
        .font_family("BasaltMedium")
        .child(title)
}
pub(super) fn tab_link(cx: &Cx, id: &'static str, word: impl Into<SharedString>, tab: ServerTab) -> Stateful<Div> {
    action(
        cx,
        id,
        row()
            .measure(id, cx)
            .gap(px(4.))
            .child(label(word, 13., SOFT))
            .child(icon("chev").size(px(14.)).text_color(rgb(SOFT))),
        move |s| s.open_tab(tab),
    )
}
pub(super) fn selection(s: &State, cx: &Cx, key: &'static str, options: &[&str]) -> Div {
    use fields_view::{Choice, Select};
    let value = s.data(key).as_str().filter(|v| options.contains(v)).unwrap_or(options[0]);
    let items = options.iter().map(|&v| Choice::new(v, v, "", v == value)).collect();
    Select { key, id: key, display: value.into(), hint: String::new(), items }.field(s, cx, true, |s, k, v| {
        s.cache.insert(k.into(), json!(v));
    })
}
fn tabs(s: &State, width: f32, cx: &Cx) -> Div {
    let narrow = width < 650.;
    let mut strip = row()
        .flex_none()
        .w_full()
        .border_b_1()
        .border_color(rgb(0x292a2d))
        .gap(px(if narrow { 13. } else { 25. }))
        .flex_wrap();
    for &t in ServerTab::for_page(s.page) {
        let on = t == s.tab();
        let id = SharedString::from(format!("tab-{}", t.title()));
        let face = row()
            .gap(px(6.))
            .pb(px(11.))
            .pt(px(5.))
            .border_b_2()
            .border_color(if on { rgb(ACCENT) } else { rgb(0x0f1011) })
            .child(
                label(t.title(), if narrow { 12.5 } else { 14. }, if on { FG } else { SOFT })
                    .font_family("BasaltMedium")
                    .whitespace_nowrap()
                    .hover(|d| d.text_color(rgb(0xffffff))),
            )
            .when(t == ServerTab::Versions && s.switching(), |d| d.child(steps::pulsing_hexagon(0xd9a35a, 10., 11.)))
            .when(t == ServerTab::Catalog && s.unfinished().0 > 0, |d| {
                let (count, running) = s.unfinished();
                d.child(label(count.to_string(), 12., if running { ACCENT } else { SOFT }))
            });
        strip = strip.child(action(cx, id.clone(), face.measure(id, cx), move |s| s.open_tab(t)));
    }
    strip = strip.child(div().flex_1());
    match s.page {
        Page::Engine => strip.child(engine_view::check_link(s, narrow, cx)),
        Page::Models if s.tab() != ServerTab::Storage && width > 540. => strip.child(model_list::sort_control(s, cx)),
        _ => strip,
    }
}

fn header(s: &State, width: f32, cx: &Cx) -> Div {
    let crumb = action(
        cx,
        "manage-connections",
        row()
            .gap(px(7.))
            .child(icon("server").size(px(16.)).text_color(rgb(SOFT)))
            .child(label(s.name().to_owned(), 14., SOFT).truncate())
            .when(s.page == Page::Engine, |d| d.child(label(" /  Engine", 14., SOFT))),
        |s| s.open_tab(ServerTab::Connections),
    );
    let (title, detail, tools) = match s.page {
        Page::Engine => engine_view::header(s, width, cx),
        Page::Models => {
            let mut meta =
                row().gap(px(10.)).child(label(format!("{} installed", list(&s.models["local"]).len()), 13., SOFT));
            if let Some(n) = settings_view::model_disk(s)["free_mib"].as_f64() {
                meta = meta.child(label("·", 13., MUTED)).child(tab_link(
                    cx,
                    "models-disk",
                    format!("{} free", panels::file_size(n * 1048576.)),
                    ServerTab::Storage,
                ))
            }
            (
                "Models".into(),
                meta,
                row().child(action(cx, "add-file", tool("Add file", Some("plus")).measure("add-file", cx), |s| {
                    s.picker("server-pack")
                })),
            )
        }
        _ => {
            let count = |n: usize, word: &str| format!("{n} {word}{}", if n == 1 { "" } else { "s" });
            let color = if s.connected { GREEN } else { MUTED };
            let meta = row()
                .gap(px(8.))
                .child(steps::status_hexagon(color))
                .child(label(if s.connected { "Connected" } else { "Disconnected" }, 13., color))
                .child(label(
                    format!(
                        " · {} · {}",
                        count(list(&s.machines).len(), "server"),
                        count(list(s.data("/m/v1/devices")).len(), "paired device")
                    ),
                    13.,
                    SOFT,
                ));
            (
                "Settings".into(),
                meta,
                row()
                    .when(s.tab() == ServerTab::Connections, |d| {
                        d.child(action(cx, "settings-add", tool("Add server", Some("plus")), State::add_server))
                    })
                    .when(s.tab() == ServerTab::Diagnostics, |d| d.child(settings_view::copy_report(s, cx))),
            )
        }
    };
    let stacked = s.page != Page::Engine && width < 640.;
    let compact = s.page == Page::Engine && width < 310.;
    let identity = col()
        .gap(px(4.))
        .min_w_0()
        .when(!stacked, |d| d.flex_1())
        .child(
            label(title, if compact { 22. } else { 30. }, FG)
                .font_family("BasaltSemibold")
                .line_height(px(37.))
                .truncate()
                .measure("page-title", cx),
        )
        .child(detail.measure("page-sub", cx));
    let top = if stacked { col().gap(px(14.)) } else { row().w_full().gap(px(12.)) };
    col()
        .w_full()
        .flex_none()
        .child(row().child(crumb))
        .child(top.mt(px(12.)).mb(px(18.)).child(identity).child(tools))
        .child(tabs(s, width, cx))
}
impl Desktop {
    pub fn server_page(&self, window: &Window, cx: &Cx) -> Div {
        let s = &self.s;
        let pad = if workspace_width(s, window, cx) < 680. { 16. } else { 32. };
        let width = (workspace_width(s, window, cx) - 2. * pad).clamp(1., 936.);
        let body = match s.page {
            Page::Models => self.models(width, cx),
            Page::Engine => self.engine(width, window, cx),
            Page::Settings => self.settings(width, cx),
            _ => unreachable!(),
        };
        let fill = s.tab() == ServerTab::Log;
        let contents = col()
            .w_full()
            .max_w(px(936.))
            .flex_none()
            .when(fill, |d| d.flex_grow_1())
            .gap(px(24.))
            .child(header(s, width, cx))
            .child(body.w_full().flex_none().when(fill, |d| d.flex_grow_1()));
        col()
            .relative()
            .overflow_hidden()
            .flex_1()
            .h_full()
            .min_w_0()
            .child(img(self.art.clone()).absolute().right_0().bottom_0().w(px(1060.)).h(px(596.)).opacity(0.10))
            .child(
                scroll(s.tab().title())
                    .when(s.shows_config(), |d| d.track_scroll(&self.settings_scroll))
                    .items_center()
                    .px(px(pad))
                    .pt(px(18.))
                    .pb(px(34.))
                    .child(contents),
            )
    }

    pub(super) fn server_dialog(&self, mode: &str, cx: &Cx) -> Div {
        let s = &self.s;
        let details = match mode {
            "system-info" => ("System".into(), engine_view::system(s)),
            "request-info" => engine_view::request_info(s),
            "slot-info" => engine_view::slot_info(s),
            "engine-keep" | "remove-setting" => return self.preference_dialog(mode, cx),
            "cache-limit" | "clear-cache" => return self.cache_dialog(mode).show(s, cx),
            "cancel-pack" => {
                let file = text(&s.data("cancel-pack")["file"]);
                return DialogPrompt::new(
                    "Cancel the download?",
                    format!("The partial download of {file} will be deleted. Any installed copy stays in place."),
                    "Cancel the download",
                    State::cancel_pack,
                )
                .cancel_label("Keep it")
                .destructive()
                .show(s, cx);
            }
            "rollback" => {
                let prompt = DialogPrompt::new(
                    "Roll back the config?",
                    "This restores the selected save and keeps the current file in Earlier saves.",
                    "Roll back",
                    State::rollback,
                );
                return if s.server["state"] == "running" {
                    prompt.child(dialog_summary("Restart the engine to use the restored settings."))
                } else {
                    prompt
                }
                .show(s, cx);
            }
            "config" | "config-review" => {
                return self
                    .detail_dialog(("basalt_config.json".into(), self.config_dialog(mode == "config-review", cx)), cx);
            }
            _ => unreachable!(),
        };
        self.detail_dialog((details.0, col().child(scroll("info-scroll").flex_initial().child(details.1))), cx)
    }
}

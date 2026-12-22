use super::{panels::file_size, shell::*, sidebar::icon_control, *};
use basalt_common::packs;
use basalt_desktop::{
    downloads::progress,
    fit::{card_name, context, rejected, restart_warning, verdict},
    recommendation::inputs,
};

const INK: u32 = 0xe9eaec;
const DIM: u32 = 0x74777e;
const ICON: u32 = 0x5f6268;
const WARN: u32 = 0xd9a35a;

#[derive(Default)]
struct Model<'a> {
    catalog: Option<&'a V>,
    local: Option<&'a V>,
    active: Option<(&'a str, &'a V)>,
    paused: Option<&'a V>,
    loaded: bool,
}
impl Model<'_> {
    fn id(&self) -> &str {
        self.catalog.map_or("", |m| text(&m["id"]))
    }
    fn name(&self) -> &str {
        if let Some(m) = self.catalog {
            return m["name"].as_str().unwrap_or(self.id());
        }
        if let Some(p) = self.local {
            return p["name"].as_str().unwrap_or(text(&p["file"]));
        }
        self.active.map_or_else(|| self.paused.map_or("", |p| text(&p["file"])), |(file, _)| file)
    }
    fn score(&self, s: &State) -> f64 {
        let no = s.plans.ranked_out.contains(self.id());
        (if self.loaded { 1e9 } else { 0. }) + (if self.local.is_some() { 1e8 } else { 0. })
            - (if no { 1e8 } else { 0. })
            + s.placing_speed(self.id())
    }

    fn matches(&self, q: &str) -> bool {
        let mut terms = vec![self.name()];
        if let Some(model) = self.catalog {
            terms.push(self.id());
            terms.extend(list(&model["input"]).iter().map(text));
        } else if let Some(local) = self.local {
            terms.push(text(&local["file"]));
        }
        terms.join(" ").to_lowercase().contains(q)
    }
    fn published(&self) -> bool {
        self.catalog.is_some_and(|m| !text(&m["repo"]).is_empty())
    }
    fn details(&self, server: &str, size: f64) -> String {
        if let Some(m) = self.catalog {
            let location = if self.local.is_some() {
                format!("on {server}")
            } else if size > 0. {
                file_size(size)
            } else {
                String::new()
            };
            return [inputs(&m["input"]), format!("up to {} context", context(number(&m["maxContext"]))), location]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
        }
        self.local.map_or_else(String::new, |p| format!("{} · {}", text(&p["file"]), file_size(number(&p["size"]))))
    }
    fn speed(&self, s: &State) -> Option<(f64, bool)> {
        if self.catalog.is_none()
            || self.paused.is_some() && self.local.is_none()
            || !self.loaded && s.plans.answers.get(self.id()).is_some_and(rejected)
        {
            return None;
        }
        let best = number(&s.frame["best"]["decode"]["tok_s"]);
        if self.loaded && best > 0. {
            return Some((best.round(), true));
        }
        let community = s.model_speed(self.id());
        (community > 0.).then_some((community, false))
    }
}

fn inventory(s: &State) -> Vec<Model<'_>> {
    let mut rows = list(&s.models["catalog"]["models"])
        .iter()
        .map(|m| Model { catalog: Some(m), ..Default::default() })
        .collect::<Vec<_>>();
    let selected = s.loaded_pack();
    let loaded = s.running_pack();
    for p in list(&s.models["local"]) {
        let current = loaded.is_some() && loaded.as_deref() == p["path"].as_str();
        if let Some(row) = rows.iter_mut().find(|r| r.catalog.is_some() && p["model"] == r.id()) {
            if selected.as_ref().is_some_and(|path| p["path"] == *path) || row.local.is_none() {
                row.local = Some(p);
                row.loaded = current
            }
        } else if text(&p["model"]).is_empty() && !text(&p["name"]).is_empty() {
            rows.push(Model { local: Some(p), loaded: current, ..Default::default() })
        }
    }
    for (file, v) in &s.transfers.active {
        let pack = s.pack_model(file);
        if let Some(r) = rows.iter_mut().find(|r| {
            r.active.is_none()
                && r.catalog.is_some_and(|m| {
                    pack.map_or_else(|| v["repo"].is_string() && m["repo"] == v["repo"], |p| p["id"] == m["id"])
                })
        }) {
            r.active = Some((file, v))
        } else {
            rows.push(Model { active: Some((file, v)), ..Default::default() })
        }
    }
    for p in list(&s.models["paused"]) {
        let file = text(&p["file"]);
        if !s.paused(file) {
            continue;
        }
        if let Some(r) = s
            .pack_model(file)
            .and_then(|m| rows.iter_mut().find(|r| r.active.is_none() && r.paused.is_none() && r.id() == m["id"]))
        {
            r.paused = Some(p)
        } else {
            rows.push(Model { paused: Some(p), ..Default::default() })
        }
    }
    let q = s.field("search").trim().to_lowercase();
    if !q.is_empty() {
        rows.retain(|r| r.matches(&q));
    }
    // File imports follow the sorted catalog in server order.
    rows.sort_by_cached_key(|m| (m.catalog.is_none(), m.catalog.map(|_| fastest(m.score(s)))));
    rows
}

fn paused_word(done: f64, size: f64) -> String {
    if size > 0. {
        format!("Paused at {}%", (100. * done / size).floor())
    } else {
        format!("Paused, {} here", file_size(done))
    }
}

/// Between the amber of experts in RAM and the red of a model that does not start: it runs, slowly.
pub(super) const SPILL: u32 = 0xd9763f;
pub(super) const READS_SSD: &str = "Reads from SSD";

/// Where a plan keeps the experts the cards do not hold: "106 GB in RAM · 175 GB from SSD".
pub(super) fn experts_line(plan: &V) -> Option<String> {
    let tier = packs::fit(plan)?.tier;
    let at = packs::placement(plan);
    let gb = |n: u64| if n < 1_000_000_000 { "<1 GB".to_owned() } else { format!("{:.0} GB", n as f64 / 1e9) };
    let mut parts = Vec::new();
    if tier >= packs::Tier::Ram && at.held > 0 {
        parts.push(format!("{} in RAM", gb(at.held)));
    }
    if tier == packs::Tier::Ssd {
        parts.push(format!("{} from SSD", gb(at.spill)));
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

pub(super) fn fit_description(plan: &V) -> (String, String, u32) {
    let memory = &plan["memory"];
    if let Some(reason) = restart_warning(plan) {
        return ("Unavailable".into(), reason.into(), WARN);
    }
    if !memory.is_object() {
        let title = if let Some(update) = plan["update"].as_str().filter(|v| !v.is_empty()) {
            update.to_owned()
        } else if let Some(reason) = ["error", "reason"].into_iter().map(|k| text(&plan[k])).find(|r| !r.is_empty()) {
            format!("No fit preview: {reason}")
        } else {
            "No fit preview".into()
        };
        return ("No fit preview".into(), title, ICON);
    }
    if packs::reads_ssd(plan) {
        let title =
            experts_line(plan).map_or(READS_SSD.to_owned(), |at| format!("Some experts are read from the SSD: {at}"));
        return (verdict(plan), title, SPILL);
    }
    let count = list(&memory["cards"]).len();
    let mode = text(&plan["entry"]["gpu-mode"]);
    let across = count > 1 && matches!(mode, "split" | "peer");
    // a recommended setup shortened to what fits: the words say the context it fits at
    let reduced = plan["reduced"].is_object() && matches!(text(&memory["verdict"]), "fits" | "ram");
    let at = format!("Fits at {}", context(number(&memory["context"])));
    let (color, title) = match text(&memory["verdict"]) {
        "fits" if reduced && !across => (GREEN, at),
        "ram" if reduced && !across => (WARN, at),
        "fits" if across => (GREEN, format!("Fits across {count} GPUs")),
        "ram" if across => (WARN, format!("Fits across {count} GPUs")),
        "no" => return ("Doesn't fit".into(), "Doesn't fit".into(), RED),
        "ram" => (WARN, "Fits, some experts in RAM".into()),
        "fits" => {
            let cards = list(&memory["cards"]);
            let peers = cards
                .iter()
                .any(|c| c["role"] != "main" && (number(&c["experts"]["count"]) > 0. || number(&c["weights"]) > 0.));
            let title = if peers {
                "Fits across the cards".to_owned()
            } else if let Some(card) = cards.first() {
                format!("Fits on the {}", card_name(plan, card))
            } else {
                "Fits".to_owned()
            };
            (GREEN, title)
        }
        _ => return ("Unavailable".into(), "Unknown fit estimate".into(), ICON),
    };
    (verdict(plan), title, color)
}

fn fit_cell(i: usize, s: &State, r: &Model, cx: &Cx) -> AnyElement {
    let plan = s.plans.answers.get(r.id());
    let plannable = r.catalog.is_some() && (r.published() || r.local.is_some());
    let cell = row().min_w_0().flex_none().w(px(145.)).gap(px(8.)).measure(format!("model-fit-{i}"), cx);
    if r.loaded {
        let gpus = list(&s.hardware["gpus"]);
        let held = gpus.iter().filter_map(|g| g["engine_mib"].as_u64()).sum::<u64>();
        let usage = if held > 0 && !gpus.iter().any(|g| g["engine_usage_unknown"] == true) {
            format!("{:.1} GB VRAM", held as f64 / 1024.)
        } else {
            "Live usage".into()
        };
        return cell
            .child(label(usage, 13., SOFT))
            .id(("fit-cell", i))
            .tooltip(|_, cx| cx.new(|_| Tip("View current device memory and the restart estimate".into())).into())
            .into_any_element();
    }
    let Some(plan) = plan else {
        if !plannable {
            return cell.into_any_element();
        }
        if s.plans.checking.as_deref() != Some(r.id()) {
            return cell
                .child(label(if s.plans.checking.is_some() { "Queued" } else { "—" }, 13., DIM))
                .into_any_element();
        }
        return cell
            .child(steps::pulsing_hexagon(WARN, 10., 11.))
            .child(label("Measuring…", 13., SOFT).line_height(px(20.15)))
            .id(("measuring", i))
            .tooltip(|_, cx| cx.new(|_| Tip("Measuring on your hardware".into())).into())
            .into_any_element();
    };
    let (word, mut title, color) = fit_description(plan);
    let single = list(&s.hardware["gpus"]).len() > 1 && list(&plan["memory"]["cards"]).len() == 1;
    if color == RED && single {
        title = "Doesn’t fit this single-GPU plan. Check other card layouts in Model settings.".into();
    }
    let can = plan["memory"].is_object();
    let word = match color {
        _ if plan["reduced"].is_object() && title.starts_with("Fits at ") => title.as_str(),
        GREEN if title.starts_with("Fits across ") => "Across GPUs",
        RED if single => "Too large for 1 GPU",
        GREEN => "Fits on GPU",
        WARN if restart_warning(plan).is_none() => "Experts in RAM",
        SPILL => READS_SSD,
        RED => "Too large",
        _ => word.as_str(),
    }
    .to_owned();
    cell.group("model-fit")
        .child(steps::status_hexagon(color))
        .child(
            label(word, 13., SOFT)
                .line_height(px(20.15))
                .min_w_0()
                .truncate()
                .when(can, |d| d.group_hover("model-fit", |d| d.text_color(rgb(INK)))),
        )
        .id(("fit-cell", i))
        .tooltip(move |_, cx| cx.new(|_| Tip(title.clone().into())).into())
        .into_any_element()
}

/// The version a row is about, beside the model's name, with the chevron that says there are others: it opens the
/// picker, as the row does. Before the version is known it is the chevron alone.
fn version_menu(i: usize, s: &State, r: &Model, versions: usize, cx: &Cx) -> Stateful<Div> {
    let id = r.id().to_owned();
    let name = s.row_version(&id).map(|f| s.version_name(&id, f)).unwrap_or_default();
    let face = row()
        .flex_none()
        .h(px(22.))
        .ml(px(8.))
        .pl(px(7.))
        .pr(px(5.))
        .gap(px(3.))
        .rounded(px(6.))
        .text_color(rgb(SOFT))
        .group_hover("model-row", |d| d.bg(rgb(0x1e1f23)).text_color(rgb(INK)))
        .when(!name.is_empty(), |d| d.child(div().text_size(px(13.)).line_height(px(19.5)).child(name)))
        .child(
            icon("chev")
                .flex_none()
                .size(px(12.))
                .text_color(rgb(ICON))
                .with_transformation(Transformation::rotate(percentage(0.25))),
        )
        .measure(format!("model-version-{i}"), cx);
    action(cx, ("model-version", i), face, move |s| s.open_versions(&id))
        .on_click(|_, _, cx| cx.stop_propagation())
        .tooltip(move |_, cx| cx.new(|_| Tip(format!("{versions} versions").into())).into())
}

fn row_button(
    cx: &Cx,
    i: usize,
    kind: &'static str,
    symbol: &'static str,
    title: impl Into<SharedString>,
    run: impl Fn(&mut State) + 'static,
) -> Stateful<Div> {
    let title = title.into();
    action(cx, SharedString::from(format!("model-{kind}-{i}")), icon_control(symbol, 30., 30., 17., CARD), run)
        .debug_selector(move || format!("{kind}-{i}"))
        .on_click(|_, _, cx| cx.stop_propagation())
        .tooltip(move |_, cx| cx.new(|_| Tip(title.clone())).into())
}

pub(super) fn sort_control(s: &State, cx: &Cx) -> Div {
    pages::selection(s, cx, "models-sort", &["Fastest first", "Name", "Smallest first"]).mb(px(7.))
}
impl Model<'_> {
    fn bytes(&self, s: &State) -> f64 {
        self.local
            .and_then(|p| p["size"].as_f64())
            .filter(|&n| n > 0.)
            .or_else(|| {
                list(&s.setup.choices["setups"])
                    .iter()
                    .find(|v| v["model"] == self.id())
                    .map(|v| number(&v["pack_gib"]) * 1073741824.)
            })
            .unwrap_or_default()
    }
}
fn visible_models(s: &State) -> Vec<Model<'_>> {
    let mut rows = inventory(s);
    rows.retain(|r| {
        let included = match s.tab() {
            ServerTab::Installed => r.local.is_some(),
            ServerTab::Downloads => r.active.is_some() || r.paused.is_some(),
            _ => true,
        };
        included
            && (s.data("gpu-only") != true
                || s.plans.answers.get(r.id()).is_some_and(|p| fit_description(p).2 == GREEN))
    });
    match text(s.data("models-sort")) {
        "Name" => rows.sort_by_cached_key(|m| m.name().to_lowercase()),
        "Smallest first" => rows.sort_by_cached_key(|m| {
            let n = m.bytes(s);
            (n <= 0., n as u64)
        }),
        _ => rows.sort_by_cached_key(|m| {
            fastest(if m.loaded {
                m.speed(s).map_or(0., |v| v.0)
            } else if s.plans.ranked_out.contains(m.id()) || m.paused.is_some() && m.local.is_none() {
                0.
            } else {
                s.placing_speed(m.id())
            })
        }),
    }
    rows
}
/// A sort key for the highest rate first, computed once per row.
fn fastest(rate: f64) -> std::cmp::Reverse<i64> {
    std::cmp::Reverse((rate * 1000.) as i64)
}
/// What the Models page draws from the engine's frames and the hardware samples. While it stays the same, a new one has
/// nothing to draw. None when something else that reads them is open.
pub(super) fn live_view(s: &State) -> Option<String> {
    if s.page != Page::Models || s.tab() == ServerTab::Storage || s.modal.is_some() || s.panel != Panel::Closed {
        return None;
    }
    let gpus: Vec<V> = list(&s.hardware["gpus"])
        .iter()
        .map(|g| json!([g["name"], g["engine_mib"].as_f64().map(|n| (n / 102.4).round()), g["engine_usage_unknown"]]))
        .collect();
    let free = settings_view::model_disk(s)["free_mib"].as_f64().map(|n| file_size(n * 1048576.));
    let engine = json!([
        s.frame["models"],
        s.frame["engine"]["model"],
        s.frame["live"]["state"],
        number(&s.frame["best"]["decode"]["tok_s"]).round(),
        s.server
    ]);
    let plans = json!([s.plans.checking, s.plans.answers.len(), s.loading_model(), s.data("engine-busy")]);
    Some(json!([engine, gpus, free, plans, s.connected, s.error, s.notice]).to_string())
}
const WIDE: f32 = 735.;
impl Desktop {
    pub fn models(&self, width: f32, cx: &Cx) -> Div {
        let s = &self.s;
        if s.tab() == ServerTab::Storage {
            return self.storage_page(cx);
        }
        let rows = visible_models(s);
        let ids: Vec<_> = rows.iter().map(|r| r.id().to_owned()).collect();
        let weak = cx.weak_entity();
        let gpu = s.data("gpu-only") == true;
        let search = row()
            .min_w_0()
            .flex_1()
            .measure("models-search", cx)
            .h(px(38.))
            .pl(px(12.))
            .pr(px(4.))
            .gap(px(8.))
            .rounded(px(8.))
            .bg(rgb(0x151618))
            .border_1()
            .border_color(rgb(0x28292c))
            .child(icon("search").size(px(16.)).text_color(rgb(ICON)))
            .child(
                row()
                    .measure("models-input", cx)
                    .px(px(2.))
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .cursor_text()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|ui, _, w, cx| ui.inputs["search"].focus_handle(cx).focus(w)),
                    )
                    .child(self.inputs["search"].clone()),
            );
        let filter = action(
            cx,
            "gpu-only",
            row()
                .h(px(38.))
                .gap(px(8.))
                .px(px(12.))
                .rounded(px(8.))
                .border_1()
                .border_color(rgb(if gpu { ACCENT } else { 0x36373b }))
                .child(steps::status_hexagon(if gpu { GREEN } else { ICON }))
                .child(label("Fits on GPU", 13., if gpu { INK } else { SOFT })),
            move |s| {
                s.cache.insert("gpu-only".into(), json!(!gpu));
            },
        );
        let tools = row().gap(px(12.)).child(search).child(filter);
        let header = row().gap(px(12.)).mt(px(26.)).child(label("Model", 13., SOFT).flex_1()).children(
            [("Model fit", 145.), ("Speed", 110.), ("Size", 78.), ("", 100.)]
                .map(|(name, w)| label(name, 13., SOFT).w(px(w)).flex_none()),
        );
        col()
            .child(tools)
            .when(width <= 540., |d| d.child(row().mt(px(10.)).child(sort_control(s, cx))))
            .when(width >= WIDE, |d| d.child(header))
            .child(
                col()
                    .measure("models-list", cx)
                    .on_children_prepainted(move |bounds, w, app| {
                        let height = w.viewport_size().height;
                        let visible = ids
                            .iter()
                            .zip(bounds)
                            .filter(|(id, b)| !id.is_empty() && b.bottom() > px(0.) && b.top() < height)
                            .map(|(id, _)| id.clone())
                            .collect();
                        let weak = weak.clone();
                        w.defer(app, move |_, app| {
                            let _ = weak.update(app, |ui, _| ui.s.prioritize_fit(visible));
                        });
                    })
                    .flex_none()
                    .min_w_0()
                    .when(rows.is_empty() && !s.models.is_null(), |d| {
                        d.child(
                            label(
                                if gpu && s.plans.checking.is_some() {
                                    "Checking which models fit on GPU…"
                                } else if s.tab() == ServerTab::Downloads && s.field("search").is_empty() && !gpu {
                                    "No downloads in progress."
                                } else {
                                    "No model matches."
                                },
                                14.,
                                DIM,
                            )
                            .line_height(px(21.7))
                            .py(px(12.))
                            .measure("models-empty", cx),
                        )
                    })
                    .children(rows.iter().enumerate().map(|(i, r)| self.model_row(i, r, width, cx))),
            )
    }

    fn model_speed_cell(&self, i: usize, r: &Model, size: f64, cx: &Cx) -> Div {
        let s = &self.s;
        let mut rate = col().measure(format!("model-speed-{i}"), cx).flex_none().whitespace_nowrap().w(px(110.));
        if let Some((file, t)) = r.active {
            let pausing = s.transfers.pausing.contains(file);
            let content = if pausing { "Pausing…".to_owned() } else { progress(t) };
            return rate.child(
                row()
                    .gap(px(4.))
                    .when(!pausing && t["state"] == "verifying", |d| {
                        d.child(steps::spinner(self.started.elapsed().as_secs_f32()))
                    })
                    .child(label(content, 14., SOFT).line_height(px(21.7))),
            );
        }
        if let Some((speed, live)) = r.speed(s) {
            let prefix = if live { "" } else { "~" };
            let value = speed.to_string();
            let suffix = " tok/s";
            let runs = [(prefix, "Geist", SOFT), (value.as_str(), "BasaltMedium", INK), (suffix, "Geist", SOFT)]
                .into_iter()
                .filter(|(s, _, _)| !s.is_empty())
                .map(|(s, f, c)| TextRun {
                    len: s.len(),
                    font: font(f),
                    color: rgb(c).into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                })
                .collect();
            rate = rate.child(
                div()
                    .text_size(px(14.))
                    .line_height(px(21.7))
                    .child(StyledText::new(format!("{prefix}{value}{suffix}")).with_runs(runs)),
            );
        }
        if let Some(paused) = r.paused {
            let note = paused_word(number(&paused["done"]), size);
            rate = rate.child(if r.local.is_some() {
                label(note, 12., DIM).line_height(px(18.6))
            } else {
                label(note, 14., SOFT).line_height(px(21.7))
            });
        }
        rate
    }

    fn model_actions(&self, i: usize, r: &Model, cx: &Cx) -> Div {
        let s = &self.s;
        let id = r.id();
        let mut acts =
            row().measure(format!("model-actions-{i}"), cx).justify_end().flex_none().gap(px(3.)).min_w(px(100.));
        if let Some((file, t)) = r.active
            && !r.loaded
        {
            if !s.transfers.pausing.contains(file) {
                if t["state"] == "running" {
                    let pause = file.to_owned();
                    acts = acts.child(row_button(cx, i, "pause", "pause", "Pause", move |s| s.pause_pack(&pause)));
                }
                let cancel = file.to_owned();
                acts = acts.child(row_button(cx, i, "cancel", "x", "Cancel the download", move |s| {
                    s.ask_cancel_pack(&cancel)
                }));
            }
            return acts;
        }
        if let Some(p) = r.local {
            if r.loaded {
                acts = acts.child(row_button(
                    cx,
                    i,
                    "bench",
                    "bench",
                    format!("Benchmark {}", r.name()),
                    State::open_benchmark,
                ));
            } else if r.catalog.is_some() {
                let pack = p.clone();
                acts = acts.child(row_button(cx, i, "use", "use", "Use this model", move |s| s.use_pack(&pack)));
            }
            if !id.is_empty() {
                let model = id.to_owned();
                acts =
                    acts.child(row_button(cx, i, "gear", "sliders", format!("Settings for {}", r.name()), move |s| {
                        s.open_model(&model)
                    }));
            }
        } else if r.published() {
            let model = id.to_owned();
            let resume = r.paused.map(|p| text(&p["file"]).to_owned());
            let many = resume.is_none() && s.version_count(id) > 1;
            let (symbol, title) = if resume.is_some() {
                ("play", "Resume".to_owned())
            } else if many {
                ("down", "Pick a version".to_owned())
            } else {
                ("down", format!("Get {}", r.name()))
            };
            if s.transfers.starting.contains(id) {
                acts = acts.child(
                    icon_control(symbol, 30., 30., 17., CARD)
                        .cursor_default()
                        .measure(format!("model-get-{i}"), cx)
                        .id(("pending-get", i))
                        .on_click(|_, _, cx| cx.stop_propagation()),
                );
            } else {
                acts = acts.child(row_button(cx, i, "get", symbol, title, move |s| {
                    if many { s.open_versions(&model) } else { s.get_pack(model.clone(), resume.clone()) }
                }));
            }
        } else if r.paused.is_none() {
            acts = acts.child(label("Not published", 13., DIM).line_height(px(20.15)));
        }
        if let Some(p) = r.paused {
            let file = text(&p["file"]).to_owned();
            acts =
                acts.child(row_button(cx, i, "cancel", "x", "Cancel the download", move |s| s.ask_cancel_pack(&file)));
        }
        acts
    }

    fn model_row(&self, i: usize, r: &Model, width: f32, cx: &Cx) -> AnyElement {
        tally("model rows", 1);
        let s = &self.s;
        let id = r.id();
        let versions = if r.published() { s.version_count(id) } else { 1 };
        let size = r.bytes(s);
        let wide = width >= WIDE;
        let detail = if let Some(m) = r.catalog
            && wide
        {
            format!("{} · up to {}", inputs(&m["input"]).replace(" and ", " & "), context(number(&m["maxContext"])))
        } else {
            r.details(s.name(), size)
        };
        let info = col()
            .measure(format!("model-info-{i}"), cx)
            .min_w_0()
            .flex_1()
            .child(if versions > 1 {
                // the name takes its own width, so the version sits beside it; a long one gives way
                row()
                    .min_w_0()
                    .h(px(23.25))
                    .child(
                        label(r.name().to_owned(), 15., INK)
                            .font_family("BasaltMedium")
                            .line_height(px(23.25))
                            .min_w_0()
                            .truncate(),
                    )
                    .child(version_menu(i, s, r, versions, cx))
            } else {
                row().child(ellipsized(r.name().to_owned(), "BasaltMedium", 15., INK))
            })
            .child(
                row()
                    .min_w_0()
                    .when(r.loaded, |d| {
                        d.child(
                            action(cx, ("running-model", i), label("Running", 13., GREEN), |s| {
                                s.open_tab(ServerTab::Overview)
                            })
                            .on_click(|_, _, cx| cx.stop_propagation()),
                        )
                        .child(label(" · ", 13., SOFT))
                    })
                    .child(ellipsized(detail, "Geist", 13., SOFT)),
            );
        let plan = s.plans.answers.get(id);
        let fit = fit_cell(i, s, r, cx);
        let fit = if versions > 1 && (r.loaded || plan.is_some_and(|p| p["memory"].is_object())) {
            let model = id.to_owned();
            div()
                .id(("fit-details", i))
                .cursor_pointer()
                .child(fit)
                .on_click(cx.listener(move |ui, _, w, cx| {
                    cx.stop_propagation();
                    ui.s.show_fit(&model);
                    ui.sync(w, cx)
                }))
                .into_any_element()
        } else {
            fit
        };
        let metrics = row()
            .flex_none()
            .gap(px(12.))
            .flex_wrap()
            .child(fit)
            .child(self.model_speed_cell(i, r, size, cx))
            .when(wide, |d| {
                d.child(label(if size > 0. { file_size(size) } else { "—".into() }, 14., SOFT).w(px(78.)).truncate())
            });
        let controls = self.model_actions(i, r, cx);
        let main = row().w_full().gap(px(12.)).child(info);
        let mut body = col()
            .w_full()
            .min_h(px(70.))
            .justify_center()
            .flex_none()
            .gap(px(7.))
            .py(px(12.))
            .border_b_1()
            .border_color(rgba(0xffffff10))
            .group("model-row")
            .measure(format!("model-{i}"), cx);
        body = if wide {
            body.child(main.child(metrics).child(controls))
        } else {
            body.child(main.child(controls)).child(metrics)
        };
        if let Some((_, t)) = r.active
            && number(&t["total"]) > 0.
        {
            body = body.child(pages::meter(number(&t["done"]) / number(&t["total"]), ACCENT));
        }
        if versions > 1 {
            let model = id.to_owned();
            action(cx, ("versions", i), body, move |s| s.open_versions(&model)).into_any_element()
        } else if r.catalog.is_some() && (r.loaded || plan.is_some_and(|p| p["memory"].is_object())) {
            let model = id.to_owned();
            action(cx, ("fit", i), body, move |s| s.show_fit(&model)).into_any_element()
        } else {
            body.into_any_element()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        GREEN, ICON, Page, RED, SPILL, State, WARN, experts_line, fit_description, inventory, json, paused_word,
        visible_models,
    };

    /// DeepSeek's NVFP4 pack on two cards and 128 GB of RAM: 24.7 GB of its 305.8 GB of experts on the cards.
    fn deepseek() -> super::V {
        json!({"error":"","entry":{"gpu-mode":"peer"},"memory":{"verdict":"ram","context":262144,
            "experts":{"total":15360,"bytes":305765007360u64},
            "cards":[{"role":"main","experts":{"count":560}},{"role":"peer","experts":{"count":680}}],
            "host":{"experts":14120,"expert_bytes":105902984320u64,"total":106976726144u64,"available":126701535232u64}}})
    }
    #[test]
    fn a_plan_that_reads_from_the_ssd_never_shows_as_in_ram() {
        let plan = deepseek();
        let (verdict, title, color) = fit_description(&plan);
        assert_eq!(verdict, "Reads from SSD · 256K context");
        assert_eq!(title, "Some experts are read from the SSD: 106 GB in RAM · 175 GB from SSD");
        assert_eq!(color, SPILL);
        assert_eq!(experts_line(&plan).as_deref(), Some("106 GB in RAM · 175 GB from SSD"));
        // it is no "Fits on GPU", and the community speed of runs from RAM neither ranks it nor shows on it
        let mut s = State::default();
        s.models = json!({"catalog":{"models":[{"id":"deep","repo":"o/d"},{"id":"small","repo":"o/s"}]},"local":[]});
        s.cache.insert(
            "/m/v1/speeds".into(),
            json!({"speeds":[
            {"model":"deep","quant":"NVFP4","tps":90},{"model":"small","quant":"NVFP4","tps":40}]}),
        );
        s.plans.answers.insert("deep".into(), plan);
        s.plans.answers.insert("small".into(), json!({"memory":{"verdict":"fits"}}));
        assert_eq!((s.model_speed("deep"), s.model_speed("small")), (0., 40.));
        s.go(Page::Models);
        let shown = |s: &State| visible_models(s).iter().map(|r| r.id().to_owned()).collect::<Vec<_>>();
        assert_eq!(shown(&s), ["small", "deep"]);
        s.cache.insert("gpu-only".into(), json!(true));
        assert_eq!(shown(&s), ["small"]);
    }

    /// A model with three versions, one with two and a name longer than any row, and one with a single version.
    fn listed(s: &mut State) {
        let long = "A model whose name is longer than any row has room for ".repeat(4);
        let model = |id: &str, name: &str, packs: &[&str]| {
            json!({"id":id,"name":name,"repo":format!("o/{id}"),"pack":format!("https://huggingface.co/o/{id}"),
                "input":["text"],"maxContext":262144,"packs":packs})
        };
        let fnext = ["Qwen3.8-FN-UD-IQ1_S.basalt", "Qwen3.8-FN-NVFP4-DQ8.basalt", "Qwen3.8-FN-Q8_0.basalt"];
        s.models = json!({"configured":{},"local":[],"catalog":{"models":[
            model("fn", "Qwen3.8 Flash-Next", &fnext),
            model("long", &long, &["L-NVFP4.basalt", "L-MXFP8.basalt"]),
            model("one", "Gemma", &["Gemma-F8.basalt"])]}});
        s.cache.insert("models-sort".into(), json!("Name"));
        for (id, file) in [("fn", fnext[1]), ("long", "L-MXFP8.basalt"), ("one", "Gemma-F8.basalt")] {
            s.plans.answers.insert(id.into(), json!({"file":file,"memory":{"verdict":"fits","context":262144}}));
        }
    }
    #[gpui::test]
    fn a_model_with_versions_names_its_own_beside_its_name_and_opens_the_picker(cx: &mut gpui::TestAppContext) {
        use gpui::{px, size};
        let (view, win) = super::window_tests::window(cx, Page::Models);
        for width in [1440., 1000.] {
            win.simulate_resize(size(px(width), px(900.)));
            win.update(|w, app| {
                view.update(app, |ui, cx| {
                    listed(&mut ui.s);
                    ui.s.modal = None;
                    ui.sync(w, cx)
                })
            });
            win.run_until_parked();
            // by name: the long one, Gemma, Flash-Next
            let (long, info) =
                (win.debug_bounds("model-version-0").unwrap(), win.debug_bounds("model-info-0").unwrap());
            assert!(long.right() <= info.right() + px(0.5), "{width}: a long name gives way to its version");
            assert!(win.debug_bounds("model-version-1").is_none(), "{width}: one version, nothing to pick");
            let (fnext, info) =
                (win.debug_bounds("model-version-2").unwrap(), win.debug_bounds("model-info-2").unwrap());
            assert_eq!(fnext.size.height, px(22.), "{width}");
            assert!(
                fnext.top() >= info.top() && fnext.bottom() <= info.top() + px(23.5),
                "{width}: on the name's line"
            );
            assert!(fnext.right() < info.right() - px(20.), "{width}: beside the name, not at the column's end");
            let height = |win: &mut gpui::VisualTestContext, row| win.debug_bounds(row).unwrap().size.height;
            assert_eq!(height(win, "model-1"), height(win, "model-2"), "{width}: a row with versions is no taller");
            win.simulate_click(fnext.center(), Default::default());
            win.run_until_parked();
            win.update(|_, app| {
                let s = &view.read(app).s;
                assert_eq!(s.modal.as_deref(), Some(basalt_desktop::versions::MODAL), "{width}");
                assert_eq!(s.versions.model, "fn", "{width}");
            });
        }
    }

    /// The page is drawn again on every step of a scroll: what it shows is worked out when its data changes, not then.
    // entry::PARSED counts in debug builds only
    #[cfg(debug_assertions)]
    #[gpui::test]
    fn scrolling_reads_no_config_and_samples_that_show_nothing_draw_nothing(cx: &mut gpui::TestAppContext) {
        use basalt_desktop::entry::PARSED;
        use gpui::{ScrollDelta, ScrollWheelEvent, point, px};
        use std::{cell::Cell, rc::Rc};
        let (view, win) = super::window_tests::window(cx, Page::Models);
        let frame = |tokens: u64, model: &str| {
            json!({"event":"stream:message","data":{"type":"state","data":{"engine":{"model":"fn"},"live":{"state":"ready","tok_s":tokens},
                "models":[{"id":model,"status":{"value":"loaded"}}]}}})
        };
        win.update(|w, app| {
            view.update(app, |ui, cx| {
                listed(&mut ui.s);
                let s = &mut ui.s;
                // a running model the engine names by its alias only: the config says which pack it is
                s.server = json!({"state":"running","pid":1});
                s.config = json!({"text":r#"{"models":[{"alias":"fn","model":"/m/fn.basalt"}]}"#});
                s.models["local"] = json!([{"model":"fn","path":"/m/fn.basalt","file":"Qwen3.8-FN-Q8_0.basalt"}]);
                s.connected = true;
                ui.receive_packet(frame(1, "fn"), w, cx);
                ui.s.outbox.clear();
                ui.sync(w, cx)
            })
        });
        win.run_until_parked();
        PARSED.with(|n| n.set(0));
        for _ in 0..20 {
            win.simulate_event(ScrollWheelEvent {
                position: point(px(800.), px(500.)),
                delta: ScrollDelta::Pixels(point(px(0.), px(-3.))),
                ..Default::default()
            });
            win.run_until_parked();
        }
        assert_eq!(PARSED.with(|n| n.get()), 0, "a scroll step reads the config again");

        let drawn = Rc::new(Cell::new(0));
        let count = drawn.clone();
        let _watch = win.update(|_, app| app.observe(&view, move |_, _| count.set(count.get() + 1)));
        let send = |win: &mut gpui::VisualTestContext, packet: super::V| {
            drawn.set(0);
            win.update(|w, app| view.update(app, |ui, cx| ui.receive_packet(packet, w, cx)));
            win.run_until_parked();
            drawn.get()
        };
        assert_eq!(send(win, frame(2, "fn")), 0, "the page does not show the tokens a second right now");
        assert_eq!(win.update(|_, app| view.read(app).s.frame["live"]["tok_s"].clone()), 2, "the state still has them");
        let hardware = |mib: u64| json!({"event":"stream:message","data":{"type":"hardware","data":{"gpus":[{"index":0,"name":"RTX 5090","engine_mib":mib}]}}});
        assert!(send(win, hardware(20480)) > 0, "the memory the running model holds is shown");
        assert_eq!(send(win, hardware(20482)), 0, "and is the same to a tenth of a GB");
        assert!(send(win, frame(3, "other")) > 0, "another model runs");
    }

    /// The order holds while the list is read, though each plan can name a version with another speed.
    #[test]
    fn plans_that_arrive_never_move_the_rows() {
        let mut s = State::default();
        listed(&mut s);
        s.cache.insert("models-sort".into(), json!(null));
        s.cache.insert(
            "/m/v1/speeds".into(),
            json!({"speeds":[
            {"model":"fn","quant":"NVFP4","tps":77},{"model":"fn","quant":"Q8_0","tps":300},
            {"model":"long","quant":"NVFP4","tps":100},{"model":"one","quant":"FP8","tps":200}]}),
        );
        let order = |s: &State| visible_models(s).iter().map(|r| r.id().to_owned()).collect::<Vec<_>>();
        let plans = std::mem::take(&mut s.plans.answers);
        s.go(Page::Models);
        assert_eq!(order(&s), ["one", "long", "fn"], "the only version's own speed, else NVFP4's");
        for (id, mut plan) in plans {
            if id == "fn" {
                plan["recommended"] = json!("Qwen3.8-FN-Q8_0.basalt");
            }
            s.plans.answers.insert(id, plan);
            assert_eq!(order(&s), ["one", "long", "fn"]);
        }
        assert_eq!(s.model_speed("fn"), 300., "the row shows its version's speed at once");
        s.go(Page::Models);
        assert_eq!(order(&s), ["fn", "one", "long"], "the next visit places it by that");
    }

    #[test]
    fn installed_and_available_models_rank_by_fit_and_use_separate_speed_sources() {
        let mut s = State::default();
        s.server = json!({"state":"running"});
        s.frame = json!({"engine":{"model":"one"},"best":{"decode":{"tok_s":43.6}}});
        s.models = json!({
            "catalog":{"models":[
                {"id":"too-big","name":"Too big"},
                {"id":"two","name":"Second","input":["text","image"],"maxContext":65536},
                {"id":"three","name":"Third","input":["text"],"maxContext":1048576},
                {"id":"one","name":"First"}
            ]},
            "local":[{"path":"/packs/two","model":"two"},{"path":"/packs/one","model":"one"}]
        });
        s.cache.insert(
            "/m/v1/speeds".into(),
            json!({"speeds":[
                {"model":"one","quant":"NVFP4","tps":2},
                {"model":"two","quant":"other","tps":99},
                {"model":"three","quant":"nvfp4","tps":80},
                {"model":"too-big","quant":"nvfp4","tps":100}
            ]}),
        );
        s.plans.answers.insert("too-big".into(), json!({"memory":{"verdict":"no"}}));
        s.go(Page::Models);
        let rows = inventory(&s);
        assert_eq!(rows.iter().map(|r| r.id()).collect::<Vec<_>>(), ["one", "two", "three", "too-big"]);
        assert_eq!(rows[0].speed(&s), Some((44., true)));
        assert_eq!(rows[1].speed(&s), None);
        assert_eq!(rows[2].speed(&s), Some((80., false)));
        assert_eq!(rows[3].speed(&s), None);
        assert_eq!(rows[1].details("Lab", 3e9), "Text and images · up to 64K context · on Lab");
        assert_eq!(rows[2].details("Lab", 3e9), "Text · up to 1M context · 3.0 GB");
    }

    #[test]
    fn new_answers_keep_rows_in_place_and_the_gpu_filter_requires_a_positive_result() {
        let mut s = State::default();
        s.models = json!({"catalog":{"models":[{"id":"fast"},{"id":"slow"},{"id":"unknown"}]}});
        s.cache.insert(
            "/m/v1/speeds".into(),
            json!({"speeds":[
            {"model":"fast","quant":"NVFP4","tps":80},{"model":"slow","quant":"NVFP4","tps":40}]}),
        );
        let ids = |s: &State| super::visible_models(s).iter().map(|m| m.id().to_owned()).collect::<Vec<_>>();
        s.go(Page::Models);
        assert_eq!(ids(&s), ["fast", "slow", "unknown"]);
        s.plans.answers.insert("fast".into(), json!({"memory":{"verdict":"no"}}));
        s.plans.answers.insert("slow".into(), json!({"memory":{"verdict":"fits"}}));
        s.plans.answers.insert("unknown".into(), json!({"memory":{"verdict":"unknown"}}));
        assert_eq!(ids(&s), ["fast", "slow", "unknown"]);
        s.cache.insert("gpu-only".into(), json!(true));
        assert_eq!(ids(&s), ["slow"]);
        s.cache.remove("gpu-only");
        s.go(Page::Chat);
        s.go(Page::Models);
        assert_eq!(ids(&s)[0], "slow");
    }

    #[test]
    fn imports_follow_the_catalog_and_filter_by_file_or_header_name() {
        let mut s = State::default();
        s.models = json!({"catalog":{"models":[{"id":"vision","name":"One","input":["text","image"]}]},
            "local":[{"path":"/a","name":"Manual","file":"extra.basalt","size":120000000000_u64},
                {"path":"/b","name":"Other","file":"custom.basalt"},
                {"path":"/c","file":"unnamed.basalt"},
                {"path":"/d","model":"vision","file":"known.basalt"}]});
        let rows = inventory(&s);
        assert_eq!(rows.iter().map(|r| r.name()).collect::<Vec<_>>(), ["One", "Manual", "Other"]);
        assert_eq!(rows[1].details("Lab", 0.), "extra.basalt · 120 GB");
        for (query, expected) in [("  TeXt IMAGE ", "One"), ("manual", "Manual"), ("Custom.BASALT", "Other")] {
            s.fields.insert("search", query.to_owned());
            let matches = inventory(&s);
            assert_eq!(matches.len(), 1);
            assert_eq!(matches[0].name(), expected);
        }
        s.fields.insert("search", "known.basalt".into());
        assert!(inventory(&s).is_empty());
    }

    #[test]
    fn compact_verdict_keeps_planning_details_in_the_tooltip() {
        let fits = json!({"memory":{"verdict":"fits","context":262144,"cards":[{"role":"main","visible":0}]},"cards":[{"visible":0,"name":"NVIDIA GeForce RTX 5090"}]});
        assert_eq!(fit_description(&fits), ("Fits · 256K context".into(), "Fits on the RTX 5090".into(), GREEN));
        let split = json!({"entry":{"gpu":"0,1","gpu-mode":"split"},"memory":{"verdict":"fits","cards":[{"role":"main"},{"role":"split"}]}});
        assert_eq!(fit_description(&split).1, "Fits across 2 GPUs");
        let ram = json!({"memory":{"verdict":"ram","context":1048576}});
        assert_eq!(
            fit_description(&ram),
            ("Experts in RAM · 1M context".into(), "Fits, some experts in RAM".into(), WARN)
        );
        assert_eq!(
            fit_description(&json!({"memory":{"verdict":"no"}})),
            ("Doesn't fit".into(), "Doesn't fit".into(), RED)
        );
        assert_eq!(
            fit_description(&json!({"error":"Unavailable"})),
            ("No fit preview".into(), "No fit preview: Unavailable".into(), ICON)
        );
        assert_eq!(paused_word(159., 1000.), "Paused at 15%");
        assert_eq!(paused_word(1500000., 0.), "Paused, 1.5 MB here");
    }

    #[test]
    fn a_shortened_recommended_setup_says_the_context_it_fits_at() {
        let plan = json!({"entry":{"gpu":"0"},"reduced":{"from":65536},
            "memory":{"verdict":"fits","context":53248,"cards":[{"visible":0}]}});
        let (_, title, color) = fit_description(&plan);
        assert_eq!((title.as_str(), color), ("Fits at 52K", GREEN));
        let mut ram = plan.clone();
        ram["memory"]["verdict"] = json!("ram");
        assert_eq!(fit_description(&ram).1, "Fits at 52K");
        assert_eq!(fit_description(&ram).2, WARN);
        // a plan that was not shortened keeps its words
        let mut whole = plan.clone();
        whole["reduced"] = json!(null);
        assert_ne!(fit_description(&whole).1, "Fits at 52K");
    }

    #[test]
    fn packs_and_transfers_share_catalog_rows_and_search_matches_input() {
        let mut s = State::default();
        s.models = json!({"catalog":{"models":[{"id":"a","name":"One","input":["image"]},{"id":"b","name":"Two","repo":"repo"},{"id":"c","name":"Three"}]},"local":[{"model":"b","path":"/b"}],"paused":[{"file":"c.basalt","done":15}]});
        s.transfers.active.insert("a.basalt".into(), json!({"state":"running"}));
        let rows = inventory(&s);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].id(), "b");
        assert!(rows[1].active.is_some() && rows[2].paused.is_some());
        s.fields.insert("search", " IMAGE ".into());
        assert_eq!(inventory(&s).len(), 1);
    }
}

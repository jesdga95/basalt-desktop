use super::{panels::file_size, shell::*, sidebar::icon_control, *};
use basalt_common::packs;
use basalt_desktop::{
    downloads::progress,
    fit::{card_name, context, fits_on_more, memory_size, rejected, restart_warning, verdict},
    recommendation::inputs,
};

mod places;
mod yours;
use basalt_desktop::model_rows::ModelRow;
pub(super) use places::Place;
pub(super) use yours::{buttons, message, state_word};

const INK: u32 = 0xe9eaec;
const DIM: u32 = 0x84878e;
const ICON: u32 = 0x6c6f76;
const WARN: u32 = 0xd9a35a;

#[derive(Default)]
struct Model<'a> {
    catalog: Option<&'a V>,
    local: Option<&'a V>,
    active: Option<(&'a str, &'a V)>,
    paused: Option<&'a V>,
    loaded: bool,
    /// The config entry a row of Your Models is of, and the name it shows.
    entry: Option<ModelRow>,
    title: String,
    /// Not here yet, and offered under the models that are.
    offered: bool,
}
impl Model<'_> {
    fn id(&self) -> &str {
        self.catalog.map_or("", |m| text(&m["id"]))
    }
    fn name(&self) -> &str {
        if self.entry.is_some() {
            return &self.title;
        }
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
        if let Some(entry) = &self.entry {
            terms.push(&entry.alias);
        }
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

/// A model that has no room now and would have it without the other programs on the card.
pub(super) const GPU_IN_USE: &str = "GPU in use";
fn in_use_line(plan: &V, held: u64) -> String {
    let card = match list(&plan["memory"]["cards"]) {
        [one] => format!("the {}", card_name(plan, one)),
        _ => "these cards".to_owned(),
    };
    format!("Other programs hold {} of {card}. Without them this model fits.", memory_size(held as f64))
}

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
        "no" => {
            return match packs::in_use(plan) {
                Some(held) => (GPU_IN_USE.into(), in_use_line(plan, held), WARN),
                None => ("Doesn't fit".into(), "Doesn't fit".into(), RED),
            };
        }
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

/// A pack whose settings give it one card, where it does not fit, and that `cards` would hold.
fn set_to_one(cards: usize) -> String {
    format!("Set to 1 GPU, where it doesn’t fit. It fits on {cards}: choose them in Model settings.")
}

/// What the fit column says of a plan: the word, the longer line its tooltip has, and the colour.
fn fit_word(s: &State, plan: &V) -> (String, String, u32) {
    if let Some(cards) = fits_on_more(plan) {
        return (format!("Fits on {cards} GPUs"), set_to_one(cards), WARN);
    }
    let (word, mut title, color) = fit_description(plan);
    let single = list(&s.hardware["gpus"]).len() > 1 && list(&plan["memory"]["cards"]).len() == 1;
    if color == RED && single {
        title = "Doesn’t fit this single-GPU plan. Check other card layouts in Model settings.".into();
    }
    let word = match color {
        _ if plan["reduced"].is_object() && title.starts_with("Fits at ") => title.as_str(),
        GREEN if title.starts_with("Fits across ") => "Across GPUs",
        RED if single => "Too large for 1 GPU",
        GREEN => "Fits on GPU",
        WARN if word == GPU_IN_USE => GPU_IN_USE,
        WARN if restart_warning(plan).is_none() => "Experts in RAM",
        SPILL => READS_SSD,
        RED => "Too large",
        _ => word.as_str(),
    }
    .to_owned();
    (word, title, color)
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
    let (word, title, color) = fit_word(s, plan);
    let can = plan["memory"].is_object();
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

mod ordering;
pub(super) use ordering::sort_control;
use ordering::visible_models;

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
    let plans = json!([
        s.plans.checking,
        s.plans.answers.len(),
        s.loading_model(),
        s.wanted_model(),
        s.frame["live"]["load"]["percent"],
        s.data("engine-busy")
    ]);
    Some(json!([engine, gpus, free, plans, s.connected, s.error, s.notice]).to_string())
}
const WIDE: f32 = 735.;
/// The width of a row's actions, the same on every row so the columns before them line up.
const ACTIONS: f32 = 160.;
impl Desktop {
    pub fn models(&self, width: f32, cx: &Cx) -> Div {
        let s = &self.s;
        if s.tab() == ServerTab::Storage {
            return self.storage_page(cx);
        }
        let rows =
            self.model_rows.get("", self.changes, || visible_models(s).iter().map(|m| Place::of(m, s)).collect());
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
                        cx.listener(|ui, _, w, cx| ui.inputs["search"].focus_handle(cx).focus(w, cx)),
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
        let header = ordering::header(s, cx);
        col()
            .child(tools)
            .when(width <= 540., |d| d.child(row().mt(px(10.)).child(sort_control(s, cx))))
            .when(width >= WIDE, |d| d.child(header))
            .child(
                col()
                    .measure("models-list", cx)
                    .flex_none()
                    .min_w_0()
                    .when(rows.is_empty() && !s.models.is_null(), |d| {
                        d.child(
                            label(
                                if gpu && s.plans.checking.is_some() {
                                    "Checking which models fit on GPU…"
                                } else if s.tab() == ServerTab::Yours && s.field("search").is_empty() && !gpu {
                                    "No models here yet. Get models lists those that fit this machine."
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
                    .child(self.model_column(rows, width, cx)),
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
                    .when(!pausing && t["state"] == "verifying", |d| d.child(steps::spinner()))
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
        if let Some(entry) = &r.entry {
            return self.entry_actions(i, r, entry, cx);
        }
        let mut acts =
            row().measure(format!("model-actions-{i}"), cx).justify_end().flex_none().gap(px(3.)).min_w(px(ACTIONS));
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
            if r.catalog.is_some() {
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
        let versions = if r.entry.is_none() && r.published() { s.version_count(id) } else { 1 };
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
            .when(r.offered, |d| d.opacity(0.55))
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
            } else if let Some(alias) =
                r.entry.as_ref().map(|e| &e.alias).filter(|a| !a.is_empty() && a.as_str() != r.name())
            {
                row()
                    .min_w_0()
                    .gap(px(9.))
                    .child(pages::line_name(r.name().to_owned()).min_w_0())
                    .child(label(alias.clone(), 13., SOFT).flex_none().measure(format!("model-alias-{i}"), cx))
            } else {
                row().child(ellipsized(r.name().to_owned(), "BasaltMedium", 15., INK))
            })
            .child(
                row()
                    .min_w_0()
                    .children(r.entry.as_ref().and_then(|e| yours::state_word(s, e)).map(|(word, color)| {
                        row()
                            .flex_none()
                            .child(
                                action(cx, ("model-state", i), label(word, 13., color), |s| {
                                    s.open_tab(ServerTab::Overview)
                                })
                                .on_click(|_, _, cx| cx.stop_propagation()),
                            )
                            .child(label(" · ", 13., SOFT))
                            .measure(format!("model-state-{i}"), cx)
                    }))
                    .map(|d| match &r.entry {
                        // a model that is here is told by its pack; what it can do was the question when it was picked
                        Some(e) => d.child(
                            pages::pack_line(
                                ("model-file", i),
                                &e.path,
                                if r.catalog.is_some() { &detail } else { "" },
                            )
                            .measure(format!("model-file-{i}"), cx),
                        ),
                        None => d.child(ellipsized(detail, "Geist", 13., SOFT)),
                    }),
            )
            .children(r.entry.as_ref().and_then(|e| yours::message(s, e)).map(|why| {
                label(why, 13., SOFT).line_height(px(20.15)).min_w_0().measure(format!("model-message-{i}"), cx)
            }));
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
mod tests;

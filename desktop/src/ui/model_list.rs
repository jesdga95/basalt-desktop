use super::{panels::file_size, shell::*, sidebar::icon_control, *};
use basalt_desktop::{
    downloads::progress,
    fit::{card_name, context, verdict},
    recommendation::inputs,
};

const INK: u32 = 0xe9eaec;
const DIM: u32 = 0x74777e;
const ICON: u32 = 0x5f6268;
const WARN: u32 = 0xd9a35a;
const SELECTED: u32 = 0x1e1f23;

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
        (if self.loaded { 1e9 } else { 0. }) + (if self.local.is_some() { 1e8 } else { 0. }) + s.model_speed(self.id())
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
            return [inputs(&m["input"]), format!("{} context", context(number(&m["maxContext"]))), location]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
        }
        self.local.map_or_else(String::new, |p| format!("{} · {}", text(&p["file"]), file_size(number(&p["size"]))))
    }
    fn speed(&self, s: &State) -> Option<(f64, bool)> {
        if self.catalog.is_none() || self.paused.is_some() && self.local.is_none() {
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
    rows.sort_by(|a, b| match (a.catalog, b.catalog) {
        (Some(_), Some(_)) => b.score(s).total_cmp(&a.score(s)),
        _ => a.catalog.is_none().cmp(&b.catalog.is_none()),
    });
    rows
}

fn paused_word(done: f64, size: f64) -> String {
    if size > 0. {
        format!("Paused at {}%", (100. * done / size).floor())
    } else {
        format!("Paused, {} here", file_size(done))
    }
}

pub(super) fn fit_description(plan: &V) -> (String, String, u32) {
    let memory = &plan["memory"];
    if let Some(warning) = basalt_desktop::fit::restart_warning(plan) {
        return ("Restart uncertain".into(), warning.into(), WARN);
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
    let (color, title) = match text(&memory["verdict"]) {
        "no" => return ("Doesn't fit".into(), "Doesn't fit".into(), RED),
        "ram" => (WARN, "Fits, some experts in RAM".into()),
        _ => {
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
    };
    (verdict(plan), title, color)
}

fn fit_cell(i: usize, s: &State, r: &Model, cx: &Cx) -> AnyElement {
    let id = r.id();
    let plan = s.plans.answers.get(id);
    let cell = row().min_w_0().flex_none().w(px(230.)).gap(px(10.)).measure(format!("model-fit-{i}"), cx);
    if r.loaded {
        return cell
            .child(steps::hexagon(GREEN))
            .child(label("Running", 13., SOFT))
            .id(("fit-cell", i))
            .tooltip(|_, cx| cx.new(|_| Tip("View live usage or estimate a restart.".into())).into())
            .into_any_element();
    }
    if s.plans.checking.as_deref() == Some(id) {
        return cell
            .child(steps::pulsing_hexagon(WARN, 10., 11.))
            .child(label("Measuring…", 13., SOFT))
            .measure(format!("measuring-{i}"), cx)
            .into_any_element();
    }
    if s.queued_fit(id) {
        return cell.child(label("Queued", 13., SOFT)).measure(format!("queued-{i}"), cx).into_any_element();
    }
    if !r.published() && r.local.is_none() {
        return cell.into_any_element();
    }
    if let Some(plan) = plan.filter(|p| p["memory"].is_object()) {
        let (word, title, color) = fit_description(plan);
        let stamp = s.plans.checked_at.get(id);
        return cell
            .group("model-fit")
            .child(steps::hexagon(color))
            .child(
                col()
                    .min_w_0()
                    .child(label(word, 13., SOFT).truncate().group_hover("model-fit", |d| d.text_color(rgb(INK))))
                    .when_some(stamp, |d, t| d.child(label(format!("Checked {t}"), 11., DIM))),
            )
            .id(("fit-cell", i))
            .tooltip(move |_, cx| cx.new(|_| Tip(title.clone().into())).into())
            .into_any_element();
    }
    if !s.can_check_fit() || s.plans.checking.is_some() {
        return cell
            .child(label(if plan.is_none() { "Not checked" } else { "Check failed" }, 13., DIM))
            .into_any_element();
    }
    let model = id.to_owned();
    let title = plan.map_or_else(|| "Estimate memory without loading the model".to_owned(), |p| fit_description(p).1);
    let caption = if plan.is_some() { "Retry check" } else { "Check fit" };
    cell.child(
        action(
            cx,
            ("check", i),
            page_button(caption, INK).h(px(30.)).text_size(px(13.)).hover(|d| d.border_color(rgb(SOFT))),
            move |s| s.check_fit([model.clone()]),
        )
        .debug_selector(move || format!("check-fit-{i}"))
        .tooltip(move |_, cx| cx.new(|_| Tip(title.clone().into())).into()),
    )
    .into_any_element()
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
    action(cx, SharedString::from(format!("model-{kind}-{i}")), icon_control(symbol, 36., 32., 20., CARD), run)
        .debug_selector(move || format!("{kind}-{i}"))
        .on_click(|_, _, cx| cx.stop_propagation())
        .tooltip(move |_, cx| cx.new(|_| Tip(title.clone())).into())
}

impl Desktop {
    pub fn models(&self, width: f32, cx: &Cx) -> Div {
        let s = &self.s;
        let rows = inventory(s);
        let server = s.machine["name"].as_str().unwrap_or("this server");
        let search = row()
            .measure("models-search", cx)
            .h(px(38.))
            .flex_none()
            .pl(px(12.))
            .pr(px(4.))
            .gap(px(8.))
            .rounded(px(8.))
            .bg(rgb(SELECTED))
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
            )
            .child(
                action(cx, "add-file", icon_control("fplus", 34., 32., 18., CARD), |s| s.picker("server-pack"))
                    .debug_selector(|| "add-model-file".into())
                    .tooltip(|_, cx| cx.new(|_| Tip("Add a model file".into())).into()),
            );
        let subtitle = if s.models.is_null() {
            String::new()
        } else {
            format!("Models on {server} and in the catalog. Check memory before downloading.")
        };
        let selected = s.plans.selected.len();
        let installed = list(&s.models["catalog"]["models"])
            .iter()
            .filter_map(|m| {
                let id = m["id"].as_str()?;
                s.local_pack(id).map(|_| id.to_owned())
            })
            .collect::<Vec<_>>();
        let controls = row().mt(px(10.)).gap(px(8.)).flex_wrap();
        let controls = if let Some(id) = &s.plans.checking {
            controls
                .child(
                    action(cx, "cancel-checks", page_button("Cancel checks", INK), State::cancel_checks)
                        .debug_selector(|| "cancel-checks".into()),
                )
                .child(ellipsized(
                    format!("Checking {}", s.catalog(id)["name"].as_str().unwrap_or(id)),
                    "Geist",
                    13.,
                    SOFT,
                ))
        } else if !s.can_check_fit() {
            controls.child(label("Checks need the model list and server configuration.", 13., SOFT))
        } else if selected > 0 {
            controls
                .child(
                    action(cx, "compare-models", page_button(format!("Compare selected ({selected})"), INK), |s| {
                        s.check_fit(s.plans.selected.clone())
                    })
                    .debug_selector(|| "compare-models".into()),
                )
                .child(action(cx, "clear-selection", quiet_button("Clear selection"), |s| s.plans.selected.clear()))
        } else {
            controls
                .when(!installed.is_empty(), |d| {
                    d.child(action(cx, "check-installed", page_button("Check installed", INK), move |s| {
                        s.check_fit(installed.clone())
                    }))
                })
                .child(label("Select models to compare memory estimates.", 13., SOFT))
        };
        col().child(page_heading("Models", subtitle, cx)).child(search).child(controls).child(
            col()
                .measure("models-list", cx)
                .mt(px(12.))
                .gap(px(6.))
                .flex_none()
                .min_w_0()
                .when(rows.is_empty() && !s.models.is_null(), |d| {
                    d.child(
                        label("No model matches.", 14., DIM)
                            .line_height(px(21.7))
                            .py(px(12.))
                            .measure("models-empty", cx),
                    )
                })
                .children(rows.iter().enumerate().map(|(i, r)| self.model_row(i, r, server, width, cx))),
        )
    }

    fn model_speed_cell(&self, i: usize, r: &Model, size: f64, cx: &Cx) -> Div {
        let s = &self.s;
        let mut rate = col()
            .measure(format!("model-speed-{i}"), cx)
            .items_end()
            .flex_none()
            .whitespace_nowrap()
            .when(r.catalog.is_some(), |d| d.w(px(120.)));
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
            let prefix = if live { "" } else { "up to " };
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

    fn model_actions(&self, i: usize, r: &Model, setup: Option<&V>, cx: &Cx) -> Div {
        let s = &self.s;
        let id = r.id();
        let mut acts = row()
            .measure(format!("model-actions-{i}"), cx)
            .justify_end()
            .flex_none()
            .gap(px(6.))
            .when(r.catalog.is_some(), |d| d.w(px(124.)));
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
                let mut pack = p.clone();
                if let Some(v) = setup {
                    pack["entry"] = v["entry"].clone()
                }
                acts = acts.child(row_button(cx, i, "use", "use", "Use this model", move |s| {
                    s.go(Page::Settings);
                    s.add_pack(&pack)
                }));
            }
            if !id.is_empty() {
                let model = id.to_owned();
                acts = acts.child(row_button(cx, i, "gear", "gear", format!("Settings for {}", r.name()), move |s| {
                    s.open_model(&model)
                }));
            }
        } else if r.published() {
            let model = id.to_owned();
            let resume = r.paused.map(|p| text(&p["file"]).to_owned());
            let (symbol, title) =
                if resume.is_some() { ("play", "Resume".to_owned()) } else { ("down", format!("Get {}", r.name())) };
            if s.transfers.starting.contains(id) {
                acts = acts.child(
                    icon_control(symbol, 36., 32., 20., CARD)
                        .cursor_default()
                        .measure(format!("model-get-{i}"), cx)
                        .id(("pending-get", i))
                        .on_click(|_, _, cx| cx.stop_propagation()),
                );
            } else {
                acts = acts
                    .child(row_button(cx, i, "get", symbol, title, move |s| s.get_pack(model.clone(), resume.clone())));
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

    fn model_row(&self, i: usize, r: &Model, server: &str, width: f32, cx: &Cx) -> AnyElement {
        let s = &self.s;
        let id = r.id();
        let setup = list(&s.setup.choices["setups"]).iter().find(|v| v["model"] == id);
        let size = setup.map_or(0., |v| number(&v["pack_gib"]) * 1073741824.);
        let details = r.details(server, size);
        let info = col()
            .measure(format!("model-info-{i}"), cx)
            .flex_1()
            .min_w_0()
            .child(row().child(ellipsized(r.name().to_owned(), "BasaltMedium", 15., INK)))
            .when(!details.is_empty(), |d| d.child(row().child(ellipsized(details, "Geist", 13., SOFT))));
        let plan = s.plans.answers.get(id);
        let compact = width < 790.;
        let identity = row()
            .min_w_0()
            .gap(px(12.))
            .when(!compact, |d| d.flex_1())
            .when(r.catalog.is_some() && (r.published() || r.local.is_some()), |d| {
                let picked = s.plans.selected.contains(id);
                let key = id.to_owned();
                let tick = row()
                    .size(px(18.))
                    .flex_none()
                    .border_1()
                    .border_color(rgb(if picked { INK } else { DIM }))
                    .rounded(px(4.))
                    .justify_center()
                    .when(picked, |d| d.child(icon("check").size(px(14.)).text_color(rgb(INK))));
                if s.plans.checking.is_some() {
                    return d.child(tick.opacity(0.5));
                }
                d.child(
                    action(cx, ("pick-fit", i), tick, move |s| {
                        if !s.plans.selected.remove(&key) {
                            s.plans.selected.insert(key.clone());
                        }
                    })
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .debug_selector(move || format!("pick-fit-{i}"))
                    .tooltip(|_, cx| cx.new(|_| Tip("Select for comparison".into())).into()),
                )
            })
            .child(info);
        let actions = row()
            .gap(px(if compact { 10. } else { 20. }))
            .when(compact, |d| d.flex_wrap().justify_between())
            .when(r.catalog.is_some(), |d| d.child(fit_cell(i, s, r, cx)))
            .child(self.model_speed_cell(i, r, size, cx))
            .child(self.model_actions(i, r, setup, cx));
        let body = (if compact { col() } else { row() })
            .w_full()
            .min_h(px(68.))
            .flex_none()
            .gap(px(if compact { 10. } else { 20. }))
            .px(px(18.))
            .py(px(14.))
            .rounded(px(10.))
            .bg(rgb(if r.loaded { SELECTED } else { CARD }))
            .measure(format!("model-{i}"), cx)
            .child(identity)
            .child(actions);
        if r.catalog.is_some() && (r.loaded || plan.is_some_and(|p| p["memory"].is_object())) {
            let model = id.to_owned();
            action(cx, ("fit", i), body, move |s| s.show_fit(&model)).into_any_element()
        } else {
            body.into_any_element()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{GREEN, ICON, RED, State, WARN, fit_description, inventory, json, paused_word};

    #[test]
    fn historical_estimates_do_not_hide_reference_speeds_or_reorder_models() {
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
        let rows = inventory(&s);
        assert_eq!(rows.iter().map(|r| r.id()).collect::<Vec<_>>(), ["one", "two", "too-big", "three"]);
        assert_eq!(rows[0].speed(&s), Some((44., true)));
        assert_eq!(rows[1].speed(&s), None);
        assert_eq!(rows[2].speed(&s), Some((100., false)));
        assert_eq!(rows[3].speed(&s), Some((80., false)));
        assert_eq!(rows[1].details("Lab", 3e9), "Text and images · 64K context · on Lab");
        assert_eq!(rows[3].details("Lab", 3e9), "Text · 1M context · 3.0 GB");
    }

    #[test]
    fn running_speed_survives_a_negative_estimate_but_not_sleep_or_disconnect() {
        let mut s = State::default();
        s.server = json!({"state":"running"});
        s.frame = json!({"models":[{"id":"one","status":{"value":"loaded"}}],"best":{"decode":{"tok_s":42}}});
        s.models = json!({"catalog":{"models":[{"id":"one"}]},"local":[{"path":"/packs/one","model":"one"}]});
        s.plans.answers.insert("one".into(), json!({"memory":{"verdict":"no"}}));
        assert_eq!(inventory(&s)[0].speed(&s), Some((42., true)));
        s.frame["models"][0]["asleep"] = json!(true);
        assert!(!inventory(&s)[0].loaded);
        assert_eq!(inventory(&s)[0].speed(&s), None);
        s.frame["models"][0]["asleep"] = json!(false);
        s.server["state"] = json!("stopped");
        assert!(!inventory(&s)[0].loaded);
    }
    #[test]
    fn the_server_launch_path_selects_the_same_variant_even_when_asleep() {
        let mut s = State::default();
        let path = r"C:\models\a.basalt";
        s.server = json!({"state":"running","launched_packs":{"active":path}});
        s.frame = json!({"models":[{"id":"active","status":{"value":"loaded"}}]});
        s.models = json!({"catalog":{"models":[{"id":"m"}]},"local":[{"model":"m","path":r"C:\models\b.basalt"},{"model":"m","path":path}]});
        assert!(inventory(&s)[0].loaded);
        s.frame["models"][0]["asleep"] = json!(true);
        let rows = inventory(&s);
        assert!(!rows[0].loaded);
        assert_eq!(rows[0].local.unwrap()["path"], path);
        assert_eq!(s.local_pack("m").unwrap()["path"], path);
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

use super::{shell::*, *};
use basalt_desktop::{downloads::progress, fit::context, recommendation::inputs};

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
        let no = s.plans.answers.get(self.id()).is_some_and(|p| p["memory"]["verdict"] == "no");
        (if self.loaded { 1e9 } else { 0. }) + (if self.local.is_some() { 1e8 } else { 0. })
            - (if no { 1e8 } else { 0. })
            + s.model_speed(self.id())
    }
}

fn inventory(s: &State) -> Vec<Model<'_>> {
    let mut rows = list(&s.models["catalog"]["models"])
        .iter()
        .map(|m| Model { catalog: Some(m), ..Default::default() })
        .collect::<Vec<_>>();
    let loaded = s.loaded_pack();
    for p in list(&s.models["local"]) {
        let current = loaded.is_some() && loaded.as_deref() == p["path"].as_str();
        if let Some(row) = rows.iter_mut().find(|r| r.catalog.is_some() && p["model"] == r.id()) {
            if current || row.local.is_none() {
                row.local = Some(p);
                row.loaded = current
            }
        } else {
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
    rows.retain(|r| {
        q.is_empty()
            || [r.name(), r.id(), r.local.map_or("", |p| text(&p["file"]))]
                .iter()
                .any(|v| v.to_lowercase().contains(&q))
            || r.catalog.is_some_and(|m| list(&m["input"]).iter().any(|v| text(v).to_lowercase().contains(&q)))
    });
    rows.sort_by(|a, b| a.catalog.is_none().cmp(&b.catalog.is_none()).then_with(|| b.score(s).total_cmp(&a.score(s))));
    rows
}
impl Desktop {
    pub fn models(&self, cx: &Cx) -> Div {
        let s = &self.s;
        let rows = inventory(s);
        let search = row()
            .h(px(38.))
            .flex_none()
            .pl(px(12.))
            .pr(px(4.))
            .gap(px(8.))
            .rounded(px(8.))
            .bg(rgb(0x1e1f23))
            .child(icon("search"))
            .child(div().flex_1().min_w_0().child(self.inputs["search"].clone()))
            .child(
                icon_button(cx, "add-file", "fplus", "Add a model file", |s| s.picker("server-pack"))
                    .debug_selector(|| "add-model-file".into()),
            );
        col().child(page_heading("Models", format!("What runs on {}, fastest first.", s.name()))).child(search).child(
            col()
                .mt(px(12.))
                .gap(px(6.))
                .when(rows.is_empty(), |d| d.child(label("No model matches.", 14., SOFT)))
                .children(rows.iter().enumerate().map(|(i, r)| self.model_row(i, r, cx))),
        )
    }
    fn model_row(&self, i: usize, r: &Model, cx: &Cx) -> Div {
        let s = &self.s;
        let id = r.id();
        let setup = list(&s.setup.choices["setups"]).iter().find(|v| v["model"] == id);
        let size = setup.map_or(0., |v| number(&v["pack_gib"]) * 1073741824.);
        let mut details = vec![];
        if let Some(m) = r.catalog {
            details.push(inputs(&m["input"]));
            details.push(format!("{} context", context(number(&m["maxContext"]))));
            if r.local.is_some() {
                details.push(format!("on {}", s.name()))
            } else if size > 0. {
                details.push(bytes(size))
            }
        } else if let Some(p) = r.local {
            details.push(text(&p["file"]).to_owned());
            details.push(bytes(number(&p["size"])))
        }
        details.retain(|v| !v.is_empty());
        let mut acts = row().justify_end().w(px(124.)).flex_none().gap(px(6.));
        let plan = s.plans.answers.get(id);
        let published = r.catalog.is_some_and(|m| m["repo"].is_string());
        let mut rate = col().items_end().w(px(120.)).flex_none();
        let busy = s.transfers.starting.contains(id);
        if let Some((file, t)) = r.active {
            let pause = file.to_owned();
            let cancel = pause.clone();
            let pausing = s.transfers.pausing.contains(file);
            rate = rate.child(label(if pausing { "Pausing…".into() } else { progress(t) }, 14., SOFT));
            if !pausing {
                if t["state"] == "running" {
                    acts = acts.child(icon_button(cx, ("pause", i), "pause", "Pause", move |s| s.pause_pack(&pause)))
                }
                acts = acts.child(icon_button(cx, ("cancel", i), "x", "Cancel the download", move |s| {
                    s.ask_cancel_pack(&cancel)
                }));
            }
        } else {
            let best = if r.loaded { number(&s.frame["best"]["decode"]["tok_s"]) } else { 0. };
            let speed = if best > 0. { best.round() } else { s.model_speed(id) };
            if speed > 0.
                && (r.paused.is_none() || r.local.is_some())
                && !plan.is_some_and(|p| p["memory"]["verdict"] == "no")
            {
                rate = rate.child(
                    row()
                        .when(best == 0., |d| d.child(label("up to ", 14., SOFT)))
                        .child(label(speed.to_string(), 14., FG).font_family("BasaltMedium"))
                        .child(label(" tok/s", 14., SOFT)),
                );
            }
            if busy {
                rate = rate.child(label("Starting…", 13., SOFT))
            }
            if let Some(p) = r.local {
                if r.loaded {
                    acts = acts.child(icon_button(cx, ("bench", i), "bench", "Benchmark", State::open_benchmark))
                } else {
                    let mut pack = p.clone();
                    if let Some(v) = setup {
                        pack["entry"] = v["entry"].clone()
                    }
                    acts = acts.child(icon_button(cx, ("use", i), "use", "Use this model", move |s| {
                        s.go(Page::Settings);
                        s.add_pack(&pack)
                    }))
                }
                if !id.is_empty() {
                    let model = id.to_owned();
                    acts = acts.child(icon_button(
                        cx,
                        ("gear", i),
                        "gear",
                        format!("Settings for {}", r.name()),
                        move |s| s.open_model(&model),
                    ))
                }
            } else if !busy && published {
                let model = id.to_owned();
                let resume = r.paused.map(|p| text(&p["file"]).to_owned());
                let (icon, title) = if resume.is_some() {
                    ("play", "Resume".to_owned())
                } else {
                    ("down", format!("Get {}", r.name()))
                };
                acts = acts.child(
                    icon_button(cx, ("get", i), icon, title, move |s| s.get_pack(model.clone(), resume.clone()))
                        .debug_selector(move || format!("get-{i}")),
                )
            } else if !published && r.paused.is_none() {
                acts = acts.child(label("Not published", 13., SOFT))
            }
            if let Some(p) = r.paused {
                let file = text(&p["file"]).to_owned();
                let done = number(&p["done"]);
                rate = rate.child(label(
                    if size > 0. {
                        format!("Paused at {}%", (100. * done / size).floor())
                    } else {
                        format!("Paused, {} here", bytes(done))
                    },
                    12.,
                    SOFT,
                ));
                acts = acts.child(icon_button(cx, ("discard", i), "x", "Cancel the download", move |s| {
                    s.ask_cancel_pack(&file)
                }));
            }
        }
        let name = col()
            .flex_1()
            .min_w_0()
            .child(label(r.name().to_owned(), 15., FG).font_family("BasaltMedium").truncate())
            .child(label(details.join(" · "), 13., SOFT).truncate());
        let facts = row()
            .min_w_0()
            .flex_1()
            .gap(px(20.))
            .child(name)
            .child(
                div()
                    .w(relative(0.40))
                    .max_w(px(230.))
                    .min_w_0()
                    .when(r.catalog.is_some() && (published || r.local.is_some()), |d| d.child(self.fit_cell(id))),
            )
            .child(rate);
        let model = id.to_owned();
        let facts = if plan.is_some_and(|p| p["memory"].is_object()) {
            action(cx, ("fit", i), facts, move |s| s.show_fit(&model)).into_any_element()
        } else {
            facts.into_any_element()
        };
        row()
            .w_full()
            .min_h(px(71.4))
            .flex_none()
            .gap(px(20.))
            .px(px(18.))
            .py(px(14.))
            .rounded(px(10.))
            .bg(rgb(if r.loaded { 0x1e1f23 } else { CARD }))
            .debug_selector(move || format!("model-{i}"))
            .child(facts)
            .child(acts)
    }
}

#[cfg(test)]
mod tests {
    use super::{State, inventory, json};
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

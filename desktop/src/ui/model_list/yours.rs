//! The rows of Your Models: one config entry each, with its state, its step while it loads, and what can be done to it.
use super::*;
use basalt_desktop::model_rows::{ModelRow, Standing, Step};

/// The models that can be run here, as the rows of the list.
pub(super) fn rows(s: &State) -> Vec<Model<'_>> {
    let q = s.field("search").trim().to_lowercase();
    let catalog = list(&s.models["catalog"]["models"]);
    let mut rows: Vec<Model> = s
        .model_rows()
        .into_iter()
        .map(|entry| {
            let local = list(&s.models["local"]).iter().find(|p| p["path"] == entry.path.as_str());
            let model = local.map(|p| text(&p["model"])).filter(|id| !id.is_empty());
            Model {
                catalog: model.and_then(|id| catalog.iter().find(|m| m["id"] == id)),
                local,
                loaded: entry.standing == Standing::Loaded,
                title: s.pack_name(&entry.alias, &entry.path),
                entry: Some(entry),
                ..Default::default()
            }
        })
        .collect();
    rows.retain(|r| q.is_empty() || r.matches(&q));
    rows
}

/// How many models that are not here the list offers under those that are.
const OFFERS: usize = 3;

/// The fastest models that fit this machine and are not here yet, to get from where the others are run. None while
/// the list is searched: a search is for a model that is here.
pub(super) fn offers(s: &State) -> Vec<Model<'_>> {
    if !s.field("search").trim().is_empty() {
        return Vec::new();
    }
    let mut more: Vec<Model> = inventory(s)
        .into_iter()
        .filter(|r| {
            r.local.is_none()
                && r.active.is_none()
                && r.paused.is_none()
                && r.published()
                && s.plans.answers.get(r.id()).is_some_and(|p| fit_description(p).2 == GREEN)
        })
        .collect();
    more.sort_by_cached_key(|m| fastest(s.placing_speed(m.id())));
    more.truncate(OFFERS);
    for m in &mut more {
        m.offered = true;
    }
    more
}

/// The model that was loaded when the page was opened goes first in the list.
pub(super) fn leads(s: &State, r: &Model) -> bool {
    r.entry.as_ref().is_some_and(|e| s.leads(&e.alias))
}

/// A row's state in words and its colour. An unloaded model has none: its fit says what loading it would do.
pub(in super::super) fn state_word(s: &State, entry: &ModelRow) -> Option<(String, u32)> {
    Some(match &entry.standing {
        Standing::Loaded => ("Loaded".into(), GREEN),
        Standing::Asleep => ("Asleep".into(), WARN),
        Standing::Failed(_) => ("Did not load".into(), RED),
        Standing::Missing => ("File missing".into(), RED),
        Standing::Unloaded => return None,
        Standing::Coming(step) => (
            match step {
                Step::Measuring => "Measuring fit".into(),
                Step::StartingEngine => "Starting engine".into(),
                Step::RestartingEngine => "Restarting engine".into(),
                Step::Waiting => "Waiting for a reply".into(),
                Step::Next(after) => format!("Next, after {}", s.display_name(after, "")),
                Step::Switching(from) => format!("Switching from {}", s.display_name(from, "")),
                Step::Loading(Some(percent)) => format!("Loading {percent}%"),
                Step::Loading(None) => "Loading".into(),
            },
            WARN,
        ),
    })
}

/// What a row adds under its details: why its model did not load, or the file its entry looks for.
pub(in super::super) fn message(s: &State, entry: &ModelRow) -> Option<String> {
    match &entry.standing {
        Standing::Failed(_) => Some(match s.pack_fits_on_more(&entry.path) {
            Some(cards) => set_to_one(cards),
            None => engine_view::failure_hint(s, &entry.alias),
        }),
        Standing::Missing => Some(format!("{} is not on this machine.", entry.path)),
        _ => None,
    }
}

/// The action a row leads with, as a word in a frame.
fn lead(
    cx: &Cx,
    i: usize,
    kind: &'static str,
    title: &'static str,
    run: impl Fn(&mut State) + 'static,
) -> Stateful<Div> {
    let face = label(title, 13., INK)
        .px(px(11.))
        .line_height(px(28.))
        .rounded(px(6.))
        .border_1()
        .border_color(rgb(0x333539))
        .hover(|d| d.bg(rgb(CARD)));
    action(cx, SharedString::from(format!("model-{kind}-{i}")), face, run)
        .debug_selector(move || format!("{kind}-{i}"))
        .on_click(|_, _, cx| cx.stop_propagation())
}

/// What can be done to the model of a row. The action it leads with is the last, so it is in one column down a list.
pub(in super::super) fn buttons(cx: &Cx, i: usize, entry: &ModelRow, name: &str) -> Vec<AnyElement> {
    let row = entry.clone();
    let load = move |s: &mut State| s.load_row(&row);
    let alias = entry.alias.clone();
    match &entry.standing {
        Standing::Loaded => {
            let (chat, unload) = (alias.clone(), alias);
            vec![
                row_button(cx, i, "bench", "bench", format!("Benchmark {name}"), State::open_benchmark)
                    .into_any_element(),
                row_button(cx, i, "unload", "stop", format!("Unload {name}"), move |s| {
                    s.ask_engine_for("unload", Some(&unload))
                })
                .into_any_element(),
                lead(cx, i, "chat", "Chat", move |s| s.chat_with(&chat)).into_any_element(),
            ]
        }
        Standing::Asleep => {
            vec![lead(cx, i, "wake", "Wake", move |s| s.ask_engine_for("wake", Some(&alias))).into_any_element()]
        }
        Standing::Coming(step) => vec![
            label(if matches!(step, Step::Next(_) | Step::Waiting) { "Waiting…" } else { "Loading…" }, 13., DIM)
                .px(px(11.))
                .line_height(px(30.))
                .measure(format!("model-loading-{i}"), cx)
                .into_any_element(),
        ],
        Standing::Failed(_) => vec![
            row_button(cx, i, "load", "redo", format!("Load {name} again"), load).into_any_element(),
            lead(cx, i, "log", "Open log", |s| s.open_tab(ServerTab::Log)).into_any_element(),
        ],
        Standing::Unloaded => vec![lead(cx, i, "load", "Load", load).into_any_element()],
        Standing::Missing => vec![],
    }
}

impl Desktop {
    pub(super) fn entry_actions(&self, i: usize, r: &Model, entry: &ModelRow, cx: &Cx) -> Div {
        let acts = row()
            .measure(format!("model-actions-{i}"), cx)
            .justify_end()
            .flex_none()
            .gap(px(3.))
            .min_w(px(ACTIONS))
            .children(buttons(cx, i, entry, r.name()));
        // every row keeps the place of the settings, so the actions before it line up down the list
        match Some(r.id()).filter(|id| !id.is_empty() && r.local.is_some()) {
            Some(id) => {
                let model = id.to_owned();
                acts.child(row_button(cx, i, "gear", "sliders", format!("Settings for {}", r.name()), move |s| {
                    s.open_model(&model)
                }))
            }
            None => acts.child(div().flex_none().w(px(30.))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Page, ServerTab, State, json, px, visible_models};

    /// Three models of the config on a running engine: one loaded, one unloaded, one that did not load.
    fn listed(s: &mut State) {
        s.config = json!({"text":r#"{"models":[
            {"alias":"fast","model":"/m/Tune.basalt"},
            {"alias":"qwen4","model":"/m/Qwen4.basalt"},
            {"alias":"big","model":"/m/Big.basalt"}]}"#});
        s.models = json!({"catalog":{"models":[{"id":"qwen","name":"Qwen4"},{"id":"tune","name":"Tune"}]},"local":[
            {"path":"/m/Tune.basalt","file":"Tune.basalt","model":"tune"},
            {"path":"/m/Qwen4.basalt","file":"Qwen4.basalt","model":"qwen"},
            {"path":"/m/Big.basalt","file":"Big.basalt","name":"Big"}]});
        s.server = json!({"state":"running"});
        s.frame = json!({"live":{"state":"idle"},"models":[
            {"id":"fast","status":{"value":"unloaded"}},
            {"id":"qwen4","status":{"value":"loaded"}},
            {"id":"big","status":{"value":"failed","error":"out of device memory for 16384 MiB of weights on CUDA0"}}]});
    }

    #[test]
    fn the_fastest_models_that_fit_and_are_not_here_are_offered_under_those_that_are() {
        let mut s = State::default();
        listed(&mut s);
        let more = ["a", "b", "c", "d", "big"].map(|id| json!({"id":id,"name":id,"repo":format!("o/{id}")}));
        s.models["catalog"]["models"].as_array_mut().unwrap().extend(more);
        s.cache.insert(
            "/m/v1/speeds".into(),
            json!({"speeds":[
            {"model":"a","quant":"NVFP4","tps":10},{"model":"b","quant":"NVFP4","tps":40},
            {"model":"c","quant":"NVFP4","tps":30},{"model":"d","quant":"NVFP4","tps":20},
            {"model":"big","quant":"NVFP4","tps":90}]}),
        );
        for id in ["a", "b", "c", "d"] {
            s.plans.answers.insert(id.into(), json!({"memory":{"verdict":"fits"}}));
        }
        s.plans.answers.insert("big".into(), json!({"memory":{"verdict":"no"}}));
        s.go(Page::Models);
        let rows = visible_models(&s);
        let names: Vec<_> = rows.iter().map(|r| (r.name(), r.offered)).collect();
        assert_eq!(
            names,
            [("Qwen4", false), ("Tune", false), ("Big", false), ("b", true), ("c", true), ("d", true)],
            "three at most, the fastest first, none that does not fit"
        );
        s.fields.insert("search", "tune".into());
        assert!(visible_models(&s).iter().all(|r| !r.offered));
    }

    #[test]
    fn a_failed_row_says_what_to_do_about_it() {
        let mut s = State::default();
        listed(&mut s);
        s.models["local"][2]["model"] = json!("big");
        s.frame["models"][1]["status"] = json!({"value":"unloaded"});
        let says = |s: &State| {
            let row = s.model_rows().into_iter().find(|r| r.alias == "big").unwrap();
            super::message(s, &row).unwrap()
        };
        s.frame["models"][2]["status"]["error"] = json!("--max-context 65536 needs 3435 MiB, 2867 MiB available");
        assert_eq!(says(&s), super::engine_view::failure_hint(&s, "big"));
        assert!(says(&s).contains("Lower the context"), "in words, not in flags");
        let plan = |across: &str| json!({"memory":{"verdict":"no","cards":[{}]},"across":{"memory":{"verdict":across,"cards":[{},{}]}}});
        s.plans.answers.insert("big".into(), plan("fits"));
        assert_eq!(says(&s), "Set to 1 GPU, where it doesn’t fit. It fits on 2: choose them in Model settings.");
        s.plans.answers.insert("big".into(), plan("no"));
        assert!(says(&s).contains("Lower the context"));
    }

    #[test]
    fn the_loaded_model_leads_and_two_entries_of_one_file_keep_its_name() {
        let mut s = State::default();
        listed(&mut s);
        s.go(Page::Models);
        let names = |s: &State| visible_models(s).iter().map(|r| r.name().to_owned()).collect::<Vec<_>>();
        assert_eq!(names(&s), ["Qwen4", "Tune", "Big"]);
        s.config = json!({"text":r#"{"models":[
            {"alias":"fast","model":"/m/Tune.basalt"},
            {"alias":"images","model":"/m/Tune.basalt","vision":"dynamic"}]}"#});
        assert_eq!(names(&s)[..2], ["Tune", "Tune"], "the alias under the name tells them apart");
        assert_eq!(names(&s)[2..], ["Qwen4", "Big"], "packs without an entry are rows too");
        s.open_tab(ServerTab::Catalog);
        assert!(visible_models(&s).is_empty(), "what is here is not offered again");
    }

    #[gpui::test]
    fn a_row_loads_its_model_where_the_person_is_and_a_loaded_one_offers_a_chat(cx: &mut gpui::TestAppContext) {
        let (view, win) = super::super::super::window_tests::window(cx, Page::Models);
        win.simulate_resize(gpui::size(px(1280.), px(900.)));
        win.update(|w, app| {
            view.update(app, |ui, cx| {
                listed(&mut ui.s);
                ui.s.go(Page::Models);
                ui.s.outbox.clear();
                ui.sync(w, cx)
            })
        });
        win.run_until_parked();
        // nothing is loaded: the model that did not load says so, with its reason and the way to the log
        let status = |win: &mut gpui::VisualTestContext, status: &str| {
            win.update(|w, app| {
                view.update(app, |ui, cx| {
                    ui.s.frame["models"][1]["status"] = json!({"value":status});
                    ui.sync(w, cx)
                })
            });
            win.run_until_parked();
        };
        let fit =
            |win: &mut gpui::VisualTestContext, i| win.debug_bounds(format!("model-fit-{i}").leak()).unwrap().left();
        status(win, "unloaded");
        let load = win.debug_bounds("load-1").expect("an unloaded model offers a load");
        assert!(win.debug_bounds("log-2").is_some() && win.debug_bounds("load-2").is_some(), "a failed one, both");
        assert!(win.debug_bounds("model-message-2").is_some(), "and the engine's reason");
        assert!(win.debug_bounds("model-message-1").is_none());
        // the action a row leads with is in one column, and so are the columns before it, whatever the actions
        assert_eq!(load.right(), win.debug_bounds("log-2").unwrap().right());
        assert_eq!(fit(win, 1), fit(win, 2));
        // a model loaded since: the failure is old news, and the row offers its load again
        status(win, "loaded");
        assert!(win.debug_bounds("log-2").is_none() && win.debug_bounds("model-message-2").is_none());
        assert_eq!(win.debug_bounds("load-2").map(|b| b.right()), Some(load.right()));
        // the loaded one first, then as the config has them
        let chat = win.debug_bounds("chat-0").expect("the loaded model offers a chat");
        assert!(win.debug_bounds("unload-0").is_some() && win.debug_bounds("bench-0").is_some());
        assert_eq!(load.right(), chat.right());
        assert_eq!(fit(win, 0), fit(win, 1));
        win.simulate_click(load.center(), Default::default());
        win.run_until_parked();
        win.update(|w, app| {
            view.update(app, |ui, cx| {
                assert_eq!(ui.s.modal.as_deref(), Some("engine-confirm"), "a switch is asked about first");
                ui.s.confirm_engine();
                ui.sync(w, cx)
            })
        });
        win.run_until_parked();
        win.update(|_, app| {
            let s = &view.read(app).s;
            let loads: Vec<_> = s.outbox.iter().filter(|q| q["args"][1] == "/v1/load").collect();
            assert_eq!(loads.len(), 1);
            assert_eq!(loads[0]["args"][2], json!({"model":"fast"}));
            assert!(s.page == Page::Models, "a load leaves the person on the page");
        });
        assert_eq!(win.debug_bounds("chat-0"), Some(chat), "and its row where it was pressed");
        assert!(win.debug_bounds("model-loading-1").is_some());
        // loaded, it still does not move: the list is placed when the page is opened
        win.update(|w, app| {
            view.update(app, |ui, cx| {
                ui.s.frame["models"][0]["status"] = json!({"value":"loaded"});
                ui.s.frame["models"][1]["status"] = json!({"value":"unloaded"});
                ui.s.drive_model();
                ui.sync(w, cx)
            })
        });
        win.run_until_parked();
        assert!(win.debug_bounds("chat-1").is_some() && win.debug_bounds("load-0").is_some());
        let chat = win.debug_bounds("chat-1").unwrap();
        win.simulate_click(chat.center(), Default::default());
        win.run_until_parked();
        win.update(|_, app| {
            let s = &view.read(app).s;
            assert!(s.page == Page::Chat);
            assert_eq!(s.chat.picked, "fast");
        });
    }

    #[gpui::test]
    fn two_packs_of_one_model_are_told_apart_by_their_files(cx: &mut gpui::TestAppContext) {
        let (view, win) = super::super::super::window_tests::window(cx, Page::Models);
        for width in [1440., 1000.] {
            win.simulate_resize(gpui::size(px(width), px(900.)));
            for page in [Page::Models, Page::Engine] {
                win.update(|w, app| {
                    view.update(app, |ui, cx| {
                        listed(&mut ui.s);
                        ui.s.config = json!({"text":r#"{"models":[
                            {"alias":"qwen4","model":"/m/Qwen4-NVFP4.basalt"},
                            {"alias":"other","model":"/m/Qwen4-Uncensored-NVFP4.basalt"}]}"#});
                        ui.s.models["local"] = json!([
                            {"path":"/m/Qwen4-NVFP4.basalt","file":"Qwen4-NVFP4.basalt","model":"qwen"},
                            {"path":"/m/Qwen4-Uncensored-NVFP4.basalt","file":"Qwen4-Uncensored-NVFP4.basalt","model":"qwen"}]);
                        ui.s.go(page);
                        ui.sync(w, cx)
                    })
                });
                win.run_until_parked();
                if page == Page::Models {
                    let alias = win.debug_bounds("model-alias-1").expect("the entry's name beside the model's");
                    let info = win.debug_bounds("model-info-1").unwrap();
                    assert!(
                        alias.right() <= info.right() + px(0.5) && alias.bottom() <= info.top() + px(23.5),
                        "{width}"
                    );
                }
                let (row, file) = match page {
                    Page::Models => ("model-info", "model-file"),
                    _ => ("engine-model", "engine-model-file"),
                };
                for i in 0..2 {
                    let row = win.debug_bounds(format!("{row}-{i}").leak()).unwrap();
                    let file = win.debug_bounds(format!("{file}-{i}").leak()).unwrap();
                    assert!(file.size.width > px(150.) && file.right() <= row.right() + px(0.5), "{width}: {file:?}");
                    assert!(file.top() > row.top() && file.bottom() <= row.bottom() + px(0.5), "{width}");
                }
            }
        }
    }
}

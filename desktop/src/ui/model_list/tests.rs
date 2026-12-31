use super::{
    GPU_IN_USE, GREEN, ICON, Page, RED, SPILL, State, WARN, experts_line, fit_description, fit_word, inventory, json,
    paused_word, visible_models,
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
    s.open_tab(super::ServerTab::Catalog);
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
                ui.s.open_tab(super::ServerTab::Catalog);
                ui.s.modal = None;
                ui.sync(w, cx)
            })
        });
        win.run_until_parked();
        // by name: the long one, Gemma, Flash-Next
        let (long, info) = (win.debug_bounds("model-version-0").unwrap(), win.debug_bounds("model-info-0").unwrap());
        assert!(long.right() <= info.right() + px(0.5), "{width}: a long name gives way to its version");
        assert!(win.debug_bounds("model-version-1").is_none(), "{width}: one version, nothing to pick");
        let (fnext, info) = (win.debug_bounds("model-version-2").unwrap(), win.debug_bounds("model-info-2").unwrap());
        assert_eq!(fnext.size.height, px(22.), "{width}");
        assert!(fnext.top() >= info.top() && fnext.bottom() <= info.top() + px(23.5), "{width}: on the name's line");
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
    use gpui::{ScrollDelta, ScrollEvent, point, px};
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
        win.simulate_event(ScrollEvent {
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

#[test]
fn model_order_can_reverse_and_missing_values_stay_last() {
    let mut s = State::default();
    listed(&mut s);
    s.plans.answers.remove("long");
    s.plans.answers.get_mut("one").unwrap()["memory"]["verdict"] = json!("ram");
    s.setup.choices = json!({"setups":[{"model":"fn","pack_gib":7},{"model":"one","pack_gib":3}]});
    for (sort, expected) in [
        ("Name", ["long", "one", "fn"]),
        ("Name Z to A", ["fn", "one", "long"]),
        ("Best fit", ["fn", "one", "long"]),
        ("Worst fit", ["one", "fn", "long"]),
        ("Smallest first", ["one", "fn", "long"]),
        ("Largest first", ["fn", "one", "long"]),
    ] {
        s.cache.insert("models-sort".into(), json!(sort));
        let rows = visible_models(&s);
        assert_eq!(rows.iter().map(|m| m.id()).collect::<Vec<_>>(), expected, "{sort}");
    }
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
    s.open_tab(super::ServerTab::Catalog);
    assert_eq!(order(&s), ["one", "long", "fn"], "the only version's own speed, else NVFP4's");
    s.cache.insert("models-sort".into(), json!("Slowest first"));
    assert_eq!(order(&s), ["fn", "long", "one"]);
    s.cache.remove("models-sort");
    for (id, mut plan) in plans {
        if id == "fn" {
            plan["recommended"] = json!("Qwen3.8-FN-Q8_0.basalt");
        }
        s.plans.answers.insert(id, plan);
        assert_eq!(order(&s), ["one", "long", "fn"]);
    }
    assert_eq!(s.model_speed("fn"), 300., "the row shows its version's speed at once");
    s.go(Page::Models);
    s.open_tab(super::ServerTab::Catalog);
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
    s.open_tab(super::ServerTab::Catalog);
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
    s.open_tab(super::ServerTab::Catalog);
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
    s.open_tab(super::ServerTab::Catalog);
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
    assert_eq!(fit_description(&ram), ("Experts in RAM · 1M context".into(), "Fits, some experts in RAM".into(), WARN));
    assert_eq!(fit_description(&json!({"memory":{"verdict":"no"}})), ("Doesn't fit".into(), "Doesn't fit".into(), RED));
    assert_eq!(
        fit_description(&json!({"error":"Unavailable"})),
        ("No fit preview".into(), "No fit preview: Unavailable".into(), ICON)
    );
    assert_eq!(paused_word(159., 1000.), "Paused at 15%");
    assert_eq!(paused_word(1500000., 0.), "Paused, 1.5 MB here");
}

#[test]
fn a_card_another_program_fills_is_in_use_and_the_model_is_not_called_too_large() {
    const GIB: u64 = 1 << 30;
    let mut plan = json!({"cards":[{"visible":0,"name":"NVIDIA GeForce RTX 5090"}],"memory":{"verdict":"no",
            "cards":[{"visible":0,"used":6 * GIB,"reserve":GIB,"free":4 * GIB,"total":32 * GIB}]}});
    let (word, title, color) = fit_description(&plan);
    assert_eq!((word.as_str(), color), (GPU_IN_USE, WARN));
    assert_eq!(title, "Other programs hold 28 GB of the RTX 5090. Without them this model fits.");
    plan["memory"]["cards"][0]["used"] = json!(40 * GIB);
    assert_eq!(fit_description(&plan).2, RED);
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

#[test]
fn a_model_set_to_one_card_that_two_would_hold_says_so() {
    let mut s = State::default();
    s.hardware = json!({"gpus":[{},{}]});
    let mut plan = json!({"memory":{"verdict":"no","cards":[{}]}});
    let word = |plan: &super::V| fit_word(&s, plan);
    assert_eq!((word(&plan).0.as_str(), word(&plan).2), ("Too large for 1 GPU", RED));
    plan["across"] = json!({"memory":{"verdict":"fits","cards":[{},{}]}});
    let (says, title, color) = word(&plan);
    assert_eq!((says.as_str(), color), ("Fits on 2 GPUs", WARN));
    assert_eq!(title, "Set to 1 GPU, where it doesn’t fit. It fits on 2: choose them in Model settings.");
}

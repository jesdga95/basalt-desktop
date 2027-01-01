use super::*;
#[test]
fn a_row_names_the_version_here_then_the_recommended_one() {
    let mut s = State::default();
    assert_eq!(s.row_version("m"), None);
    s.plans.answers.insert("m".into(), json!({"file":"M-Q8_0.basalt","recommended":null}));
    assert_eq!(s.row_version("m"), Some("M-Q8_0.basalt"));
    s.setup.choices = json!({"setups":[{"model":"m","file":"M-MXFP8.basalt"}]});
    assert_eq!(s.row_version("m"), Some("M-MXFP8.basalt"));
    s.plans.answers.insert("m".into(), json!({"file":"M-Q8_0.basalt","recommended":"M-NVFP4.basalt"}));
    assert_eq!(s.row_version("m"), Some("M-NVFP4.basalt"));
    s.models = json!({"local":[{"model":"m","path":"/m","file":"M-UD-IQ1_S.basalt"}]});
    assert_eq!(s.row_version("m"), Some("M-UD-IQ1_S.basalt"));
}
#[test]
fn older_managers_cannot_measure_an_ambiguous_file() {
    let mut s = State::default();
    s.models = json!({"local":[{"model":"m","path":"/a"},{"model":"m","path":"/b"}]});
    assert!(s.ambiguous_legacy_pack("m"));
    s.models["configured"] = json!({});
    assert!(!s.ambiguous_legacy_pack("m"));
}
#[test]
fn preview_prefers_the_running_variant_and_alias() {
    let mut s = State::default();
    s.page = Page::Models;
    s.server = json!({"state":"running"});
    s.frame = json!({"models":[{"id":"active","status":{"value":"loaded"}}]});
    s.models = json!({"configured":{},"catalog":{"models":[{"id":"m"}]},"local":[{"model":"m","path":"/a"},{"model":"m","path":"/b"}]});
    s.config =
        json!({"text":json!({"models":[{"alias":"other","model":"/b"},{"alias":"active","model":"/b"}]}).to_string()});
    s.plans.inventory_ready = true;
    s.plans.config_ready = true;
    s.plan_models();
    let sent = &s.outbox[0]["args"][2];
    assert_eq!(sent["pack"], "/b");
    assert_eq!(sent["entry"]["alias"], "active");
}
#[test]
fn only_one_plan_runs_and_leaving_ignores_late_results() {
    let mut s = State::default();
    s.page = Page::Models;
    s.models = json!({"catalog":{"models":[{"id":"remote","repo":"org/r"},{"id":"here"}]},"local":[{"model":"here","path":"/p"}]});
    s.config = json!({"text":"{\"models\":[{\"alias\":\"mine\",\"model\":\"/p\",\"kv\":\"int8\"}]}"});
    s.plans.inventory_ready = true;
    s.plans.config_ready = true;
    s.plan_models();
    assert_eq!(s.outbox.len(), 1);
    assert_eq!(s.outbox[0]["args"][2]["entry"]["kv"], "int8");
    s.receive(json!({"id":1,"reply":{"ok":true,"value":{"memory":{"verdict":"fits"}}}}));
    assert_eq!(s.outbox[1]["args"][2]["model"], "remote");
    s.go(Page::Chat);
    assert_eq!(s.outbox[2]["channel"], "manager:abort");
    s.receive(json!({"id":2,"reply":{"ok":true,"value":{}}}));
    assert!(!s.plans.answers.contains_key("remote"));
}
#[test]
fn uncertain_restart_is_scoped_to_the_planned_gpu_and_host() {
    let mut p = json!({"memory":{"verdict":"no","cards":[{"visible":0,"device":0}],"host":{"total":3,"available":4}},
         "cards":[{"visible":0,"smi":2}],"restart":{"unknown_vram":[0],"ram_reclaimed":false}});
    assert!(restart_warning(&p).is_none());
    p["restart"]["unknown_vram"] = json!([2]);
    assert!(restart_warning(&p).unwrap().contains("VRAM"));
    p["memory"]["cards"][0]["total"] = json!(8192);
    p["memory"]["cards"][0]["weights"] = json!(12288);
    assert!(restart_warning(&p).is_none());
    p["memory"]["cards"][0]["weights"] = json!(4096);
    p["restart"]["unknown_vram"] = json!([]);
    p["memory"]["host"]["available"] = json!(2);
    assert!(restart_warning(&p).is_some());
    p["error"] = json!("gpu-mode unavailable");
    assert!(restart_warning(&p).is_none());
    p["error"] = V::Null;
    p["restart"] = V::Null;
    assert!(restart_warning(&p).is_none());
}
#[test]
fn peer_usage_cannot_fix_a_main_card_shortage_or_a_hard_kv_floor() {
    let mut p = json!({"memory":{"verdict":"no","cards":[
        {"role":"main","visible":0,"device":0,"total":8,"free":4,"weights":6,"kv":{"bytes":3,"full":5}},
        {"role":"peer","visible":1,"device":1,"free":8,"total":8}]},
        "restart":{"unknown_vram":[0],"ram_reclaimed":false}});
    assert!(restart_warning(&p).is_none());
    p["memory"]["cards"][0]["kv"]["bytes"] = json!(1);
    assert!(restart_warning(&p).is_some());
    p["restart"]["unknown_vram"] = json!([1]);
    assert!(restart_warning(&p).is_none());
}
#[test]
fn split_layers_may_move_when_another_gpu_releases_memory() {
    let mut p = json!({"memory":{"verdict":"no","cards":[
        {"role":"main","device":0,"total":12,"free":11,"weights":14},
        {"role":"split","device":1,"total":12,"free":4,"weights":6}]},
        "restart":{"unknown_vram":[1],"ram_reclaimed":true}});
    assert!(restart_warning(&p).is_some());
    p["memory"]["cards"][1]["weights"] = json!(10);
    assert!(restart_warning(&p).is_none());
    p["memory"]["cards"][1]["weights"] = json!(11);
    assert!(restart_warning(&p).is_none());
}
#[test]
fn reads_context_and_card_names_from_the_engine() {
    let a =
        json!({"cards":[{"visible":3,"name":"NVIDIA GeForce RTX 5090"}],"memory":{"verdict":"ram","context":1048576}});
    assert_eq!(card_name(&a, &json!({"visible":3})), "RTX 5090");
    assert_eq!(verdict(&a), "Experts in RAM · 1M context");
    assert_eq!(context(131072.), "128K");
    assert_eq!(memory_size(1073741824.), "1.0 GB");
}

fn populate(s: &mut State) {
    populate_with(
        s,
        json!({"configured":{},"local":[{"model":"local","path":"/a"}],
        "catalog":{"models":[{"id":"remote","repo":"a/b"},{"id":"local"},{"id":"visible","repo":"a/c"},{"id":"remote","repo":"a/b"}]}}),
    );
}
fn populate_with(s: &mut State, models: V) {
    s.go(Page::Models);
    for (url, value) in [("/m/v1/config", json!({"text":"{\"models\":[]}"})), ("/m/v1/models", models)] {
        let id = s.outbox.iter().rev().find(|q| q["args"][1] == url).unwrap()["id"].clone();
        s.receive(json!({"id":id,"reply":{"ok":true,"value":value}}));
    }
}
fn reply(s: &mut State) {
    let req = s.outbox.last().unwrap();
    assert_eq!(req["args"][1], "/m/v1/models/fit");
    s.receive(json!({"id":req["id"],"reply":{"ok":true,"value":{"memory":{"verdict":"fits"}}}}));
}
fn checks(s: &State) -> usize {
    s.outbox.iter().filter(|q| q["args"][1] == "/m/v1/models/fit").count()
}
#[test]
fn prioritize_without_restarting_and_reuse_on_return() {
    let mut s = State::default();
    populate(&mut s);
    assert_eq!(s.plans.checking.as_deref(), Some("local"));
    s.prioritize_fit(vec!["visible".into()]);
    s.plan_models();
    assert_eq!(checks(&s), 1);
    reply(&mut s);
    assert_eq!(s.plans.checking.as_deref(), Some("visible"));
    reply(&mut s);
    assert_eq!(s.plans.checking.as_deref(), Some("remote"));
    reply(&mut s);
    assert!(s.plans.checking.is_none());
    s.go(Page::Chat);
    populate(&mut s);
    s.open_model("local");
    s.close_model();
    assert_eq!(checks(&s), 4, "only the editor needs a new plan");
    assert_eq!(s.plans.answers.len(), 3);
    s.plans.started = Some(Instant::now() - MAX_AGE);
    s.plan_models();
    assert_eq!(checks(&s), 5);
}
/// The first check goes out before the list is drawn: it is of the row the speeds put on top, or, with no speeds yet,
/// of a model with one version to plan. The rows on screen then go top to bottom, installed or not.
#[test]
fn rows_are_checked_in_the_order_they_are_read() {
    let start = |speeds: V| {
        let mut s = State::default();
        s.page = Page::Models;
        s.cache.insert("/m/v1/speeds".into(), json!({"speeds":speeds}));
        s.models = json!({"catalog":{"models":[{"id":"many","repo":"a/m","packs":["m-Q8_0.basalt","m-NVFP4.basalt"]},
            {"id":"one","repo":"a/o"},{"id":"fast","repo":"a/f"},{"id":"here","repo":"a/h"}]},
            "local":[]});
        s.plans.inventory_ready = true;
        s.plans.config_ready = true;
        s.plan_models();
        s
    };
    assert_eq!(start(json!([])).plans.checking.as_deref(), Some("one"));
    let mut s = start(json!([{"model":"fast","quant":"NVFP4","tps":300},{"model":"many","quant":"NVFP4","tps":200}]));
    assert_eq!(s.plans.checking.as_deref(), Some("fast"));
    s.models["local"] = json!([{"model":"here","path":"/h","file":"h.basalt"}]);
    s.prioritize_fit(["fast", "one", "here"].map(String::from).to_vec());
    let mut order = Vec::new();
    while s.plans.pending {
        order.push(s.plans.checking.clone().unwrap());
        reply(&mut s);
    }
    assert_eq!(order, ["fast", "one", "here", "many"]);
}
#[test]
fn config_notification_clears_stale_fit_even_if_read_fails() {
    let mut s = State::default();
    populate(&mut s);
    reply(&mut s);
    let late = s.outbox.last().unwrap()["id"].clone();
    s.receive(json!({"event":"stream:message","data":{"type":"config","version":2}}));
    let id = s.outbox.iter().rev().find(|q| q["args"][1] == "/m/v1/config").unwrap()["id"].clone();
    s.receive(json!({"id":id,"reply":{"ok":false,"error":"read failed"}}));
    s.receive(json!({"id":late,"reply":{"ok":true,"value":{"memory":{"verdict":"fits"}}}}));
    assert!(s.plans.answers.is_empty());
    assert!(!s.plans.config_ready && !s.plans.pending);
}
#[test]
fn reclaimable_usage_is_stable_and_other_apps_trigger_a_recheck() {
    let mut s = State::default();
    s.server = json!({"state":"running","pid":7});
    let hardware = |used, held| json!({"ram_total_mib":64000,"ram_used_mib":16000,"gpus":[{"index":0,"vram_mib":16000,"used_mib":used,"engine_mib":held}]});
    s.fit_hardware(hardware(11000, 10000));
    populate(&mut s);
    // 600 MiB to spare on the card
    let plan = json!({"cards":[{"visible":0,"smi":0}],"memory":{"verdict":"fits","cards":[{"visible":0,"free":15000u64<<20,"used":14400u64<<20}]}});
    while s.plans.pending {
        reply_with(&mut s, plan.clone());
    }
    s.fit_hardware(hardware(12050, 11000));
    s.fit_hardware(hardware(12050, 11000));
    assert!(s.plans.answers.contains_key("local"));
    s.fit_hardware(hardware(13000, 11000));
    assert!(s.plans.answers.contains_key("local"), "one sample is not enough");
    s.fit_hardware(hardware(13000, 11000));
    assert_eq!(s.plans.checking.as_deref(), Some("local"));
    assert_eq!(s.plans.answers.len(), 3, "measured again in place");
    s.open_tab(ServerTab::Storage);
    assert!(!s.plans.pending);
    s.open_tab(ServerTab::Catalog);
    assert_eq!(s.plans.checking.as_deref(), Some("local"));
}

#[test]
fn small_memory_changes_only_trigger_replanning_when_the_verdict_can_change() {
    let sample = |used| Memory::read(&json!({"gpus":[{"index":2,"used_mib":used,"vram_mib":8192}]}), false);
    let plan = json!({"cards":[{"visible":0,"smi":2}],"memory":{"cards":[{"visible":0,"free":4096u64<<20,"used":4000u64<<20}]}});
    let answers = HashMap::from([("m".into(), plan)]);
    assert!(!sample(4096).flips(&sample(4110), &answers));
    assert!(sample(4096).flips(&sample(4200), &answers));
}

// Each plan runs the engine, which takes VRAM and RAM for itself while it measures, and idle
// memory moves a little all the time: neither may wipe the answers.
fn sample(used: u64, ram_used: u64) -> V {
    json!({"ram_total_mib":64000,"ram_used_mib":ram_used,"gpus":[{"index":0,"name":"RTX 5090","vram_mib":32000,"used_mib":used}]})
}
fn reply_with(s: &mut State, plan: V) {
    let req = s.outbox.iter().rev().find(|q| q["args"][1] == "/m/v1/models/fit").unwrap();
    s.receive(json!({"id":req["id"],"reply":{"ok":true,"value":plan}}));
}
fn tight() -> V {
    // Fits with 200 MiB of VRAM and 1000 MiB of RAM to spare.
    json!({"cards":[{"visible":0,"smi":0}],"memory":{"verdict":"fits","host":{"total":33000u64<<20},
        "cards":[{"visible":0,"free":30000u64<<20,"used":29800u64<<20}]}})
}
#[test]
fn measuring_and_idle_drift_never_restart_a_settled_catalog() {
    let mut s = State::default();
    let server = json!({"type":"server","state":"running","pid":7});
    let frame = json!({"type":"state","data":{"engine":{"model":"/a"},"live":{"state":"ready"},
        "models":[{"id":"chat","status":{"value":"loaded"}}]}});
    s.receive(json!({"event":"stream:message","data":server}));
    s.receive(json!({"event":"stream:message","data":frame}));
    s.fit_hardware(sample(2000, 30000));
    populate(&mut s);
    for poll in 0..60u64 {
        s.receive(json!({"event":"stream:message","data":frame}));
        s.receive(json!({"event":"stream:message","data":server}));
        if s.plans.pending {
            // the engine's own dry run, longer than a sample: a CUDA context and its RAM
            s.fit_hardware(sample(2000 + 500, 30000 + 1500));
            s.fit_hardware(sample(2000 + 500, 30000 + 1500));
            reply_with(&mut s, tight());
            // taken before the engine exited, it arrives after the answer
            s.fit_hardware(sample(2000 + 500, 30000 + 1500));
        } else {
            s.fit_hardware(sample(2000 + poll % 3 * 60, 30000 + poll % 4 * 300));
        }
    }
    assert_eq!(checks(&s), 3, "one round of plans");
    assert_eq!(s.plans.answers.len(), 3);
    assert!(!s.plans.pending);
}

#[test]
fn planning_versions_never_restarts_the_plans() {
    let mut s = State::default();
    s.fit_hardware(sample(2000, 30000));
    populate(&mut s);
    while s.plans.pending {
        reply_with(&mut s, tight());
    }
    let rows = checks(&s);
    let files: Vec<String> = (1..=3).map(|n| format!("M-Q{n}.basalt")).collect();
    for m in s.models["catalog"]["models"].as_array_mut().unwrap() {
        if m["id"] == "remote" {
            m["packs"] = json!(files);
        }
    }
    s.open_versions("remote");
    let listing: Vec<V> = files.iter().map(|f| json!({"file":f,"size":1})).collect();
    let id = s.outbox.last().unwrap()["id"].clone();
    s.receive(json!({"id":id,"reply":{"ok":true,"value":listing}}));
    while s.measuring_version() {
        // the version's own dry run takes more than the rows' plans leave
        s.fit_hardware(sample(2500, 31500));
        s.fit_hardware(sample(2500, 31500));
        reply_with(&mut s, tight());
        s.fit_hardware(sample(2500, 31500));
        assert!(checks(&s) <= rows + files.len(), "each version is planned once");
    }
    s.fit_hardware(sample(2000, 30000));
    assert_eq!(checks(&s), rows + files.len());
    assert_eq!((s.versions.answers.len(), s.plans.answers.len()), (3, 3));
    // nor does the plan of a pack that is being added
    s.close_versions();
    s.models["local"] =
        json!([{"model":"remote","path":"/1","file":files[0]},{"model":"remote","path":"/2","file":files[1]}]);
    s.config = json!({"text":r#"{"models":[]}"#});
    let second = s.models["local"][1].clone();
    s.use_pack(&second);
    assert_eq!(checks(&s), rows + files.len() + 1);
    s.fit_hardware(sample(2500, 31500));
    s.fit_hardware(sample(2500, 31500));
    assert_eq!(s.plans.answers.len(), 3);
}

#[test]
fn hardware_config_engine_and_inventory_changes_measure_again() {
    let settle = |s: &mut State| {
        while s.plans.pending {
            reply_with(s, tight());
        }
        assert_eq!(s.plans.answers.len(), 3);
    };
    let mut s = State::default();
    s.fit_hardware(sample(2000, 30000));
    populate(&mut s);
    settle(&mut s);
    let mut rounds = 1;
    let mut again = |s: &mut State, what: &str| {
        rounds += 1;
        if !s.plans.pending {
            populate(s);
        }
        settle(s);
        assert_eq!(checks(s), 3 * rounds, "{what}");
    };
    let mut two = sample(2000, 30000);
    two["gpus"].as_array_mut().unwrap().push(json!({"index":1,"name":"RTX 5060 Ti","vram_mib":16000,"used_mib":0}));
    s.fit_hardware(two);
    again(&mut s, "a card added");
    s.fit_hardware(sample(2000, 30000));
    again(&mut s, "a card removed");
    s.fit_hardware(json!({"ram_total_mib":128000,"ram_used_mib":30000,"gpus":sample(2000, 30000)["gpus"]}));
    again(&mut s, "more RAM");
    s.fit_hardware(sample(2000, 30000));
    again(&mut s, "less RAM");
    // another app takes 300 MiB of VRAM: more than the 200 MiB the answers leave
    s.fit_hardware(sample(2300, 30000));
    s.fit_hardware(sample(2300, 30000));
    again(&mut s, "a verdict flips");
    s.receive(json!({"event":"stream:message","data":{"type":"config"}}));
    again(&mut s, "config");
    s.receive(json!({"event":"stream:message","data":{"type":"job","id":"switch-v2","state":"done"}}));
    again(&mut s, "engine switched");
    s.inventory();
    let id = s.outbox.last().unwrap()["id"].clone();
    s.receive(json!({"id":id,"reply":{"ok":true,"value":{"configured":{},"local":[],
        "catalog":{"models":[{"id":"remote","repo":"a/b"},{"id":"local","repo":"a/d"},{"id":"visible","repo":"a/c"}]}}}}));
    again(&mut s, "inventory");
}

fn settle(s: &mut State) {
    while s.plans.pending {
        reply_with(s, tight());
    }
}
fn engine(s: &mut State, a: &str, b: &str) {
    let models = json!([{"id":"a","status":{"value":a}},{"id":"b","status":{"value":b}}]);
    let frame = json!({"type":"state","data":{"live":{"state":"ready"},"models":models}});
    s.receive(json!({"event":"stream:message","data":frame}));
}
#[test]
fn a_load_keeps_every_answer_and_measures_again_once_it_is_done() {
    let mut s = State::default();
    s.receive(json!({"event":"stream:message","data":{"type":"server","state":"running","pid":7}}));
    engine(&mut s, "loaded", "unloaded");
    s.fit_hardware(sample(2000, 30000));
    populate(&mut s);
    settle(&mut s);
    assert_eq!(checks(&s), 3);
    s.load_model("b");
    // the cards empty and fill as one model goes and the other comes, and a card wakes
    let mut woken = sample(9000, 30000);
    woken["gpus"].as_array_mut().unwrap().push(json!({"index":1,"name":"RTX 5060 Ti","vram_mib":16000}));
    for (a, b, hw) in [
        ("loaded", "unloaded", sample(2000, 30000)),
        ("unloaded", "loading", sample(600, 30000)),
        ("unloaded", "loading", woken.clone()),
    ] {
        engine(&mut s, a, b);
        s.fit_hardware(hw.clone());
        s.fit_hardware(hw);
        assert_eq!(s.plans.answers.len(), 3, "{a}/{b}: every row keeps its answer");
        assert!(!s.plans.pending, "{a}/{b}: nothing is measured");
    }
    assert_eq!(checks(&s), 3);
    engine(&mut s, "unloaded", "loaded");
    assert!(s.plans.pending, "measured again once loaded");
    while s.plans.pending {
        assert_eq!(s.plans.answers.len(), 3, "each row shows its answer until the new one comes");
        s.fit_hardware(woken.clone());
        reply_with(&mut s, tight());
    }
    for _ in 0..5 {
        engine(&mut s, "unloaded", "loaded");
        s.fit_hardware(woken.clone());
    }
    assert_eq!(checks(&s), 6, "one round");
    assert_eq!(s.plans.answers.len(), 3);
}
#[test]
fn while_the_engine_settles_memory_neither_clears_the_answers_nor_starts_a_plan() {
    let settling: [fn(&mut State); 6] = [
        |s| s.server = json!({"state":"starting"}),
        |s| s.server = json!({"state":"stopping"}),
        |s| s.frame = json!({"live":{"state":"loading"}}),
        |s| s.frame = json!({"models":[{"id":"b","status":{"value":"loading"}}]}),
        |s| {
            s.cache.insert("loading-model".into(), json!("b"));
        },
        |s| {
            s.cache.insert("want-model".into(), json!("b"));
            s.cache.insert("want-started".into(), json!(true));
        },
    ];
    for (n, start) in settling.iter().enumerate() {
        let mut s = State::default();
        s.fit_hardware(sample(2000, 30000));
        populate(&mut s);
        settle(&mut s);
        start(&mut s);
        // more than the 200 MiB the answers leave, then a card more
        s.fit_hardware(sample(2300, 30000));
        s.fit_hardware(sample(2300, 30000));
        let mut two = sample(2300, 30000);
        two["gpus"].as_array_mut().unwrap().push(json!({"index":1,"name":"RTX 5060 Ti","vram_mib":16000}));
        s.fit_hardware(two);
        s.plans.answers.remove("visible");
        s.plan_models();
        assert_eq!((checks(&s), s.plans.answers.len()), (3, 2), "{n}");
        (s.server, s.frame) = (V::Null, V::Null);
        for key in ["loading-model", "want-model", "want-started"] {
            s.cache.remove(key);
        }
        s.fit_hardware(sample(2300, 30000));
        assert_eq!(s.plans.checking.as_deref(), Some("visible"), "{n}: what was held back is measured");
        settle(&mut s);
        assert_eq!(s.plans.answers.len(), 3);
    }
}
#[test]
fn a_new_measure_shows_the_old_answers_and_moves_no_row_until_the_next_visit() {
    let models = json!({"configured":{},"local":[],"catalog":{"models":[
        {"id":"big","repo":"a/b","packs":["B-Q8_0.basalt","B-NVFP4.basalt"]},{"id":"small","repo":"a/s"}]}});
    let mut s = State::default();
    s.cache.insert(
        "/m/v1/speeds".into(),
        json!({"speeds":[{"model":"big","quant":"Q8_0","tps":100},{"model":"big","quant":"NVFP4","tps":50},
            {"model":"small","quant":"NVFP4","tps":70}]}),
    );
    s.fit_hardware(sample(2000, 30000));
    populate_with(&mut s, models.clone());
    let answer = |s: &mut State, big: V, small: V| {
        while let Some(id) = s.plans.checking.clone() {
            reply_with(s, if id == "big" { big.clone() } else { small.clone() });
        }
    };
    let fits = |file: &str| json!({"recommended":file,"memory":{"verdict":"fits"}});
    answer(&mut s, fits("B-Q8_0.basalt"), json!({"memory":{"verdict":"no"}}));
    populate_with(&mut s, models.clone());
    assert_eq!((s.placing_speed("big"), s.plans.ranked_out.len()), (100., 1));
    let mut two = sample(2000, 30000);
    two["gpus"].as_array_mut().unwrap().push(json!({"index":1,"name":"RTX 5060 Ti","vram_mib":16000}));
    s.fit_hardware(two);
    assert!(s.plans.pending);
    assert_eq!(s.plans.answers["small"]["memory"]["verdict"], "no", "the old answer shows while it is measured");
    answer(&mut s, fits("B-NVFP4.basalt"), json!({"memory":{"verdict":"fits"}}));
    assert_eq!(s.reference_speed("big"), 50., "the row names its new version");
    assert_eq!((s.placing_speed("big"), s.plans.ranked_out.len()), (100., 1), "and keeps its place");
    populate_with(&mut s, models);
    assert_eq!((s.placing_speed("big"), s.plans.ranked_out.len()), (50., 0), "the next visit places it anew");
}
#[test]
fn an_answer_of_another_version_than_the_row_now_is_not_shown_again() {
    let mut s = State::default();
    s.page = Page::Models;
    s.models = json!({"catalog":{"models":[{"id":"m","repo":"a/m"},{"id":"o","repo":"a/o"}]},
        "local":[{"model":"m","path":"/2","file":"M-Q2.basalt"}]});
    s.plans.inventory_ready = true;
    s.plans.config_ready = true;
    s.plans.answers.insert("m".into(), json!({"file":"M-Q1.basalt","memory":{"verdict":"fits"}}));
    s.plans.answers.insert("o".into(), json!({"memory":{"verdict":"fits"}}));
    s.remeasure_fit();
    assert!(!s.plans.answers.contains_key("m"));
    assert!(s.plans.answers.contains_key("o"));
    settle(&mut s);
    assert_eq!(checks(&s), 2, "both are measured again");
}
#[test]
fn model_settings_previews_again_when_the_memory_moves() {
    let mut s = State::default();
    s.fit_hardware(sample(2000, 30000));
    populate(&mut s);
    settle(&mut s);
    s.open_model("local");
    reply_with(&mut s, tight());
    assert!(s.editor.plan.is_object());
    let sent = checks(&s);
    let mut two = sample(2000, 30000);
    two["gpus"].as_array_mut().unwrap().push(json!({"index":1,"name":"RTX 5060 Ti","vram_mib":16000}));
    s.fit_hardware(two);
    assert!(s.editor.plan.is_null());
    assert_eq!(checks(&s), sent + 1, "the preview runs again");
    assert_eq!(s.plans.answers.len(), 3);
}

/// An entry that names one card is measured on that card alone, so a pack that needs two looked too large for the machine.
#[test]
fn a_pack_too_large_for_the_card_its_entry_names_is_measured_across_the_cards() {
    let plan = |verdict: &str, cards: usize| json!({"memory":{"verdict":verdict,"cards":vec![json!({}); cards]}});
    let state = |gpus: usize, entry: &str| {
        let mut s = State::default();
        s.page = Page::Models;
        s.hardware = json!({"gpus":vec![json!({}); gpus]});
        s.models = json!({"configured":{},"local":[{"model":"m","path":"/m","file":"m.basalt"}],
            "catalog":{"models":[{"id":"m"}]}});
        s.config = json!({"text":format!(r#"{{"models":[{entry}]}}"#)});
        (s.plans.inventory_ready, s.plans.config_ready) = (true, true);
        s.plan_models();
        s
    };
    let entry = r#"{"alias":"m","model":"/m","gpu":"0"}"#;
    let mut s = state(2, entry);
    assert_eq!(s.outbox.last().unwrap()["args"][2]["entry"]["gpu"], "0");
    reply_with(&mut s, plan("no", 1));
    assert_eq!(checks(&s), 2);
    assert_eq!(s.outbox.last().unwrap()["args"][2], json!({"model":"m","background":true,"pack":"/m"}));
    assert!(s.plans.answers.is_empty() && s.plans.checking.is_some(), "the row says one thing, once both are in");
    reply_with(&mut s, plan("fits", 2));
    assert_eq!(fits_on_more(&s.plans.answers["m"]), Some(2));
    assert_eq!(s.plans.answers["m"]["memory"]["verdict"], "no", "with its settings it still does not load");
    // the second plan fails, or the pack is too large for both
    for across in [json!({"error":"timed out"}), plan("no", 2)] {
        let mut s = state(2, entry);
        reply_with(&mut s, plan("no", 1));
        reply_with(&mut s, across);
        assert_eq!(fits_on_more(&s.plans.answers["m"]), None);
        assert!(!s.plans.pending);
    }
    // nothing more to ask: it fits, one card is all there is, or the Manager was free to choose
    for (gpus, entry, verdict) in [(2, entry, "fits"), (1, entry, "no"), (2, "", "no")] {
        let mut s = state(gpus, entry);
        reply_with(&mut s, plan(verdict, 1));
        assert_eq!(checks(&s), 1, "{gpus} {verdict}");
        assert!(s.plans.answers.contains_key("m"));
    }
}

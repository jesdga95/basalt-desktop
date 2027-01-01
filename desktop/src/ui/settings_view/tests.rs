use super::super::window_tests::window;
use super::diagnostics::tests::fine;
use super::{Desktop, Page, ServerTab, State, cut};
use gpui::{Bounds, Entity, Focusable, Pixels, px, size};
use gpui::{TestAppContext, VisualTestContext};
use serde_json::json;

#[test]
fn long_paths_keep_the_name_and_the_root() {
    assert_eq!(cut("/a/🍎/世界/model", 11), "/a/🍎...odel");
}
#[gpui::test]
fn config_header_keeps_ask_salty_at_the_right_edge(cx: &mut TestAppContext) {
    for (width, path) in [(1280., "/etc".to_owned()), (960., "/long/path".repeat(12))] {
        let (view, win) = window(cx, Page::Engine);
        win.simulate_resize(size(px(width), px(680.)));
        win.update(|w, app| {
            view.update(app, |ui, cx| {
                ui.s.server = json!({"state":"running"});
                ui.s.frame = json!({"engine":{"model":"demo"}});
                ui.s.config = json!({"text":"{}", "path":format!("{path}/basalt_config.json")});
                ui.s.server_tab = super::ServerTab::Config;
                ui.s.discard_settings_draft();
                ui.sync(w, cx);
            })
        });
        win.run_until_parked();
        let path = win.debug_bounds("settings-file-path").unwrap();
        let copy = win.debug_bounds("settings-copy").unwrap();
        let ask = win.debug_bounds("settings-salty").unwrap();
        assert_eq!(copy.left() - path.right(), px(10.));
        assert!(copy.right() < ask.left());
        assert_eq!(ask.right(), win.debug_bounds("settings-code").unwrap().right());
        win.simulate_click(ask.center(), Default::default());
        win.run_until_parked();
        win.update(|_, app| {
            let s = &view.read(app).s;
            assert_eq!(s.panel, super::Panel::Salty);
            assert_eq!(s.sending[&(true, s.salty.generation)][0]["files"][0]["name"], "basalt_config.json");
        });
    }
}
#[gpui::test]
fn settings_typing_and_discard_are_local(cx: &mut TestAppContext) {
    let (view, win) = window(cx, Page::Engine);
    win.simulate_resize(size(px(1000.), px(680.)));
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.config = json!({"text":"{}","schema":true,"path":"/test/config.json"});
            ui.s.server_tab = super::ServerTab::Config;
            ui.s.discard_settings_draft();
            ui.s.focus = Some("settings-draft");
            ui.sync(w, cx);
        })
    });
    win.run_until_parked();
    win.simulate_keystrokes("enter tab a");
    win.run_until_parked();
    win.update(|_, app| {
        let ui = view.read(app);
        assert_eq!(ui.s.field("settings-draft"), "\n  a{}");
        assert!(!ui.s.can_save_settings());
        assert!(ui.s.outbox.is_empty());
    });
    let discard = win.debug_bounds("settings-discard").unwrap();
    win.simulate_click(discard.center(), Default::default());
    win.run_until_parked();
    win.update(|_, app| assert_eq!(view.read(app).s.field("settings-draft"), "{}"));
}
const SELECT_ALL: &str = if cfg!(target_os = "macos") { "cmd-a" } else { "ctrl-a" };

fn click(win: &mut VisualTestContext, id: &'static str) {
    let bounds = win.debug_bounds(id).unwrap_or_else(|| panic!("missing {id}"));
    win.simulate_click(bounds.center(), Default::default());
    win.run_until_parked();
}

#[gpui::test]
fn config_fits_the_text_and_keeps_the_draft_across_tabs(cx: &mut TestAppContext) {
    let (view, win) = window(cx, Page::Engine);
    win.simulate_resize(size(px(1280.), px(800.)));
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.config = json!({"text":"{}"});
            ui.sync(w, cx);
        })
    });
    win.run_until_parked();
    click(win, "tab-Config");
    assert_eq!(win.debug_bounds("settings-code").unwrap().size.height, px(51.));
    click(win, "settings-editor");
    win.update(|w, app| assert!(view.read(app).inputs["settings-draft"].read(app).focus_handle(app).is_focused(w)));
    let draft = format!("{{\n{}\n}}", "  // Long config\n".repeat(60));
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.fields.insert("settings-draft", draft.clone());
            ui.sync(w, cx)
        })
    });
    win.run_until_parked();
    assert_eq!(win.debug_bounds("settings-code").unwrap().size.height, px(396.));
    click(win, "tab-Log");
    win.update(|_, app| assert_eq!(view.read(app).s.tab(), ServerTab::Log));
    assert!(win.debug_bounds("engine-log").is_some());
    click(win, "tab-Config");
    win.update(|_, app| assert_eq!(view.read(app).s.field("settings-draft"), draft));
}

#[gpui::test]
fn navigation_uses_the_new_homes_for_settings(cx: &mut TestAppContext) {
    let (view, win) = window(cx, Page::Settings);
    win.simulate_resize(size(px(1280.), px(800.)));
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.cache.insert("/m/v1/share".into(), json!({"share_api":true,"share_port":9090}));
            ui.s.cache.insert("/m/v1/settings".into(), json!({"engine_keep":3}));
            ui.s.config = json!({"text":"{}"});
            ui.sync(w, cx)
        })
    });
    win.run_until_parked();
    assert!(win.debug_bounds("settings-code").is_none());
    click(win, "tab-API access");
    click(win, "settings-port");
    win.simulate_keystrokes(&format!("{SELECT_ALL} 1 enter"));
    win.update(|_, app| {
        let s = &view.read(app).s;
        assert!(s.data("error-settings-port").is_string());
        assert!(s.outbox.is_empty());
    });
    win.simulate_keystrokes("escape");
    win.update(|_, app| assert_eq!(view.read(app).s.field("settings-port"), "9090"));
    click(win, "tab-Connections");
    click(win, "settings-hardware");
    win.update(|_, app| assert_eq!(view.read(app).s.tab(), ServerTab::Hardware));
    click(win, "tab-Versions");
    click(win, "settings-keep");
    win.simulate_keystrokes(&format!("{SELECT_ALL} 4 enter"));
    win.update(|_, app| {
        assert_eq!(view.read(app).s.outbox.last().unwrap()["args"], json!(["PATCH","/m/v1/settings",{"engine_keep":4}]))
    });
    click(win, "tab-Config");
    click(win, "conversation-cache-mib");
    win.simulate_keystrokes(&format!("{SELECT_ALL} 1 2 3 enter"));
    win.update(|_, app| {
        let s = &view.read(app).s;
        assert_eq!(s.draft_cache().unwrap()["engine"]["conversation-cache-mib"], 123);
        assert_eq!(s.outbox.last().unwrap()["args"][1], "/m/v1/config/check");
    });
}
#[gpui::test]
fn storage_opens_the_server_folder_picker(cx: &mut TestAppContext) {
    let (view, win) = window(cx, Page::Models);
    click(win, "tab-Storage");
    click(win, "settings-change");
    win.update(|_, app| assert_eq!(view.read(app).s.modal.as_deref(), Some("server-folder")));
}
#[gpui::test]
fn diagnostics_reads_versions_and_displays_the_report(cx: &mut TestAppContext) {
    let (view, win) = window(cx, Page::Settings);
    // The window fixture drops startup requests. Finish the Connections storage read too.
    win.update(|_, app| {
        view.update(app, |ui, _| {
            ui.s.cache.remove("reading-storage");
        })
    });
    click(win, "tab-Diagnostics");
    win.update(|_, app| {
        let s = &view.read(app).s;
        assert_eq!(s.tab(), ServerTab::Diagnostics);
        for route in ["/m/v1/hello", "/a/v1/hello", "/m/v1/machine", "/m/v1/storage", "/m/v1/engine/doctor"] {
            assert!(s.outbox.iter().any(|v| v["args"][1] == route), "{route}");
        }
    });
}

#[gpui::test]
fn about_opens_remove_basalt_and_storage_does_not_list_it(cx: &mut TestAppContext) {
    let (view, win) = window(cx, Page::Models);
    click(win, "tab-Storage");
    assert!(win.debug_bounds("settings-change").is_some());
    assert!(win.debug_bounds("uninstall-entry").is_none());
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.page = Page::Settings;
            ui.s.server_tab = ServerTab::About;
            ui.sync(w, cx)
        })
    });
    win.run_until_parked();
    let remove = win.debug_bounds("uninstall-entry").unwrap();
    let support = win.debug_bounds("settings-support").unwrap();
    assert!(win.debug_bounds("version-card").unwrap().bottom() <= support.top());
    assert!(support.bottom() <= remove.top());
    click(win, "uninstall-open");
    win.update(|_, app| {
        let s = &view.read(app).s;
        assert_eq!(s.modal.as_deref(), Some("uninstall"));
        assert_eq!(s.uninstall.phase, basalt_desktop::uninstall::Phase::Form);
        assert_eq!(s.outbox.last().unwrap()["channel"], "remove:plan");
    });
}
/// Which of the update check, the restart and the Auto-download switch About shows for `update`. A new window each
/// time: a frame keeps the debug bounds of elements that an earlier frame drew.
fn about_actions(cx: &mut TestAppContext, update: serde_json::Value) -> [bool; 3] {
    let (view, win) = window(cx, Page::Models);
    click(win, "tab-Storage");
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.page = Page::Settings;
            ui.s.server_tab = ServerTab::About;
            ui.s.update = update;
            ui.sync(w, cx)
        })
    });
    win.run_until_parked();
    ["update-check", "update-restart", "update-auto"].map(|id| win.debug_bounds(id).is_some())
}
#[gpui::test]
fn about_offers_one_update_action_per_state(cx: &mut TestAppContext) {
    let mut show = |update| about_actions(cx, update);
    assert_eq!(show(json!({"state":"current"})), [true, false, true]);
    assert_eq!(show(json!({"state":"error","message":"Couldn’t reach the update server"})), [true, false, true]);
    assert_eq!(show(json!({"state":"checking"})), [false, false, true]);
    assert_eq!(show(json!({"state":"downloading","version":"0.1.1","percent":42})), [false, false, true]);
    assert_eq!(show(json!({"state":"ready","version":"0.1.1"})), [false, true, true]);
    assert_eq!(show(json!({"state":"restarting","version":"0.1.1"})), [false, false, true]);
    assert_eq!(show(json!({"state":"unpackaged"})), [false, false, false]);
}

/// The Diagnostics tab of a window this wide, showing `state`.
fn diagnostics(cx: &mut TestAppContext, width: f32, state: State) -> (Entity<Desktop>, &mut VisualTestContext) {
    let (view, win) = window(cx, Page::Settings);
    win.simulate_resize(size(px(width), px(800.)));
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.connected = state.connected;
            ui.s.engine = state.engine;
            ui.s.server = state.server;
            ui.s.models = state.models;
            ui.s.hardware = state.hardware;
            ui.s.cache = state.cache;
            ui.s.server_tab = ServerTab::Diagnostics;
            ui.sync(w, cx)
        })
    });
    win.run_until_parked();
    (view, win)
}

fn bounds(win: &mut VisualTestContext, id: &'static str) -> Bounds<Pixels> {
    win.debug_bounds(id).unwrap_or_else(|| panic!("missing {id}"))
}

const BLOCKS: [&str; 5] =
    ["diagnostic-status", "diagnostic-gpu-0", "diagnostic-gpu-1", "diagnostic-software", "diagnostic-storage"];

fn apart(win: &mut VisualTestContext) {
    let blocks = BLOCKS.map(|id| bounds(win, id));
    for (i, a) in blocks.iter().enumerate() {
        for b in &blocks[i + 1..] {
            assert!(
                a.right() <= b.left() || b.right() <= a.left() || a.bottom() <= b.top() || b.bottom() <= a.top(),
                "{a:?} overlaps {b:?}"
            );
        }
    }
}

#[gpui::test]
fn diagnostics_columns_are_equal_when_wide(cx: &mut TestAppContext) {
    let (_, win) = diagnostics(cx, 1280., fine());
    apart(win);
    let full = bounds(win, "diagnostic-status").size.width;
    for (left, right) in [("diagnostic-gpu-0", "diagnostic-gpu-1"), ("diagnostic-software", "diagnostic-storage")] {
        let (a, b) = (bounds(win, left), bounds(win, right));
        assert_eq!(a.top(), b.top());
        assert_eq!(a.size.width, b.size.width);
        assert_eq!(a.size.width * 2. + px(40.), full);
    }
    assert!(bounds(win, "diagnostic-engine").right() <= bounds(win, "diagnostic-status").right() - px(20.));
    assert!(bounds(win, "copy-report").bottom() < bounds(win, "diagnostic-status").top());
}

#[gpui::test]
fn diagnostics_columns_stack_when_narrow(cx: &mut TestAppContext) {
    let mut state = fine();
    state.connected = false;
    let (_, win) = diagnostics(cx, 960., state);
    apart(win);
    let full = bounds(win, "diagnostic-status");
    for id in BLOCKS {
        assert_eq!(bounds(win, id).size.width, full.size.width, "{id}");
    }
    for id in ["diagnostic-manager", "diagnostic-engine", "diagnostic-fix", "diagnostic-detail"] {
        assert!(bounds(win, id).right() <= full.right(), "{id}");
        assert!(bounds(win, id).bottom() <= full.bottom(), "{id}");
    }
}

#[gpui::test]
fn diagnostics_gives_one_card_the_row_and_wraps_three(cx: &mut TestAppContext) {
    let mut one = fine();
    one.hardware["gpus"].as_array_mut().unwrap().truncate(1);
    let (_, win) = diagnostics(cx, 1280., one);
    assert_eq!(bounds(win, "diagnostic-gpu-0").size.width, bounds(win, "diagnostic-status").size.width);
    assert!(win.debug_bounds("diagnostic-gpu-1").is_none());
    let mut three = fine();
    let cards = three.hardware["gpus"].as_array_mut().unwrap();
    cards.push(cards[0].clone());
    let (_, win) = diagnostics(cx, 1280., three);
    let [a, b, c] = ["diagnostic-gpu-0", "diagnostic-gpu-1", "diagnostic-gpu-2"].map(|id| bounds(win, id));
    assert_eq!(a.top(), b.top());
    assert_eq!((c.left(), c.size.width), (a.left(), a.size.width));
    assert!(c.top() >= a.bottom());
}

#[gpui::test]
fn diagnostics_links_lead_where_they_say(cx: &mut TestAppContext) {
    for (id, tab) in [
        ("diagnostic-hardware", ServerTab::Hardware),
        ("diagnostic-log", ServerTab::Log),
        ("diagnostic-downloads", ServerTab::Downloads),
    ] {
        let (view, win) = diagnostics(cx, 1280., fine());
        click(win, id);
        win.update(|_, app| assert_eq!(view.read(app).s.tab(), tab, "{id}"));
    }
    let mut away = fine();
    away.connected = false;
    let mut failed = fine();
    failed.server = json!({"state":"failed"});
    for (state, tab) in [(away, ServerTab::Connections), (failed, ServerTab::Log)] {
        let (view, win) = diagnostics(cx, 1280., state);
        click(win, "diagnostic-fix");
        win.update(|_, app| assert_eq!(view.read(app).s.tab(), tab));
    }
    let mut checks = fine();
    checks.cache.insert("/m/v1/engine/doctor".into(), json!({"lines":[{"level":"warn","what":"driver"}]}));
    let (view, win) = diagnostics(cx, 1280., checks);
    click(win, "diagnostic-fix");
    win.update(|_, app| assert_eq!(view.read(app).s.modal.as_deref(), Some("engine-checks")));
    assert!(win.debug_bounds("checks-dialog").is_some());
}

#[gpui::test]
fn diagnostics_copies_the_report(cx: &mut TestAppContext) {
    let (_, win) = diagnostics(cx, 1280., fine());
    assert!(win.debug_bounds("diagnostic-fix").is_none());
    click(win, "copy-report");
    let copied = win.read_from_clipboard().and_then(|v| v.text()).unwrap();
    assert!(copied.contains("System memory  121 GB\n"), "{copied}");
    assert!(!copied.contains("RTX"), "{copied}");
}

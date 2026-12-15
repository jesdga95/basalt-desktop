use super::super::{parity_scenes, window_tests::window};
use super::{Page, State, V, cut, number};
use gpui::{Focusable, point, px, size};
use gpui::{TestAppContext, VisualTestContext};
use serde_json::json;
#[test]
fn long_paths_keep_the_name_and_the_root() {
    assert_eq!(cut("/a/🍎/世界/model", 11), "/a/🍎...odel");
}
#[gpui::test]
fn config_header_keeps_ask_salty_at_the_right_edge(cx: &mut TestAppContext) {
    for (width, path) in [(1280., "/etc".to_owned()), (960., "/long/path".repeat(12))] {
        let (view, win) = window(cx, Page::Settings);
        win.simulate_resize(size(px(width), px(680.)));
        win.update(|w, app| {
            view.update(app, |ui, cx| {
                ui.s.server = json!({"state":"running"});
                ui.s.frame = json!({"engine":{"model":"demo"}});
                ui.s.config = json!({"text":"{}", "path":format!("{path}/basalt_config.json")});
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
            assert_eq!(s.salty.queued.as_ref().unwrap()["files"][0]["name"], "basalt_config.json");
        });
    }
}
#[gpui::test]
fn settings_typing_and_discard_are_local(cx: &mut TestAppContext) {
    let (view, win) = window(cx, Page::Settings);
    win.simulate_resize(size(px(1000.), px(680.)));
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.config = json!({"text":"{}","schema":true,"path":"/test/config.json"});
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
#[gpui::test]
#[ignore = "Requires a recorded visual baseline. Run tools/visual/capture.py"]
fn replay_settings(cx: &mut TestAppContext) {
    let (dir, sizes, f) = parity_scenes::replay();
    for (width, height) in sizes {
        let (view, win) = window(cx, Page::Chat);
        win.simulate_resize(size(px(width as f32), px(height as f32)));
        for scene in ["settings-main", "settings-empty", "settings-cache", "settings-api", "settings-support"] {
            let reference: V = parity_scenes::measurement(&dir, width, scene);
            let load = |win: &mut VisualTestContext| {
                win.update(|w, app| {
                    view.update(app, |ui, cx| {
                        ui.s = State::default();
                        parity_scenes::load(&mut ui.s, &f, scene);
                        let offset = number(&f["pages"][scene]["scroll"]);
                        ui.settings_scroll.set_offset(point(px(0.), px(-offset as f32)));
                        ui.sync(w, cx);
                    })
                });
                win.run_until_parked();
            };
            let click = |win: &mut VisualTestContext, key: &str| {
                let r = &reference["anchors"][key];
                let center = |i: usize| px((number(&r[i]) + number(&r[i + 2]) / 2.) as f32);
                assert!(center(0) > px(0.) && center(1) < px(height as f32));
                // Headless test fonts wrap the final support paragraph differently, shifting the scroll limit.
                // Use the card as a local origin only at the bottom of the page.
                let dy = if scene == "settings-support" {
                    win.debug_bounds("settings-support").unwrap().top()
                        - px(number(&reference["anchors"]["settings-support"][1]) as f32)
                } else {
                    px(0.)
                };
                win.simulate_click(point(center(0), center(1) + dy), Default::default());
                win.run_until_parked();
            };
            load(win);
            if scene == "settings-cache" {
                click(win, "conversation-cache-mib");
                win.simulate_keystrokes("cmd-a 1 2 3 enter");
                win.update(|_, app| {
                    let s = &view.read(app).s;
                    assert_eq!(s.draft_cache().unwrap()["engine"]["conversation-cache-mib"], 123);
                    assert_eq!(s.outbox.last().unwrap()["args"][1], "/m/v1/config/check");
                });
                load(win);
                click(win, "settings-clear");
                win.update(|_, app| assert_eq!(view.read(app).s.modal.as_deref(), Some("clear-cache")));
                win.simulate_keystrokes("escape");
                win.update(|_, app| assert!(view.read(app).s.outbox.is_empty()));
                continue;
            }
            if scene == "settings-api" {
                click(win, "settings-port");
                win.simulate_keystrokes("cmd-a 1 enter");
                win.update(|_, app| {
                    let s = &view.read(app).s;
                    assert!(s.outbox.is_empty());
                    assert!(s.data("error-settings-port").is_string());
                });
                win.simulate_keystrokes("escape");
                win.update(|_, app| assert_eq!(view.read(app).s.field("settings-port"), "9090"));
                continue;
            }
            if scene == "settings-support" {
                click(win, "settings-keep");
                win.simulate_keystrokes("cmd-a 4 enter");
                win.update(|_, app| {
                    assert_eq!(
                        view.read(app).s.outbox.last().unwrap()["args"],
                        json!(["PATCH","/m/v1/settings",{"engine_keep":4}])
                    )
                });
                continue;
            }
            click(win, "settings-save");
            win.update(|_, app| assert!(view.read(app).s.outbox.is_empty()));
            click(win, "settings-editor");
            win.update(|w, app| {
                assert!(view.read(app).inputs["settings-draft"].read(app).focus_handle(app).is_focused(w))
            });
            click(win, "settings-change");
            win.update(|_, app| assert_eq!(view.read(app).s.modal.as_deref(), Some("server-folder")));
            load(win);
            if height >= 800 && scene == "settings-main" {
                click(win, "settings-version");
                win.update(|_, app| {
                    assert_eq!(view.read(app).s.outbox.last().unwrap()["args"][1], "/m/v1/config/history/earlier")
                });
                load(win);
            }
            click(win, "settings-check");
            win.update(|_, app| {
                let s = &view.read(app).s;
                assert_eq!(s.page, Page::Engine);
                assert_eq!(s.data("show-versions"), true);
            });
        }
    }
}

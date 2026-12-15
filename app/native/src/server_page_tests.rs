use super::{Page, State, V, json, parity_scenes, window_tests::window};
use gpui::{TestAppContext, VisualTestContext, point, px, size};

#[gpui::test]
#[ignore = "Requires measured Electron controls from the visual comparison runner"]
fn replay_server_pages(cx: &mut TestAppContext) {
    let dir = std::path::PathBuf::from(std::env::var_os("PARITY_DIR").unwrap());
    let sizes: Vec<(u32, u32)> = serde_json::from_str(&std::env::var("PARITY_SIZES").unwrap()).unwrap();
    let fixture = parity_scenes::fixture(&dir);
    for (width, height) in sizes {
        let (view, win) = window(cx, Page::Chat);
        win.simulate_resize(size(px(width as f32), px(height as f32)));
        let load = |win: &mut VisualTestContext, scene: &str| {
            win.update(|w, app| {
                view.update(app, |ui, cx| {
                    ui.s = State::default();
                    parity_scenes::load(&mut ui.s, &fixture, scene);
                    ui.sync(w, cx);
                })
            });
            win.run_until_parked();
        };
        let click = |win: &mut VisualTestContext, scene: &str, name: &str| {
            let path = dir.join(format!("{width}-{scene}-electron.json"));
            let reference: V = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
            let r = &reference["anchors"][name];
            let at = |i: usize| px((r[i].as_f64().unwrap() + r[i + 2].as_f64().unwrap() / 2.) as f32);
            assert!(at(1) < px(height as f32), "{width} {name} is off screen");
            // The test font can wrap the retention policy onto a second line.
            // Replay relative to the list. The real-window audit checks its absolute position.
            let dy = if scene == "engine-versions" {
                win.debug_bounds("engine-versions").unwrap().top()
                    - px(reference["anchors"]["engine-versions"][1].as_f64().unwrap() as f32)
            } else {
                px(0.)
            };
            win.simulate_click(point(at(0), at(1) + dy), Default::default());
            win.run_until_parked();
        };
        let expect_modal = |win: &mut VisualTestContext, name: &str, modal: Option<&str>| {
            win.update(|_, app| assert_eq!(view.read(app).s.modal.as_deref(), modal, "{width} {name}"));
        };
        for (scene, name, dialog) in [
            ("engine-starting", "engine-cancel", "engine-confirm"),
            ("engine-versions", "engine-switch-2", "switch"),
            ("models-catalog", "model-fit-0", "model-fit"),
            ("models-catalog", "model-gear-0", "model-settings"),
            ("models-catalog", "model-bench-0", "bench-check"),
            ("models-catalog", "add-file", "server-pack"),
            ("models-transfer", "model-cancel-2", "cancel-pack"),
        ] {
            load(win, scene);
            click(win, scene, name);
            expect_modal(win, name, Some(dialog));
            win.simulate_keystrokes("escape");
            expect_modal(win, name, None);
            if scene.starts_with("engine-") || scene == "models-transfer" {
                win.update(|_, app| assert!(view.read(app).s.outbox.is_empty(), "{width} {name}"));
            }
        }
        for (scene, name, page) in
            [("engine-empty", "engine-models", Page::Models), ("engine-stopped", "engine-config", Page::Settings)]
        {
            load(win, scene);
            click(win, scene, name);
            win.update(|_, app| assert_eq!(view.read(app).s.page, page, "{width} {name}"));
        }
        for (scene, name, method, path) in [
            ("engine-stopped", "engine-start", "POST", "/m/v1/server/start"),
            ("engine-idle", "engine-load", "POST", "/m/v1/server/load"),
            ("engine-versions", "engine-previous", "POST", "/m/v1/engine/previous"),
            ("engine-versions", "engine-switch-1", "GET", "/m/v1/engine/fit?tag=v0.7.2"),
            ("models-transfer", "model-pause-2", "DELETE", "/m/v1/models/download/Mistral-24B.basalt"),
        ] {
            load(win, scene);
            click(win, scene, name);
            expect_modal(win, name, None);
            win.update(|_, app| {
                let s = &view.read(app).s;
                let calls: Vec<_> = s.outbox.iter().map(|q| json!([q["args"][0], q["args"][1]])).collect();
                assert_eq!(calls, [json!([method, path])], "{width} {name}");
            });
        }
        load(win, "engine-stopped");
        for expanded in [true, false] {
            click(win, "engine-stopped", "engine-version-toggle");
            win.update(|_, app| assert_eq!(view.read(app).s.data("show-versions"), expanded));
        }
        load(win, "models-legacy");
        click(win, "models-legacy", "model-fit-0");
        expect_modal(win, "legacy fit", None);
        load(win, "models-catalog");
        click(win, "models-catalog", "models-input");
        for (text, expected) in [("gemma", "gemma"), ("zzz", "gemmazzz")] {
            win.simulate_input(text);
            win.run_until_parked();
            win.update(|_, app| assert_eq!(view.read(app).s.field("search"), expected));
            assert_eq!(win.debug_bounds("models-empty").is_some(), expected == "gemmazzz");
        }
    }
}

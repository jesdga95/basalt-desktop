use super::{Page, State, V, json, parity_scenes, window_tests::window};
use gpui::{TestAppContext, VisualTestContext, point, px, size};

#[gpui::test]
#[ignore = "Requires a recorded visual baseline. Run tools/visual/capture.py"]
fn replay_server_pages(cx: &mut TestAppContext) {
    let (dir, sizes, fixture) = parity_scenes::replay();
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
        let click = |win: &mut VisualTestContext, scene: &str, name: &'static str| {
            if scene.starts_with("engine-") || scene.starts_with("models-") {
                let selector = match name {
                    "model-gear-0" => "gear-0",
                    "model-bench-0" => "bench-1",
                    "model-cancel-2" => "cancel-2",
                    "model-pause-2" => "pause-2",
                    _ => name,
                };
                let bounds = win.debug_bounds(selector).unwrap_or_else(|| panic!("{scene}: {selector}"));
                win.simulate_click(bounds.center(), Default::default());
                win.run_until_parked();
                return;
            }
            let reference: V = parity_scenes::measurement(&dir, width, scene);
            let r = &reference["anchors"][name];
            let at = |i: usize| px((r[i].as_f64().unwrap() + r[i + 2].as_f64().unwrap() / 2.) as f32);
            assert!(at(1) < px(height as f32), "{width} {name} is off screen");
            let dy = if scene == "agent-dialog" {
                // Each hint can wrap independently in the test font. Keep the
                // measured x and replay at the row's actual vertical offset.
                win.debug_bounds(name).unwrap().top() - px(r[1].as_f64().unwrap() as f32)
            } else {
                px(0.)
            };
            win.simulate_click(point(at(0), at(1) + dy), Default::default());
            win.run_until_parked();
        };
        let expect_modal = |win: &mut VisualTestContext, name: &str, modal: Option<&str>| {
            win.update(|_, app| assert_eq!(view.read(app).s.modal.as_deref(), modal, "{width} {name}"));
        };
        load(win, "engine-versions");
        let refresh = win.debug_bounds("engine-refresh-versions").expect("refresh").center();
        win.simulate_click(refresh, Default::default());
        win.run_until_parked();
        win.update(|_, app| {
            let s = &view.read(app).s;
            assert_eq!(s.outbox.last().unwrap()["args"], json!(["GET", "/m/v1/engine/releases?refresh=true"]));
            assert_eq!(s.data("versions-loading"), true);
        });
        load(win, "switch-dialog");
        click(win, "switch-dialog", "switch-cancel");
        expect_modal(win, "cancel switch", None);
        win.update(|_, app| assert!(view.read(app).s.outbox.is_empty()));
        load(win, "model-dialog-4");
        let frame = win.debug_bounds("ms-dialog").unwrap();
        assert!(frame.top() >= px(height as f32 * 0.05 - 1.));
        let bottom = frame.bottom() - win.debug_bounds("ms-save").unwrap().bottom();
        assert!((bottom - px(24.)).abs() <= px(0.5), "Save inset {bottom:?}");
        click(win, "model-dialog-4", "ms-gpu");
        win.update(|_, app| assert_eq!(view.read(app).s.data("field-menu"), "gpu"));
        let choice = win.debug_bounds("ms-gpu-choice-2").expect("third card").center();
        win.simulate_click(choice, Default::default());
        win.run_until_parked();
        win.update(|_, app| {
            let s = &view.read(app).s;
            assert_eq!(s.data("field-menu"), "gpu");
            assert_eq!(s.selected_cards(), ["0", "1", "3"]);
            assert_eq!(s.outbox.last().unwrap()["args"][1], "/m/v1/models/fit");
        });
        win.simulate_keystrokes("escape");
        expect_modal(win, "close cards menu", Some("model-settings"));
        win.simulate_keystrokes("escape");
        expect_modal(win, "close settings", None);
        load(win, "model-dialog-update");
        click(win, "model-dialog-update", "ms-update");
        win.update(|_, app| {
            let s = &view.read(app).s;
            assert_eq!(s.page, Page::Engine);
            assert_eq!(s.tab(), super::ServerTab::Versions);
        });
        load(win, "agent-dialog");
        click(win, "agent-dialog", "agent-timeout");
        win.update(|_, app| assert_eq!(view.read(app).s.data("field-menu"), "command_timeout_s"));
        win.simulate_keystrokes("escape");
        expect_modal(win, "close agent dropdown", Some("agent-settings"));
        click(win, "agent-dialog", "agent-output");
        let choice = win.debug_bounds("agent-output-choice-2").expect("64 KB").center();
        win.simulate_click(choice, Default::default());
        win.run_until_parked();
        win.update(|_, app| {
            let s = &view.read(app).s;
            assert!(s.data("field-menu").is_null());
            assert_eq!(s.outbox.last().unwrap()["args"], json!(["PATCH","/a/v1/settings",{"command_output_kb":64}]));
        });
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
        for (scene, target) in
            [("bench-confirm", "bench-confirm"), ("bench-confirm", "bench-cancel"), ("bench-running", "bench-cancel")]
        {
            load(win, scene);
            click(win, scene, target);
            let run = target == "bench-confirm";
            expect_modal(win, target, run.then_some("bench-check"));
            win.update(|_, app| {
                let state = &view.read(app).s;
                let plans = state.outbox.iter().filter(|p| p["channel"] == "benchmark:plan").count();
                assert_eq!(plans, usize::from(run), "{scene} {target}");
                assert!(!state.outbox.iter().any(|p| p["channel"] == "benchmark:step"));
            });
        }
        for (scene, name, page) in
            [("engine-empty", "engine-models", Page::Models), ("engine-stopped", "tab-Config", Page::Engine)]
        {
            load(win, scene);
            click(win, scene, name);
            win.update(|_, app| assert_eq!(view.read(app).s.page, page, "{width} {name}"));
        }
        for (scene, name, method, path) in [
            ("engine-stopped", "engine-start", "POST", "/m/v1/server/start"),
            ("engine-idle", "engine-load", "POST", "/m/v1/server/load"),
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
        for tab in ["tab-Versions", "tab-Overview"] {
            click(win, "engine-stopped", tab);
            win.update(|_, app| assert_eq!(view.read(app).s.tab().title(), &tab[4..]));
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

#[gpui::test]
fn log_footer_stays_at_the_bottom_when_salty_toggles(cx: &mut TestAppContext) {
    let (view, win) = window(cx, Page::Engine);
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.server_tab = super::ServerTab::Log;
            ui.s.logs = (0..17).map(|i| json!({"source":"engine","text":format!("Line {i}")})).collect();
            ui.sync(w, cx);
        })
    });
    for (width, height) in [(1280., 800.), (1000., 680.), (1280., 1200.)] {
        win.simulate_resize(size(px(width), px(height)));
        win.run_until_parked();
        let initial = win.debug_bounds("log-footer").unwrap();
        for open in [true, false] {
            let salty = win.debug_bounds("Salty").unwrap();
            win.simulate_click(salty.center(), Default::default());
            win.run_until_parked();
            let footer = win.debug_bounds("log-footer").unwrap();
            let log = win.debug_bounds("engine-log").unwrap();
            let jump = win.debug_bounds("log-tail").unwrap();
            assert_eq!(footer.size.width < initial.size.width, open);
            assert!((footer.bottom() - initial.bottom()).abs() <= px(1.), "{width} × {height}, Salty open = {open}");
            assert!((height - f32::from(footer.bottom()) - 34.).abs() <= 1., "{footer:?}");
            assert!((log.bottom() + px(16.) - footer.top()).abs() <= px(1.));
            assert!((jump.right() - footer.right()).abs() <= px(1.));
        }
    }
}

#[gpui::test]
fn wheel_over_log_does_not_move_the_engine_page(cx: &mut TestAppContext) {
    use gpui::{ScrollDelta, ScrollEvent};
    let (view, win) = window(cx, Page::Engine);
    win.simulate_resize(size(px(970.), px(480.)));
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.engine = json!({"active":"v0.7.3","installed":[]});
            ui.s.server_tab = super::ServerTab::Log;
            ui.s.cache
                .insert("/m/v1/engine/releases".into(), json!([{"tag":"v0.7.3"},{"tag":"v0.7.2"},{"tag":"v0.7.1"}]));
            ui.s.logs = (0..100).map(|i| json!({"text": format!("Line {i} {}", "x".repeat(180))})).collect();
            ui.sync(w, cx);
        })
    });
    win.run_until_parked();
    let wheel = |win: &mut VisualTestContext, x, y, dx, dy| {
        let position = point(px(x), px(y));
        win.simulate_mouse_move(position, None, Default::default());
        win.simulate_event(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(dx), px(dy))),
            ..Default::default()
        });
        win.run_until_parked();
    };
    let start = win.debug_bounds("engine-log").unwrap().top();
    wheel(win, 500., 150., 0., -10000.);
    let log = win.debug_bounds("engine-log").unwrap();
    assert!(log.top() < start, "{log:?} initial {start:?}");
    let y = f32::from(log.center().y);
    assert!((100.0..680.0).contains(&y), "{log:?}");
    for (dx, dy) in [(0., -80.), (0., 40.), (-60., 0.), (0., -9999.), (0., 9999.), (0., 50.)] {
        wheel(win, 500., y, dx, dy);
        assert_eq!(win.debug_bounds("engine-log").unwrap(), log);
        win.update(|_, app| {
            let handle = &view.read(app).engine_log;
            if dy == -80. {
                assert_eq!(handle.offset().y, px(-80.));
            }
            if dy == 40. {
                assert_eq!(handle.offset().y, px(-40.));
            }
            if dx < 0. {
                assert_eq!(handle.offset(), point(px(-60.), px(-40.)), "long lines are reached sideways");
            }
        });
    }
    wheel(win, 500., 150., 0., 80.);
    assert!(win.debug_bounds("engine-log").unwrap().top() > log.top());
}

#[gpui::test]
fn version_rows_and_hexagons_share_the_switch_confirmation(cx: &mut TestAppContext) {
    let (view, win) = window(cx, Page::Engine);
    win.simulate_resize(size(px(1280.), px(800.)));
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.engine = json!({"active":"v0.8.0","installed":[{"tag":"v0.8.0","verified":true}]});
            ui.s.server_tab = super::ServerTab::Versions;
            ui.s.cache.insert(
                "/m/v1/engine/releases".into(),
                json!([
                    {"tag":"v0.8.0"}, {"tag":"v0.7.3","unverified":true,"pick":{"size":1024}},
                    {"tag":"v0.7.2","problems":["No build for this platform"]}
                ]),
            );
            ui.sync(w, cx)
        })
    });
    win.run_until_parked();
    let click = |win: &mut VisualTestContext, name: &'static str| {
        let bounds = win.debug_bounds(name).expect(name);
        win.simulate_click(bounds.center(), Default::default());
        win.run_until_parked();
    };
    for id in ["engine-version-0", "engine-version-2"] {
        click(win, id);
        win.update(|_, app| assert!(view.read(app).s.modal.is_none()));
    }
    let hex = win.debug_bounds("engine-switch-1").unwrap();
    assert_eq!(hex.size, size(px(36.), px(32.)));
    assert_eq!(hex.right(), win.debug_bounds("engine-version-1").unwrap().right() - px(14.));
    for id in ["engine-version-1", "engine-switch-1"] {
        click(win, id);
        win.update(|_, app| {
            let s = &view.read(app).s;
            assert_eq!(s.modal.as_deref(), Some("switch"));
            assert_eq!(s.data("switch-tag"), "v0.7.3");
            assert!(s.outbox.is_empty());
        });
        win.simulate_keystrokes("escape");
    }
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.engine["switching"] = json!(true);
            ui.sync(w, cx);
        })
    });
    win.run_until_parked();
    click(win, "engine-version-1");
    win.update(|_, app| {
        let s = &view.read(app).s;
        assert!(s.modal.is_none());
        assert!(s.outbox.is_empty());
    });
}
#[gpui::test]
fn engine_download_adds_only_the_track_and_gap_above_the_row_divider(cx: &mut TestAppContext) {
    let (view, win) = window(cx, Page::Engine);
    for (width, height) in [(1000., 680.), (1280., 800.)] {
        win.simulate_resize(size(px(width), px(height)));
        let render = |win: &mut VisualTestContext, step: &str| {
            win.update(|w, app| {
                view.update(app, |ui, cx| {
                    ui.s.server_tab = super::ServerTab::Versions;
                    ui.s.engine = json!({"active":"v0.8.0","installed":[{"tag":"v0.8.0"}]});
                    ui.s.cache.insert(
                        "/m/v1/engine/releases".into(),
                        json!([
                            {"tag":"v0.6.1","unverified":true,"pick":{"size":100}},
                            {"tag":"v0.6.0","pick":{"size":100}}
                        ]),
                    );
                    ui.s.receive(json!({"event":"stream:message","data":{
                        "type":"job","id":"engine-v0.6.1","state":"running","step":step,"total":100,"done":42
                    }}));
                    ui.sync(w, cx);
                })
            });
            win.run_until_parked();
            win.debug_bounds("engine-version-1").unwrap()
        };
        let normal = render(win, "check");
        let active = render(win, "download");
        let track = win.debug_bounds("engine-progress").unwrap();
        let fill = win.debug_bounds("engine-progress-fill").unwrap();
        let next = win.debug_bounds("engine-version-2").unwrap();
        assert_eq!(active.top(), normal.top());
        assert!((active.size.height - normal.size.height - track.size.height - px(10.)).abs() <= px(1.));
        assert!((active.bottom() - track.bottom() - px(13.)).abs() <= px(1.));
        assert_eq!(track.left() - active.left(), px(14.));
        assert_eq!(active.right() - track.right(), px(14.));
        assert!((fill.size.width - track.size.width * 0.42).abs() <= px(1.));
        assert!(track.bottom() < active.bottom() && active.bottom() <= next.top());
        assert_eq!(render(win, "unpack"), normal);
        assert!(win.debug_bounds("engine-progress").is_none());
    }
}

#[gpui::test]
fn engine_core_stays_in_the_header_and_drives_the_same_tab(cx: &mut TestAppContext) {
    use super::ServerTab;
    let (view, win) = window(cx, Page::Engine);
    for width in [1000., 1280.] {
        win.simulate_resize(size(px(width), px(720.)));
        for &tab in ServerTab::for_page(Page::Engine) {
            win.update(|w, app| {
                view.update(app, |ui, cx| {
                    ui.s.server_tab = tab;
                    ui.s.server = json!({"state":"stopped"});
                    ui.s.config = json!({"text":r#"{"models":[{"model":"demo.basalt"}]}"#});
                    ui.s.outbox.clear();
                    ui.sync(w, cx);
                })
            });
            win.run_until_parked();
            let core = win.debug_bounds("engine-core").unwrap();
            assert_eq!(core.size, size(px(44.), px(44.)));
            assert!(core.left() >= win.debug_bounds("page-title").unwrap().right());
            assert!(core.bottom() < win.debug_bounds("tab-Overview").unwrap().top());
            win.simulate_click(core.center(), Default::default());
            win.run_until_parked();
            win.simulate_click(core.center(), Default::default());
            win.run_until_parked();
            win.update(|w, app| {
                view.update(app, |ui, cx| {
                    assert_eq!(ui.s.tab(), tab);
                    assert_eq!(ui.s.outbox.len(), 1);
                    assert_eq!(ui.s.outbox[0]["args"], json!(["POST", "/m/v1/server/start"]));
                    let id = ui.s.outbox[0]["id"].clone();
                    ui.s.receive(json!({"id":id,"reply":{"ok":true,"value":{"state":"running"}}}));
                    ui.sync(w, cx);
                })
            });
            win.run_until_parked();
            assert_eq!(win.debug_bounds("engine-core"), Some(core));
            win.simulate_click(core.center(), Default::default());
            win.run_until_parked();
            win.update(|_, app| {
                let s = &view.read(app).s;
                assert_eq!(s.modal.as_deref(), Some("engine-confirm"));
                assert_eq!(s.data("engine-confirm")["op"], "stop");
                assert_eq!(s.tab(), tab);
            });
            win.simulate_keystrokes("escape");
        }
    }
}

#[gpui::test]
fn the_model_a_start_brings_up_is_named_beside_the_state_and_gives_way_to_the_mark(cx: &mut TestAppContext) {
    let (view, win) = window(cx, Page::Engine);
    for width in [700., 1000., 1280.] {
        win.simulate_resize(size(px(width), px(720.)));
        let mut tops = vec![];
        for name in ["Demo", &"Very-Long-Model-Name-".repeat(8)] {
            win.update(|w, app| {
                view.update(app, |ui, cx| {
                    ui.s.server = json!({"state":"stopped"});
                    ui.s.engine = json!({"active":"v0.7.3"});
                    ui.s.config =
                        json!({"text":format!(r#"{{"models":[{{"alias":"a","model":"/m/{name}.basalt"}}]}}"#)});
                    ui.sync(w, cx);
                })
            });
            win.run_until_parked();
            let note = win.debug_bounds("engine-starts-with").unwrap();
            assert!(note.right() <= win.debug_bounds("page-sub").unwrap().right(), "{width} {name}");
            assert!(note.right() < win.debug_bounds("engine-actions").unwrap().left(), "{width} {name}");
            let version = win.debug_bounds("active-version").unwrap();
            assert!(version.left() >= note.right() && version.top() == note.top(), "{width} {name}");
            assert!(version.right() <= win.debug_bounds("page-sub").unwrap().right(), "{width} {name}");
            tops.push(win.debug_bounds("tab-Overview").unwrap().top());
        }
        assert_eq!(tops[0], tops[1], "{width}: a long name does not push the tabs down");
    }
}

#[gpui::test]
fn engine_model_menu_targets_the_selected_model(cx: &mut TestAppContext) {
    let (view, win) = window(cx, Page::Engine);
    win.simulate_resize(size(px(1000.), px(680.)));
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.server = json!({"state":"running"});
            ui.s.frame = json!({"models":[
                {"id":"first","status":{"value":"loaded"}},
                {"id":"second","status":{"value":"loaded"}}
            ]});
            ui.sync(w, cx)
        })
    });
    win.run_until_parked();
    for id in ["engine-model-toggle", "engine-unload-1", "operation-accept"] {
        let pos = win.debug_bounds(id).unwrap_or_else(|| panic!("missing {id}")).center();
        win.simulate_click(pos, Default::default());
        win.run_until_parked();
    }
    win.update(|_, app| {
        let s = &view.read(app).s;
        assert!(s.modal.is_none());
        assert_eq!(s.outbox.len(), 1);
        assert_eq!(s.outbox[0]["args"], json!(["POST","/v1/unload",{"model":"second"}]));
    });
}

/// Many models, and the one that failed is the first of the config: the loaded one is still what the menu opens on.
#[gpui::test]
fn the_engine_model_menu_opens_with_the_loaded_model_first_and_keeps_its_rows(cx: &mut TestAppContext) {
    let (view, win) = window(cx, Page::Engine);
    win.simulate_resize(size(px(1000.), px(680.)));
    let report = |win: &mut gpui::VisualTestContext, states: [&str; 3]| {
        win.update(|w, app| {
            view.update(app, |ui, cx| {
                ui.s.server = json!({"state":"running"});
                let models = ["first", "second", "third"].iter().zip(states);
                let models: Vec<_> = models.map(|(id, state)| json!({"id":id,"status":{"value":state}})).collect();
                ui.s.frame = json!({"models":models});
                ui.sync(w, cx)
            })
        });
        win.run_until_parked();
    };
    let copied = |win: &mut gpui::VisualTestContext, row: &'static str| {
        let at = win.debug_bounds(row).expect("a row of the menu").center();
        win.simulate_click(at, Default::default());
        win.run_until_parked();
        win.update(|_, app| app.read_from_clipboard().unwrap().text().unwrap())
    };
    report(win, ["failed", "unloaded", "loaded"]);
    let toggle = win.debug_bounds("engine-model-toggle").expect("missing engine-model-toggle").center();
    win.simulate_click(toggle, Default::default());
    win.run_until_parked();
    assert_eq!(copied(win, "engine-copy-0"), "third");
    assert_eq!(copied(win, "engine-copy-1"), "first", "then the engine's own order");
    // another model is loaded while the menu is open: the rows stay where they are read
    report(win, ["loaded", "unloaded", "unloaded"]);
    assert_eq!(copied(win, "engine-copy-0"), "third");
}

#[gpui::test]
fn engine_model_menu_copies_model_name_without_closing(cx: &mut TestAppContext) {
    let (view, win) = window(cx, Page::Engine);
    win.simulate_resize(size(px(1000.), px(680.)));
    let long_id = "very-long-model-identifier-that-truncates-inside-the-menu";
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.server = json!({"state":"running"});
            ui.s.frame = json!({"models":[
                {"id":long_id,"status":{"value":"loaded"}},
                {"id":"second","status":{"value":"loaded"},"asleep":true}
            ]});
            ui.sync(w, cx)
        })
    });
    win.run_until_parked();
    let toggle = win.debug_bounds("engine-model-toggle").expect("missing engine-model-toggle").center();
    win.simulate_click(toggle, Default::default());
    win.run_until_parked();

    let copy0 = win.debug_bounds("engine-copy-0").expect("missing engine-copy-0");
    let sleep0 = win.debug_bounds("engine-sleep").expect("missing engine-sleep");
    assert!(copy0.right() <= sleep0.left(), "copy0 {copy0:?} overlaps sleep0 {sleep0:?}");

    let copy1 = win.debug_bounds("engine-copy-1").expect("missing engine-copy-1").center();
    win.simulate_click(copy1, Default::default());
    win.run_until_parked();
    win.update(|_, app| {
        assert_eq!(app.read_from_clipboard().unwrap().text().unwrap(), "second");
        let s = &view.read(app).s;
        assert_eq!(s.modal.as_deref(), Some("engine-model-menu"));
        assert!(s.outbox.is_empty());
        assert_eq!(app.global::<super::engine_view::ModelCopied>().id.as_deref(), Some("second"));
    });
    assert!(win.debug_bounds("engine-copied-1").is_some());
    assert!(win.debug_bounds("engine-copied-0").is_none());

    win.background_executor.advance_clock(std::time::Duration::from_millis(1000));
    win.run_until_parked();
    win.simulate_click(copy0.center(), Default::default());
    win.run_until_parked();
    win.update(|_, app| {
        assert_eq!(app.read_from_clipboard().unwrap().text().unwrap(), long_id);
        let s = &view.read(app).s;
        assert_eq!(s.modal.as_deref(), Some("engine-model-menu"));
        assert!(s.outbox.is_empty());
        assert_eq!(app.global::<super::engine_view::ModelCopied>().id.as_deref(), Some(long_id));
    });
    let copied0 = win.debug_bounds("engine-copied-0").expect("missing engine-copied-0");
    let copy0_after = win.debug_bounds("engine-copy-0").expect("missing engine-copy-0");
    let sleep0_after = win.debug_bounds("engine-sleep").expect("missing engine-sleep");
    assert!(copied0.right() <= copy0_after.right());
    assert_eq!(copy0_after.size.height, copy0.size.height);
    assert!(copy0_after.right() <= sleep0_after.left());

    win.background_executor.advance_clock(std::time::Duration::from_millis(1000));
    win.run_until_parked();
    win.update(|_, app| {
        assert_eq!(app.global::<super::engine_view::ModelCopied>().id.as_deref(), Some(long_id));
    });

    win.background_executor.advance_clock(std::time::Duration::from_millis(501));
    win.run_until_parked();
    win.update(|_, app| {
        assert!(app.global::<super::engine_view::ModelCopied>().id.is_none());
    });
}

#[gpui::test]
fn engine_confirmations_and_scrollable_checks_have_fixed_actions(cx: &mut TestAppContext) {
    let (view, win) = window(cx, Page::Engine);
    win.simulate_resize(size(px(1000.), px(680.)));
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.server = json!({"state":"running"});
            ui.s.frame = json!({
            "engine":{"model":"test"},
            "slots":[{"id":0,"state":"prefill"}],
            "requests":[{"path":"/v1/chat/completions","output_tokens":300}]
            });
            ui.s.hardware = json!({"gpus":[{"name":"Test card","index":3,"vram_mib":4096,"used_mib":1024}]});
            ui.s.cache
                .insert("/m/v1/engine/doctor".into(), json!({"lines":vec![json!({"level":"ok","label":"Check"});20]}));
            ui.sync(w, cx)
        })
    });
    win.run_until_parked();
    let click = |win: &mut VisualTestContext, id: &'static str| {
        let pos = win.debug_bounds(id).unwrap_or_else(|| panic!("missing {id}")).center();
        win.simulate_click(pos, Default::default());
        win.run_until_parked()
    };
    for id in ["engine-sleep", "engine-unload", "engine-stop"] {
        if id != "engine-stop" {
            click(win, "engine-model-toggle");
        }
        click(win, id);
        let card = win.debug_bounds("engine-confirmation").unwrap();
        // a slot is busy: the engine would refuse to sleep or unload, and that button waits in the same place
        let accept = if id == "engine-stop" { "operation-accept" } else { "operation-held" };
        let accept = win.debug_bounds(accept).unwrap_or_else(|| panic!("missing {accept}"));
        assert!(card.size.width <= px(440.));
        assert_eq!(card.bottom() - accept.bottom(), px(22.));
        click(win, "operation-cancel");
        win.update(|_, app| {
            let s = &view.read(app).s;
            assert!(s.modal.is_none());
            assert!(s.outbox.is_empty())
        });
    }
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.cache.remove("doctor-busy");
            ui.s.modal = Some("engine-checks".into());
            ui.sync(w, cx)
        })
    });
    win.run_until_parked();
    let results = win.debug_bounds("engine-checks").unwrap();
    let footer = win.debug_bounds("doctor-footer").unwrap();
    assert!(footer.top() >= results.bottom());
    assert!(footer.bottom() < px(680.));
    assert!(win.debug_bounds("doctor-log").unwrap().right() < win.debug_bounds("doctor-refresh").unwrap().left());
    click(win, "doctor-refresh");
    click(win, "doctor-refresh");
    win.update(|_, app| assert_eq!(view.read(app).s.outbox.len(), 1));
    click(win, "doctor-log");
    win.update(|_, app| assert_eq!(view.read(app).s.tab(), super::ServerTab::Log));
    for (tab, element, dialog) in
        [("tab-Requests", "engine-slot-0", "slot-info"), ("tab-Requests", "engine-request-0", "request-info")]
    {
        click(win, tab);
        click(win, element);
        win.update(|_, app| assert_eq!(view.read(app).s.modal.as_deref(), Some(dialog)));
        win.simulate_keystrokes("escape");
        win.run_until_parked()
    }
}

#[gpui::test]
fn gpu_readouts_are_static_on_both_engine_tabs(cx: &mut TestAppContext) {
    let (view, win) = window(cx, Page::Engine);
    win.simulate_resize(size(px(1280.), px(800.)));
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.server = json!({"state":"running"});
            ui.s.frame = json!({"engine":{"model":"test"}});
            ui.s.hardware = json!({"gpus":[{"index":0,"name":"Test GPU","engine_mib":2048,"vram_mib":8192}]});
            ui.sync(w, cx);
        })
    });
    win.run_until_parked();
    for (tab, selector) in [(super::ServerTab::Overview, "tab-Overview"), (super::ServerTab::Hardware, "view-hardware")]
    {
        let target = win.debug_bounds(selector).unwrap().center();
        win.simulate_click(target, Default::default());
        win.run_until_parked();
        let bounds = win.debug_bounds("engine-hardware-0").unwrap();
        assert!(bounds.bottom() < px(800.));
        win.simulate_mouse_move(bounds.center(), None, Default::default());
        win.simulate_click(bounds.center(), Default::default());
        win.run_until_parked();
        win.update(|_, app| {
            let s = &view.read(app).s;
            assert_eq!(s.tab(), tab);
            assert!(s.modal.is_none());
        });
    }
}

#[gpui::test]
fn the_expert_map_sits_beside_the_graph_and_a_narrow_window_switches_between_them(cx: &mut TestAppContext) {
    let (view, win) = window(cx, Page::Engine);
    let show = |win: &mut VisualTestContext, width: f32, kind: &str| {
        win.simulate_resize(size(px(width), px(800.)));
        win.update(|w, app| {
            view.update(app, |ui, cx| {
                ui.s.server = json!({"state":"running"});
                ui.s.frame = json!({
                    "engine": {"model":"test","expert_slots":300,"expert_total":1152},
                    "experts_map": {"kind":kind,"total":1152,"tier":vec![1; 576],"recent":vec![2.; 576],"routed":vec![0.; 576]},
                });
                ui.sync(w, cx);
            })
        });
        win.run_until_parked();
    };
    let shown = |win: &mut VisualTestContext| {
        (win.debug_bounds("engine-chart").is_some(), win.debug_bounds("engine-experts").is_some())
    };
    show(win, 1400., "experts");
    assert_eq!(shown(win), (true, true));
    let (map, figure) = (win.debug_bounds("engine-experts").unwrap(), win.debug_bounds("engine-stat-2").unwrap());
    assert!((map.left() - figure.left()).abs() < px(1.), "the map starts under its figure");
    show(win, 1000., "experts");
    assert_eq!(shown(win), (true, false));
    for (button, expected) in [("engine-view-Map", (false, true)), ("engine-view-Graph", (true, false))] {
        let at = win.debug_bounds(button).unwrap().center();
        win.simulate_click(at, Default::default());
        win.run_until_parked();
        assert_eq!(shown(win), expected, "{button}");
    }
    show(win, 1400., "weights");
    assert_eq!(shown(win), (true, false), "a dense model has no map");
}

#[gpui::test]
fn running_with_unknown_reclaim_never_presents_failed_context_limits(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, Page::Models);
    cx.update(|w,app|view.update(app,|ui,cx|{
        ui.s.server=json!({"state":"running","pid":3,"launched_packs":{"demo":"/model"}});
        ui.s.frame=json!({"models":[{"id":"demo","status":{"value":"loaded"}}],"engine":{"kv":"int8","context":262144},"hardware":{"ram_total":100,"ram_used":60}});
        ui.s.models=json!({"catalog":{"models":[{"id":"demo","name":"Fixture"}]},"local":[{"model":"demo","path":"/model"}]});
        ui.s.plans.answers.insert("demo".into(),json!({"restart":{"ram_reclaimed":false},"memory":{"verdict":"no","host":{"available":10,"total":30},"largest_context":{"int8":{"starts":0,"fits":0}}}}));
        ui.s.show_fit("demo");
        ui.sync(w,cx);
    }));
    cx.run_until_parked();
    for id in ["fit-running", "fit-live-memory", "fit-uncertain"] {
        assert!(cx.debug_bounds(id).is_some(), "{id}");
    }
    for id in ["fit-kv", "fit-bars", "fit-verdict"] {
        assert!(cx.debug_bounds(id).is_none(), "{id}");
    }
    cx.update(|_, app| assert!(view.read(app).s.outbox.is_empty()));
}

#[gpui::test]
fn consecutive_copies_restart_the_toast_timer(cx: &mut TestAppContext) {
    let (view, win) = window(cx, Page::Settings);
    win.simulate_resize(size(px(1280.), px(800.)));

    let click = |win: &mut VisualTestContext, id: &'static str| {
        let pos = win.debug_bounds(id).unwrap_or_else(|| panic!("missing {id}")).center();
        win.simulate_click(pos, Default::default());
        win.run_until_parked();
    };

    // API Sharing
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.server_tab = super::ServerTab::Api;
            ui.s.cache.insert(
                "/m/v1/share".into(),
                json!({"share_api":true,"share_port":8080,"addresses":[{"address":"127.0.0.1"}]}),
            );
            ui.sync(w, cx);
        })
    });
    win.run_until_parked();
    click(win, "copy-openai");
    win.update(|_, app| {
        assert_eq!(app.read_from_clipboard().unwrap().text().unwrap(), "http://127.0.0.1:8080/v1");
        assert_eq!(view.read(app).s.notice, "Copied.");
    });
    win.background_executor.advance_clock(std::time::Duration::from_millis(2000));
    win.run_until_parked();
    click(win, "copy-anthropic");
    win.update(|_, app| {
        assert_eq!(app.read_from_clipboard().unwrap().text().unwrap(), "http://127.0.0.1:8080");
        assert_eq!(view.read(app).s.notice, "Copied.");
    });
    win.background_executor.advance_clock(std::time::Duration::from_millis(1000));
    win.run_until_parked();
    win.update(|_, app| assert_eq!(view.read(app).s.notice, "Copied."));
    win.background_executor.advance_clock(std::time::Duration::from_millis(1501));
    win.run_until_parked();
    win.update(|_, app| assert!(view.read(app).s.notice.is_empty()));

    // Engine Log
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.page = Page::Engine;
            ui.s.server_tab = super::ServerTab::Log;
            ui.s.logs = vec![json!({"source":"engine","text":"Line 1"})].into();
            ui.sync(w, cx);
        })
    });
    win.run_until_parked();
    click(win, "log-copy");
    win.update(|_, app| {
        assert_eq!(app.read_from_clipboard().unwrap().text().unwrap(), "Line 1");
        assert_eq!(view.read(app).s.notice, "Copied.");
    });
    win.background_executor.advance_clock(std::time::Duration::from_millis(2000));
    win.run_until_parked();
    click(win, "log-copy");
    win.background_executor.advance_clock(std::time::Duration::from_millis(1000));
    win.run_until_parked();
    win.update(|_, app| assert_eq!(view.read(app).s.notice, "Copied."));
    win.background_executor.advance_clock(std::time::Duration::from_millis(1501));
    win.run_until_parked();
    win.update(|_, app| assert!(view.read(app).s.notice.is_empty()));

    // Config Editor
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.server_tab = super::ServerTab::Config;
            ui.s.config = json!({"text":"{}","path":"/etc/basalt/basalt_config.json"});
            ui.s.discard_settings_draft();
            ui.sync(w, cx);
        })
    });
    win.run_until_parked();
    click(win, "settings-copy");
    win.update(|_, app| {
        assert_eq!(app.read_from_clipboard().unwrap().text().unwrap(), "/etc/basalt/basalt_config.json");
        assert_eq!(view.read(app).s.notice, "Copied the path.");
    });
    win.background_executor.advance_clock(std::time::Duration::from_millis(2000));
    win.run_until_parked();
    click(win, "settings-copy");
    win.background_executor.advance_clock(std::time::Duration::from_millis(1000));
    win.run_until_parked();
    win.update(|_, app| assert_eq!(view.read(app).s.notice, "Copied the path."));
    win.background_executor.advance_clock(std::time::Duration::from_millis(1501));
    win.run_until_parked();
    win.update(|_, app| assert!(view.read(app).s.notice.is_empty()));
}

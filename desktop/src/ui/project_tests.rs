use super::{Page, Panel, V, json, parity_scenes, window_tests::window};
use gpui::{ScrollDelta, ScrollEvent, TestAppContext, point, px, size};

#[gpui::test]
fn browser_panel_expands_takes_control_and_requests_handback(cx: &mut TestAppContext) {
    let (view, win) = window(cx, Page::Chat);
    win.simulate_resize(size(px(1200.), px(720.)));
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.chat.id = "chat".into();
            ui.s.chat.browser.id = "tab".into();
            ui.s.chat.streaming = true;
            ui.s.panel = Panel::Browser;
            ui.sync(w, cx);
        })
    });
    win.run_until_parked();
    let click = |win: &mut gpui::VisualTestContext, key: &'static str| {
        let point = win.debug_bounds(key).unwrap().center();
        win.simulate_click(point, Default::default());
        win.run_until_parked();
    };
    let width = win.debug_bounds("browser-viewport").unwrap().size.width;
    click(win, "browser-size");
    assert!(win.debug_bounds("browser-viewport").unwrap().size.width > width);
    click(win, "browser-viewport");
    win.update(|_, app| {
        let s = &view.read(app).s;
        assert!(s.chat.browser.manual);
        assert_eq!(s.outbox.last().unwrap()["args"][2]["action"], "take");
    });
    click(win, "browser-size");
    assert_eq!(win.debug_bounds("browser-viewport").unwrap().size.width, width);
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            let id = ui.s.outbox.last().unwrap()["id"].clone();
            ui.s.receive(json!({"id":id,"reply":{"ok":true,"value":{"manual":true}}}));
            ui.sync(w, cx)
        })
    });
    win.run_until_parked();
    for (icon, command) in [
        ("browser-back", "back"),
        ("browser-forward", "forward"),
        ("browser-reload", "reload"),
        ("browser-bookmark", "bookmark"),
        ("browser-duplicate", "new"),
        ("browser-keep", "keep"),
    ] {
        click(win, icon);
        win.update(|w, app| {
            view.update(app, |ui, cx| {
                let req = ui.s.outbox.last().unwrap();
                assert_eq!(req["args"][2]["action"], command);
                let id = req["id"].clone();
                ui.s.receive(json!({"id":id,"reply":{"ok":true,"value":{"manual":true}}}));
                ui.sync(w, cx);
            })
        });
        win.run_until_parked();
    }
    click(win, "browser-resume");
    win.update(|_, app| assert_eq!(view.read(app).s.outbox.last().unwrap()["args"][2]["action"], "resume"));
}

#[gpui::test]
fn source_selects_copies_saves_and_attaches_without_editing(cx: &mut TestAppContext) {
    let (view, win) = window(cx, Page::Chat);
    let content = "First line\nA second line\n";
    win.simulate_resize(size(px(1000.), px(680.)));
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.panel = Panel::Files;
            ui.s.chat.folder = json!({"id":"demo", "name":"playground"});
            ui.s.fields.insert("view-path", "src/example.txt".into());
            ui.s.cache.insert("viewer".into(), json!({"text":content}));
            ui.sync(w, cx);
        })
    });
    win.run_until_parked();
    let click = |win: &mut gpui::VisualTestContext, name: &'static str| {
        let pos = win.debug_bounds(name).unwrap().center();
        win.simulate_click(pos, Default::default());
        win.run_until_parked();
    };
    click(win, "file-code");
    win.simulate_keystrokes(if cfg!(target_os = "macos") { "cmd-a cmd-c" } else { "ctrl-a ctrl-c" });
    win.update(|_, app| assert_eq!(app.read_from_clipboard().unwrap().text().unwrap(), content.trim_end()));
    win.simulate_keystrokes("backspace x enter");
    win.simulate_input("Do not insert");
    win.update(|_, app| assert_eq!(view.read(app).source.read(app).text(), content.trim_end()));
    click(win, "file-copy");
    win.update(|_, app| {
        assert_eq!(app.read_from_clipboard().unwrap().text().unwrap(), content);
        assert_eq!(view.read(app).s.notice, "Copied.");
    });
    click(win, "toast");
    win.update(|_, app| assert!(view.read(app).s.notice.is_empty()));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("example.txt");
    for save in [false, true] {
        click(win, "file-save");
        assert!(win.did_prompt_for_new_path());
        win.simulate_new_path_selection(|_| save.then(|| path.clone()));
        win.run_until_parked();
        assert_eq!(path.exists(), save);
    }
    assert_eq!(std::fs::read_to_string(path).unwrap(), content);
    click(win, "file-attach");
    win.update(|_, app| {
        let file = &view.read(app).s.chat.files[0];
        assert_eq!(file["name"], "example.txt");
        assert_eq!(file["text"], content);
    });
    click(win, "files-back");
    win.update(|_, app| assert!(view.read(app).s.data("viewer").is_null()));
}

#[gpui::test]
fn a_file_that_is_read_again_keeps_its_place_and_another_starts_at_the_top(cx: &mut TestAppContext) {
    let (view, win) = window(cx, Page::Chat);
    win.simulate_resize(size(px(1000.), px(680.)));
    let show = |win: &mut gpui::VisualTestContext, content: String| {
        win.update(|w, app| {
            view.update(app, |ui, cx| {
                ui.s.project.viewer_generation += 1;
                ui.s.cache.insert("viewer".into(), json!({"text":content}));
                ui.sync(w, cx);
            })
        });
        win.run_until_parked();
    };
    let scrolled = |win: &mut gpui::VisualTestContext| win.update(|_, app| view.read(app).source.read(app).scrolled());
    win.update(|_, app| {
        view.update(app, |ui, _| {
            ui.s.panel = Panel::Files;
            ui.s.chat.folder = json!({"id":"demo", "name":"playground"});
            ui.s.fields.insert("view-path", "src/example.txt".into());
        })
    });
    show(win, "line\n".repeat(400));
    assert_eq!(scrolled(win), px(0.));
    let position = win.debug_bounds("file-code").unwrap().center();
    let delta = ScrollDelta::Pixels(point(px(0.), px(-900.)));
    win.simulate_event(ScrollEvent { position, delta, ..Default::default() });
    win.run_until_parked();
    let place = scrolled(win);
    assert!(place > px(500.), "{place:?}");
    show(win, "edited\n".repeat(410));
    assert_eq!(scrolled(win), place);
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.open_file("src/other.txt".into());
            ui.sync(w, cx);
        })
    });
    show(win, "other\n".repeat(400));
    assert_eq!(scrolled(win), px(0.));
}

#[gpui::test]
#[ignore = "Requires a recorded visual baseline. Run tools/visual/capture.py"]
fn replay_project(cx: &mut TestAppContext) {
    let (dir, sizes, fixture) = parity_scenes::replay();
    for (width, height) in sizes {
        let (view, win) = window(cx, Page::Chat);
        win.simulate_resize(size(px(width as f32), px(height as f32)));
        let measured = |scene: &str| -> V { parity_scenes::measurement(&dir, width, scene) };
        let load = |win: &mut gpui::VisualTestContext, scene: &str| {
            win.update(|w, app| {
                view.update(app, |ui, cx| {
                    parity_scenes::load(&mut ui.s, &fixture, scene);
                    ui.sync(w, cx);
                })
            });
            win.run_until_parked();
        };
        let click = |win: &mut gpui::VisualTestContext, scene: &str, name: &str| {
            let rect = &measured(scene)["anchors"][name];
            let at = |i: usize| px((rect[i].as_f64().unwrap() + rect[i + 2].as_f64().unwrap() / 2.) as f32);
            win.simulate_click(point(at(0), at(1)), Default::default());
            win.run_until_parked();
        };
        load(win, "folded");
        let work = "work/true/salty/1";
        for (scene, control, subkey, open) in [
            ("folded", "activity-header", "", true),
            ("activity", "activity-thought", "/0", true),
            ("thought", "activity-thought", "/0", false),
            ("activity", "activity-step", "/1", true),
            ("tool-result", "activity-header", "", false),
        ] {
            click(win, scene, control);
            win.update(|_, app| {
                assert_eq!(view.read(app).s.data(&format!("{work}{subkey}")), open, "{width} {control}")
            });
            assert!(win.debug_bounds("salty-answer").is_some());
            assert_eq!(win.debug_bounds("salty-composer").unwrap().bottom(), px(height as f32 - 12.));
        }
        load(win, "reply");
        let hover = measured("hover");
        let buttons = hover["nodes"].as_array().unwrap();
        let copy = buttons
            .iter()
            .find(|n| n["attrs"]["data-act"] == "copy" && n["box"][0].as_f64().unwrap() > width as f64 - 400.)
            .unwrap();
        let pos =
            point(px(copy["box"][0].as_f64().unwrap() as f32 + 14.), px(copy["box"][1].as_f64().unwrap() as f32 + 14.));
        win.simulate_mouse_move(pos, None, Default::default());
        win.run_until_parked();
        win.simulate_click(pos, Default::default());
        win.run_until_parked();
        win.update(|_, app| {
            assert_eq!(view.read(app).s.notice, "Copied.");
            assert_eq!(app.read_from_clipboard().unwrap().text().unwrap(), fixture["exchange"][0]["content"]);
        });
        let toast = win.debug_bounds("toast").unwrap().center();
        win.simulate_click(toast, Default::default());
        click(win, "recent", "Files");
        win.update(|_, app| assert!(view.read(app).s.panel == Panel::Files));
        load(win, "tree");
        click(win, "tree", "first-file");
        win.update(|_, app| assert_eq!(view.read(app).s.field("view-path"), "notes.txt"));
        load(win, "text");
        click(win, "text", "file-copy");
        win.update(|_, app| {
            assert_eq!(app.read_from_clipboard().unwrap().text().unwrap(), view.read(app).s.data("viewer")["text"])
        });
        click(win, "text", "file-attach");
        win.update(|_, app| assert_eq!(view.read(app).s.chat.files[0]["name"], "notes.txt"));
        click(win, "text", "files-back");
        win.update(|_, app| assert!(view.read(app).s.data("viewer").is_null()));
        let expanded = measured("expanded");
        let event = expanded["events"].as_array().unwrap().last().unwrap();
        assert_eq!(event["click"], r#"[data-dir="src"]"#);
        let pos = point(px(event["x"].as_f64().unwrap() as f32), px(event["y"].as_f64().unwrap() as f32));
        for open in [true, false] {
            win.simulate_click(pos, Default::default());
            win.update(|_, app| assert_eq!(view.read(app).s.file_rows().last().unwrap().2, open));
        }
        load(win, "svg");
        click(win, "svg", "project-image");
        win.update(|_, app| assert_eq!(view.read(app).s.modal.as_deref(), Some("file-zoom")));
        click(win, "zoom", "zoom-image");
        win.update(|_, app| assert!(view.read(app).s.modal.is_none()));
        click(win, "svg", "view-source");
        win.update(|_, app| assert_eq!(view.read(app).s.data("view-source"), true));
        click(win, "svg-source", "file-attach");
        win.update(|_, app| {
            let file = view.read(app).s.chat.files.last().unwrap();
            assert_eq!(file["text"], fixture["answers"]["/a/v1/folders/demo/file?path=colors.svg"]["text"]);
        });
        click(win, "svg-source", "view-source");
        win.update(|_, app| assert_eq!(view.read(app).s.data("view-source"), false));
        click(win, "svg", "Changes");
        win.update(|_, app| assert!(view.read(app).s.panel == Panel::Changes));
        for (name, menu) in [("branch-menu", "branches"), ("git-menu", "git-menu")] {
            click(win, "clean", name);
            win.update(|_, app| assert_eq!(view.read(app).s.modal.as_deref(), Some(menu)));
            win.simulate_click(point(px(width as f32 - 120.), px(500.)), Default::default());
            win.run_until_parked();
            win.update(|_, app| assert!(view.read(app).s.modal.is_none(), "{menu} stayed open"));
            click(win, "clean", name);
            click(win, "clean", name);
            win.update(|_, app| assert!(view.read(app).s.modal.is_none(), "{menu} didn't toggle"));
        }
        click(win, "clean", "git-view");
        win.update(|_, app| assert!(view.read(app).s.project.changes.history));
        load(win, "history");
        click(win, "history", "git-revision");
        win.update(|_, app| assert!(!view.read(app).s.field("hash").is_empty()));
        click(win, "revision", "git-view");
        win.update(|_, app| assert!(!view.read(app).s.project.changes.history));
        load(win, "dirty");
        for (scene, open) in [("dirty", false), ("collapsed", true)] {
            click(win, scene, "first-change");
            win.update(|_, app| assert_eq!(view.read(app).s.diff_open("staged", "notes.txt"), open));
        }
    }
}

// Each click gets an independent, service-free window. Even destructive actions
// can only reach the confirmation step or enqueue a request in this test.
#[gpui::test]
#[ignore = "Requires a recorded visual baseline. Run tools/visual/capture.py"]
fn replay_git_controls(cx: &mut TestAppContext) {
    let (dir, sizes, fixture) = parity_scenes::replay();
    for (width, height) in sizes {
        for (scene, key, value, expected) in [
            ("dirty", "data-gun", "notes.txt", "unstage"),
            ("dirty", "data-gst", "src/lib.rs", "stage"),
            ("dirty", "data-gdis", "src/lib.rs", "discard"),
            ("dirty", "data-gunall", "", "unstage"),
            ("dirty", "data-gstall", "", "stage"),
            ("dirty", "data-gdisall", "", "discard"),
            ("dirty", "data-commit", "", "commit"),
            ("branches", "data-gsw", "feature/layout", "switch"),
            ("branches", "data-gsw", "origin/review", "switch"),
            ("branches", "data-gnew", "", "new-branch"),
            ("actions", "data-gfetch", "", "fetch"),
            ("actions", "data-gpull", "", "pull"),
            ("actions", "data-gpush", "", "push"),
            ("actions", "data-gstash", "", "disabled"),
            ("revision", "data-gcopy", "", "clipboard"),
            ("revision", "data-gundo", "", "undo-commit"),
            ("revision", "data-gfrom", "", "new-branch"),
        ] {
            let reference: V = parity_scenes::measurement(&dir, width, scene);
            let nodes = reference["nodes"].as_array().unwrap();
            let node = nodes
                .iter()
                .find(|node| node["attrs"][key] == value)
                .unwrap_or_else(|| panic!("Missing {key} on {scene}"));
            let rect = &node["box"];
            let at = |i: usize| px((rect[i].as_f64().unwrap() + rect[i + 2].as_f64().unwrap() / 2.) as f32);
            let p = point(at(0), at(1));
            let (view, win) = window(cx, Page::Chat);
            win.simulate_resize(size(px(width as f32), px(height as f32)));
            win.update(|w, app| {
                view.update(app, |ui, cx| {
                    parity_scenes::load(&mut ui.s, &fixture, scene);
                    ui.sync(w, cx);
                })
            });
            win.run_until_parked();
            win.simulate_mouse_move(p, None, Default::default());
            win.run_until_parked();
            win.simulate_click(p, Default::default());
            win.run_until_parked();
            win.update(|_, app| {
                let s = &view.read(app).s;
                let changes = &s.project.changes;
                match expected {
                    "discard" | "new-branch" | "undo-commit" => {
                        assert_eq!(s.modal.as_deref(), Some(expected), "{key} at {width}");
                        assert!(!changes.busy);
                    }
                    "clipboard" => assert_eq!(app.read_from_clipboard().unwrap().text().unwrap(), s.field("hash")),
                    "disabled" => assert!(!changes.busy && node["attrs"]["disabled"].is_string()),
                    _ => assert_eq!(changes.pending, expected, "{key} at {width}"),
                }
            });
        }
    }
}

#[gpui::test]
fn commit_message_allows_paragraphs_without_submitting(cx: &mut TestAppContext) {
    let (view, win) = window(cx, Page::Chat);
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.chat.folder = json!({"id":"demo"});
            ui.s.panel = Panel::Changes;
            ui.s.cache.insert("git".into(), json!({"branch":"main","staged":[{"path":"demo.txt","code":"M"}]}));
            ui.s.focus = Some("commit");
            ui.sync(w, cx);
        })
    });
    win.run_until_parked();
    win.simulate_input("Summary");
    win.simulate_keystrokes("enter enter");
    win.simulate_input("Details");
    win.update(|_, app| {
        let s = &view.read(app).s;
        assert_eq!(s.field("commit"), "Summary\n\nDetails");
        assert!(!s.project.changes.busy);
    });
}

#[gpui::test]
#[ignore = "Requires a recorded visual baseline. Run tools/visual/capture.py"]
fn replay_composer(cx: &mut TestAppContext) {
    let (dir, sizes, fixture) = parity_scenes::replay();
    for (width, height) in sizes {
        let (view, win) = window(cx, Page::Chat);
        win.simulate_resize(size(px(width as f32), px(height as f32)));
        win.update(|w, app| {
            view.update(app, |ui, cx| {
                parity_scenes::load(&mut ui.s, &fixture, "no-folder");
                ui.sync(w, cx)
            })
        });
        win.run_until_parked();
        let reference: V = parity_scenes::measurement(&dir, width, "compose-lines");
        let events = reference["events"].as_array().unwrap();
        let start = events.iter().position(|e| e["click"] == "#view [data-mode]").unwrap();
        let mut thinking = false;
        for event in &events[start..] {
            if let Some(draft) = event["input"].as_str() {
                win.simulate_input(draft);
                win.run_until_parked();
                win.update(|_, app| assert_eq!(view.read(app).s.field("message"), draft));
                assert_eq!(win.debug_bounds("chat-input").unwrap().size.height, px(94.));
                continue;
            }
            let sel = event["click"].as_str().unwrap();
            let position = point(px(event["x"].as_f64().unwrap() as f32), px(event["y"].as_f64().unwrap() as f32));
            win.simulate_click(position, Default::default());
            win.run_until_parked();
            win.update(|w, app| {
                view.update(app, |ui, cx| match sel {
                    "#view [data-mode]" => assert_eq!(ui.s.modal.as_deref(), Some("mode")),
                    "#view [data-m=auto]" | "#view [data-m=ask]" => {
                        assert!(ui.s.modal.is_none());
                        assert_eq!(ui.s.chat.mode.id(), if sel.ends_with("auto]") { "auto" } else { "ask" });
                    }
                    "#view [data-think]" => {
                        thinking = !thinking;
                        assert_eq!(ui.s.modal.as_deref(), thinking.then_some("think"));
                    }
                    "#view [data-pickf]" => {
                        let request = ui.s.outbox.last().unwrap();
                        assert_eq!(request["args"][1], "/a/v1/folders");
                        let folder = &fixture["answers"]["/a/v1/folders"]["folders"][0];
                        assert_eq!(request["args"][2]["path"], folder["path"]);
                        ui.s.receive(json!({"id":request["id"],"reply":{"ok":true,"value":folder}}));
                        assert_eq!(ui.s.chat.folder, *folder);
                        ui.sync(w, cx);
                    }
                    "#view textarea" => assert!(ui.s.modal.is_none()),
                    _ => panic!("Unexpected composer control {sel}"),
                })
            });
            win.run_until_parked();
            assert_eq!(win.debug_bounds("chat-composer").unwrap().size.height, px(106.));
        }
    }
}

#[gpui::test]
fn composer_stays_docked_when_growing_and_when_a_reply_starts(cx: &mut TestAppContext) {
    let (view, win) = window(cx, Page::Chat);
    win.simulate_resize(size(px(1000.), px(680.)));
    win.run_until_parked();
    let field = win.debug_bounds("chat-input").unwrap();
    win.simulate_click(field.center(), Default::default());
    win.simulate_input("cannot send before picking a folder");
    win.update(|_, app| assert_eq!(view.read(app).s.field("message"), ""));
    // nine rows at most, and the last of them whole
    for (lines, height) in [(1, 46.), (4, 94.), (9, 206.5), (14, 206.5), (1, 46.)] {
        win.update(|w, app| {
            view.update(app, |ui, cx| {
                ui.s.chat.folder = json!({"name":"project","path":"/work/project"});
                let draft = std::iter::repeat_n("line", lines).collect::<Vec<_>>().join("\n");
                ui.s.fields.insert("message", draft);
                ui.sync(w, cx);
            })
        });
        win.run_until_parked();
        assert_eq!(win.debug_bounds("chat-input").unwrap().size.height, px(height));
        assert_eq!(win.debug_bounds("chat-composer").unwrap().bottom(), px(658.));
    }
    let send = win.debug_bounds("send").unwrap();
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.chat.streaming = true;
            ui.s.chat.turns = vec![
                json!({"role":"user","content":"hello"}),
                json!({"role":"assistant","content":"hello".repeat(400)}),
            ];
            ui.sync(w, cx);
        })
    });
    win.run_until_parked();
    assert_eq!(win.debug_bounds("send").unwrap(), send);
    assert_eq!(win.debug_bounds("chat-composer").unwrap().bottom(), px(658.));
}

#[gpui::test]
fn composer_controls_match_and_target_their_own_chat(cx: &mut TestAppContext) {
    let (view, win) = window(cx, Page::Chat);
    win.simulate_resize(size(px(1280.), px(800.)));
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.server = json!({"state":"running"});
            ui.s.frame = json!({"models":[{"id":"demo","status":{"value":"loaded"}}]});
            ui.s.chat.id = "main".into();
            ui.s.chat.folder = json!({"name":"demo","path":"/work/demo"});
            ui.s.salty.id = "salty".into();
            ui.s.panel = Panel::Salty;
            ui.sync(w, cx);
            ui.s.outbox.clear();
        })
    });
    win.run_until_parked();
    for (id, field, chat) in [("send", "message", "main"), ("salty-submit", "salty", "salty")] {
        let button = win.debug_bounds(id).unwrap();
        assert_eq!(button.size, size(px(32.), px(32.)));
        win.simulate_click(button.center(), Default::default());
        win.run_until_parked();
        win.update(|w, app| {
            view.update(app, |ui, cx| {
                assert!(ui.s.outbox.is_empty());
                ui.s.fields.insert(field, chat.into());
                ui.sync(w, cx);
            })
        });
        win.run_until_parked();
        for action in ["send", "stop"] {
            assert_eq!(win.debug_bounds(id).unwrap(), button);
            win.simulate_click(button.center(), Default::default());
            win.run_until_parked();
            win.update(|_, app| {
                view.update(app, |ui, _| {
                    assert_eq!(ui.s.outbox.len(), 1);
                    let request = ui.s.outbox.pop().unwrap();
                    assert_eq!(request["args"][1], format!("/a/v1/chats/{chat}/{action}"));
                    if action == "send" {
                        assert_eq!(request["args"][2]["text"], chat);
                    }
                })
            });
        }
    }
}

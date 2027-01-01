use super::Desktop;
use super::{Page, Panel, State, V, frames, json, list, parity_scenes, window_tests::window};
use gpui::{Entity, TestAppContext, VisualTestContext, point, px, size};

/// Two projects, "one" with `count` chats and "two" with one.
fn projects(s: &mut State, count: usize) {
    let folder = |n: &str| json!({"id":format!("f-{n}"),"name":n,"path":format!("/work/{n}")});
    let chat = |id: String, f: &str| json!({"title":format!("Item {id}"),"id":id,"folder":folder(f)});
    s.set_folders(json!([folder("one"), folder("two")]));
    let mut chats: Vec<_> = (0..count).map(|i| chat(i.to_string(), "one")).collect();
    chats.push(chat("solo".into(), "two"));
    s.set_chats(V::Array(chats));
}
fn edit(view: &Entity<Desktop>, win: &mut VisualTestContext, f: impl FnOnce(&mut State)) {
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            f(&mut ui.s);
            ui.sync(w, cx)
        })
    });
    win.run_until_parked();
}
fn click(win: &mut VisualTestContext, name: &'static str) {
    let at = win.debug_bounds(name).unwrap_or_else(|| panic!("{name} is not drawn")).center();
    win.simulate_mouse_move(at, None, Default::default());
    win.simulate_click(at, Default::default());
    win.run_until_parked();
}
fn enter(win: &mut VisualTestContext) {
    win.simulate_keystrokes("enter");
    win.simulate_event(gpui::KeyUpEvent { keystroke: gpui::Keystroke::parse("enter").unwrap() });
    win.run_until_parked();
}

#[test]
fn chat_edits_require_confirmation_and_target_only_the_named_chat() {
    let mut s = State::default();
    s.go(Page::Chat);
    s.set_chats(json!([{"id":"test 1","title":"Selected"},{"id":"other","title":"Other"}]));
    s.chat.id = "test 1".into();
    s.chat.title = "Selected".into();
    s.outbox.clear();
    s.open_chat_menu("test 1");
    s.confirm_chat_action();
    assert!(s.outbox.is_empty());
    s.chat_action(false);
    s.fields.insert("rename", "  ".into());
    s.confirm_chat_action();
    assert!(s.outbox.is_empty());
    s.fields.insert("rename", "  Revised  ".into());
    s.confirm_chat_action();
    s.confirm_chat_action();
    assert_eq!(s.outbox.len(), 1);
    let request = s.outbox.pop().unwrap();
    assert_eq!(request["args"], json!(["PATCH","/a/v1/chats/test%201",{"title":"Revised"}]));
    s.receive(json!({"id":request["id"],"reply":{"ok":true,"value":{}}}));
    assert_eq!(s.chat.title, "Revised");
    for id in ["other", "test 1"] {
        s.open_chat_menu(id);
        s.chat_action(true);
        s.outbox.clear();
        s.confirm_chat_action();
        let request = s.outbox.pop().unwrap();
        assert_eq!(request["args"][0], "DELETE");
        assert_eq!(request["args"][1], if id == "other" { "/a/v1/chats/other" } else { "/a/v1/chats/test%201" });
        s.receive(json!({"id":request["id"],"reply":{"ok":true,"value":{}}}));
        assert_eq!(s.chat.id.is_empty(), id == "test 1");
        assert!(list(&s.chats).iter().all(|c| c["id"] != id), "the row goes with the answer");
        assert!(s.outbox.iter().any(|r| r["args"][1] == "/a/v1/chats"));
    }
}

#[gpui::test]
fn sidebar_menus_toggle_dismiss_and_leave_the_right_panel_open(cx: &mut TestAppContext) {
    let (view, win) = window(cx, Page::Chat);
    win.simulate_resize(size(px(1360.), px(860.)));
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            projects(&mut ui.s, 1);
            ui.s.machine = json!({"id":"a","name":"One"});
            ui.s.machines = json!([ui.s.machine,{"id":"b","name":"Two"}]);
            ui.s.panel = Panel::Salty;
            ui.sync(w, cx)
        })
    });
    win.run_until_parked();
    let dots = point(px(232.), px(270.));
    let machine = point(px(86.), px(820.));
    win.simulate_mouse_move(dots, None, Default::default());
    for open in [true, false, true] {
        win.simulate_click(dots, Default::default());
        win.run_until_parked();
        win.update(|_, cx| assert_eq!(view.read(cx).s.modal.as_deref(), open.then_some("chat-options")));
    }
    // Rename, Pin, Delete.
    win.simulate_keystrokes("tab tab tab enter");
    win.simulate_event(gpui::KeyUpEvent { keystroke: gpui::Keystroke::parse("enter").unwrap() });
    win.run_until_parked();
    win.update(|_, cx| {
        let s = &view.read(cx).s;
        assert_eq!(s.modal.as_deref(), Some("delete-chat"));
        assert!(s.outbox.is_empty());
    });
    win.simulate_keystrokes("escape");
    win.update(|_, cx| {
        let s = &view.read(cx).s;
        assert!(s.modal.is_none());
        assert_eq!(s.panel, Panel::Salty);
    });
    for open in [true, false, true] {
        win.simulate_click(machine, Default::default());
        win.run_until_parked();
        win.update(|_, cx| assert_eq!(view.read(cx).s.menu, open));
    }
    for (width, height) in [(1280., 800.), (1000., 680.), (1360., 860.)] {
        win.simulate_resize(size(px(width), px(height)));
        win.run_until_parked();
        let menu = win.debug_bounds("server-menu").unwrap();
        let sidebar = win.debug_bounds("sidebar").unwrap();
        let trigger = win.debug_bounds("machine-row").unwrap();
        assert_eq!((menu.left(), menu.right()), (trigger.left(), trigger.right()));
        assert_eq!(menu.size.width, sidebar.size.width - px(20.));
    }
    win.simulate_keystrokes("escape");
    win.update(|_, cx| {
        let s = &view.read(cx).s;
        assert_eq!(s.panel, Panel::Salty);
        assert!(!s.menu);
    });
    win.simulate_keystrokes("up end home down enter");
    win.simulate_event(gpui::KeyUpEvent { keystroke: gpui::Keystroke::parse("enter").unwrap() });
    win.run_until_parked();
    win.update(|_, cx| {
        let s = &view.read(cx).s;
        assert!(!s.menu);
        assert_eq!(s.outbox.last().unwrap()["args"], json!(["b"]));
        assert_eq!(s.outbox.last().unwrap()["channel"], "machines:select");
    });
    win.simulate_click(dots, Default::default());
    win.run_until_parked();
    win.simulate_click(point(px(43.), px(113.)), Default::default());
    win.run_until_parked();
    win.update(|_, cx| {
        let s = &view.read(cx).s;
        assert!(s.modal.is_none());
        assert_eq!(s.page, Page::Models);
    });
}

#[gpui::test]
#[ignore = "Requires a recorded visual baseline. Run tools/visual/capture.py"]
fn replay_sidebar(cx: &mut TestAppContext) {
    let (dir, sizes, fixture) = parity_scenes::replay();
    for (width, height) in sizes {
        let (view, win) = window(cx, Page::Chat);
        win.simulate_resize(size(px(width as f32), px(height as f32)));
        win.update(|w, app| {
            view.update(app, |ui, cx| {
                parity_scenes::load(&mut ui.s, &fixture, "recent");
                ui.sync(w, cx)
            })
        });
        win.run_until_parked();
        let reference: V = parity_scenes::measurement(&dir, width, "engine-active");
        let events = reference["events"].as_array().unwrap();
        let start = events.iter().rposition(|e| e["click"] == "[data-chat=demo]").unwrap();
        let mut servers = false;
        for event in &events[start..] {
            if let Some(input) = event["input"].as_str() {
                win.simulate_input(input);
                win.run_until_parked();
                win.update(|_, app| assert_eq!(view.read(app).s.field("rename"), input));
                continue;
            }
            let position = point(px(event["x"].as_f64().unwrap() as f32), px(event["y"].as_f64().unwrap() as f32));
            win.simulate_mouse_move(position, None, Default::default());
            win.run_until_parked();
            let Some(sel) = event["click"].as_str() else { continue };
            win.simulate_click(position, Default::default());
            win.run_until_parked();
            win.update(|_, app| {
                let s = &view.read(app).s;
                match sel {
                    "[data-chat=demo]" => assert_eq!(s.chat.id, "demo"),
                    "[data-cmenu=demo]" => assert_eq!(s.modal.as_deref(), Some("chat-options")),
                    "[data-ren]" => assert_eq!(s.modal.as_deref(), Some("rename-chat")),
                    "[data-del]" => assert_eq!(s.modal.as_deref(), Some("delete-chat")),
                    "[data-dno]" => assert!(s.modal.is_none()),
                    ".shead [data-side]" => assert!(s.side_off),
                    ".topside" => assert!(!s.side_off),
                    "#machine" => {
                        servers = !servers;
                        assert_eq!(s.menu, servers)
                    }
                    "[data-go=models]" => assert_eq!(s.page, Page::Models),
                    "[data-go=engine]" => assert_eq!(s.page, Page::Engine),
                    _ => panic!("Unexpected event {sel}"),
                }
                assert!(!s.outbox.iter().any(|r| matches!(r["args"][0].as_str(), Some("DELETE" | "PATCH"))));
            });
        }
        win.simulate_click(point(px(230.), px(height as f32 - 34.)), Default::default());
        win.run_until_parked();
        win.update(|_, app| assert_eq!(view.read(app).s.page, Page::Settings));
    }
}

#[gpui::test]
fn keyboard_opens_the_history_popover_and_rename_stays_on_the_original_chat(cx: &mut TestAppContext) {
    let (view, win) = window(cx, Page::Chat);
    win.simulate_resize(size(px(1360.), px(860.)));
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            projects(&mut ui.s, 1);
            ui.s.chat.id = "current".into();
            ui.s.chat.title = "Open chat".into();
            ui.sync(w, cx);
        })
    });
    win.run_until_parked();
    // Hide, New chat, Models, Engine, Add a folder, the project and its three dots, then the chat and its own.
    win.simulate_keystrokes("tab tab tab tab tab tab tab tab tab");
    let activate = |win: &mut gpui::VisualTestContext| {
        win.simulate_keystrokes("enter");
        win.simulate_event(gpui::KeyUpEvent { keystroke: gpui::Keystroke::parse("enter").unwrap() });
        win.run_until_parked();
    };
    activate(win);
    win.update(|_, app| assert_eq!(view.read(app).s.modal.as_deref(), Some("chat-options")));
    activate(win);
    win.update(|_, app| assert_eq!(view.read(app).s.modal.as_deref(), Some("rename-chat")));
    win.simulate_input("New");
    win.simulate_keystrokes("tab shift-tab enter");
    win.update(|_, app| {
        let s = &view.read(app).s;
        assert_eq!(s.chat.id, "current");
        assert!(s.modal.is_none());
        assert_eq!(s.outbox.len(), 1);
        assert_eq!(s.outbox[0]["args"], json!(["PATCH","/a/v1/chats/0",{"title":"New"}]));
    });
}

#[gpui::test]
fn add_server_and_local_are_separate_actions_and_clicks_do_not_leak_through(cx: &mut TestAppContext) {
    for local in [false, true] {
        let (view, win) = window(cx, Page::Chat);
        win.simulate_resize(size(px(1000.), px(680.)));
        win.update(|w, app| {
            view.update(app, |ui, cx| {
                ui.s.machine = json!({"id":"one","name":"Studio"});
                ui.s.machines = json!([ui.s.machine]);
                ui.s.gpu_here = true;
                projects(&mut ui.s, 12);
                ui.sync(w, cx)
            })
        });
        win.run_until_parked();
        win.simulate_click(point(px(128.), px(642.)), Default::default());
        win.run_until_parked();
        win.simulate_click(point(px(65.), px(if local { 557. } else { 596. })), Default::default());
        win.run_until_parked();
        win.update(|_, app| {
            let s = &view.read(app).s;
            assert!(!s.menu);
            assert_eq!(s.page, if local { Page::Checking } else { Page::Machines });
            assert!(!s.outbox.iter().any(|r| r["channel"] == "agent:request"));
            assert_eq!(s.outbox.iter().any(|r| r["channel"] == "pair:local"), local);
        });
    }
}

#[gpui::test]
fn history_menu_at_the_last_visible_row_is_clickable_over_the_footer(cx: &mut TestAppContext) {
    let (view, win) = window(cx, Page::Chat);
    win.simulate_resize(size(px(1000.), px(680.)));
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            projects(&mut ui.s, 32);
            ui.s.toggle_whole(0);
            ui.sync(w, cx)
        })
    });
    win.run_until_parked();
    let dots = point(px(232.), px(612.));
    win.simulate_mouse_move(dots, None, Default::default());
    win.simulate_click(dots, Default::default());
    win.run_until_parked();
    let menu = win.debug_bounds("chat-menu").expect("open on the last visible row");
    assert!(menu.top() < dots.y && menu.bottom() <= px(680.), "{menu:?}");
    win.simulate_click(point(px(118.), menu.bottom() - px(22.)), Default::default());
    win.run_until_parked();
    win.update(|_, app| {
        let s = &view.read(app).s;
        assert!(!s.menu);
        assert_eq!(s.modal.as_deref(), Some("delete-chat"));
        assert_eq!(s.data("selected-chat")["id"], "9");
        assert!(s.outbox.is_empty());
    });
    win.simulate_keystrokes("escape");
    win.update(|_, app| assert!(view.read(app).s.outbox.is_empty()));
}

#[gpui::test]
fn a_project_folds_shows_more_and_keeps_the_open_chat_in_sight(cx: &mut TestAppContext) {
    let (view, win) = window(cx, Page::Chat);
    win.simulate_resize(size(px(1280.), px(800.)));
    edit(&view, win, |s| {
        projects(s, 9);
        s.chat.id = "8".into();
    });
    let drawn = |win: &mut VisualTestContext, id: &str| {
        win.debug_bounds(Box::leak(format!("chat-{id}").into_boxed_str())).is_some()
    };
    for (id, shown) in [("0", true), ("4", true), ("5", false), ("7", false), ("8", true), ("solo", true)] {
        assert_eq!(drawn(win, id), shown, "{id}");
    }
    let more = |win: &mut VisualTestContext| {
        let last = win.debug_bounds("chat-8").unwrap();
        win.simulate_click(point(last.center().x, last.bottom() + px(20.)), Default::default());
        win.run_until_parked();
    };
    more(win);
    assert!(drawn(win, "5") && drawn(win, "7"));
    more(win);
    assert!(!drawn(win, "5"));
    click(win, "project-f-one");
    assert!(!drawn(win, "0") && !drawn(win, "8") && drawn(win, "solo"));
    // a message sent here, or the chat opened again, shows where it is
    edit(&view, win, |s| s.unfold_for(&json!({"path":"/work/one"})));
    assert!(drawn(win, "8"));
}

#[gpui::test]
fn the_project_menu_starts_a_chat_there_and_removes_it_after_a_question(cx: &mut TestAppContext) {
    let (view, win) = window(cx, Page::Models);
    win.simulate_resize(size(px(1280.), px(800.)));
    edit(&view, win, |s| {
        projects(s, 3);
        s.chat.id = "0".into();
        s.chat.folder = list(&s.folders)[0].clone();
    });
    let menu = |win: &mut VisualTestContext, id: &'static str| {
        let at = win.debug_bounds(id).unwrap();
        let dots = point(at.right() - px(18.), at.center().y);
        win.simulate_mouse_move(dots, None, Default::default());
        win.simulate_click(dots, Default::default());
        win.run_until_parked();
    };
    menu(win, "project-f-two");
    click(win, "new-chat-here");
    win.update(|_, app| {
        let s = &view.read(app).s;
        assert_eq!((s.page, s.chat.id.as_str(), &s.chat.folder["id"]), (Page::Chat, "", &json!("f-two")));
        assert!(s.modal.is_none());
    });
    // hiding the sidebar takes its menu along
    menu(win, "project-f-one");
    edit(&view, win, |s| s.toggle_sidebar());
    win.update(|_, app| assert!(view.read(app).s.modal.is_none()));
    edit(&view, win, |s| {
        s.toggle_sidebar();
        s.agent_event(&json!({"type":"status","chat":"1","seq":4,"streaming":true,"waiting":true}));
        s.outbox.clear();
    });
    menu(win, "project-f-one");
    click(win, "remove-project");
    assert!(win.debug_bounds("chat-dialog").is_some());
    win.update(|_, app| {
        let s = &view.read(app).s;
        assert_eq!(s.project_chats(s.selected_project().unwrap()), (3, 1));
        assert!(s.outbox.is_empty());
    });
    win.simulate_keystrokes("escape");
    win.update(|_, app| assert!(view.read(app).s.modal.is_none() && view.read(app).s.outbox.is_empty()));
    menu(win, "project-f-one");
    click(win, "remove-project");
    // the button that removes has the focus, as when a chat is deleted
    enter(win);
    win.update(|_, app| {
        let s = &view.read(app).s;
        assert!(s.modal.is_none());
        assert_eq!(s.outbox.len(), 1);
        assert_eq!(s.outbox[0]["args"], json!(["DELETE", "/a/v1/folders/f-one"]));
    });
}

#[gpui::test]
fn the_keyboard_reaches_projects_and_their_menu(cx: &mut TestAppContext) {
    let (view, win) = window(cx, Page::Chat);
    win.simulate_resize(size(px(1360.), px(860.)));
    edit(&view, win, |s| projects(s, 1));
    // Hide, New chat, Models, Engine, Add a folder, then the first project
    win.simulate_keystrokes("tab tab tab tab tab tab");
    enter(win);
    assert!(win.debug_bounds("chat-0").is_none(), "folded");
    enter(win);
    assert!(win.debug_bounds("chat-0").is_some());
    win.simulate_keystrokes("tab");
    enter(win);
    win.update(|_, app| assert_eq!(view.read(app).s.modal.as_deref(), Some("project-options")));
    win.simulate_keystrokes("tab");
    enter(win);
    win.update(|_, app| assert_eq!(view.read(app).s.modal.as_deref(), Some("remove-project")));
    win.simulate_keystrokes("tab");
    enter(win);
    win.update(|_, app| {
        let s = &view.read(app).s;
        assert!(s.modal.is_none() && s.outbox.is_empty(), "Cancel");
    });
}

#[gpui::test]
fn a_new_chat_names_its_project_in_the_composer_until_it_begins(cx: &mut TestAppContext) {
    let (view, win) = window(cx, Page::Chat);
    win.simulate_resize(size(px(1280.), px(800.)));
    edit(&view, win, |s| projects(s, 2));
    win.simulate_click(point(px(100.), px(74.)), Default::default());
    win.run_until_parked();
    win.simulate_input("half a thought");
    win.update(|_, app| assert_eq!(view.read(app).s.chat.folder["id"], "f-one", "the newest chat's"));
    click(win, "menu-project-menu");
    click(win, "choose-f-two");
    win.update(|_, app| {
        let s = &view.read(app).s;
        assert_eq!(s.chat.folder["id"], "f-two");
        assert_eq!(s.field("message"), "half a thought");
        assert!(s.modal.is_none());
    });
    click(win, "menu-project-menu");
    click(win, "add-project-here");
    win.update(|_, app| assert_eq!(view.read(app).s.modal.as_deref(), Some("project")));
    win.simulate_keystrokes("escape");
    edit(&view, win, |s| s.chat.turns = vec![json!({"role":"user","content":"hi"})]);
    assert!(win.debug_bounds("menu-project-menu").is_none());
}

#[gpui::test]
fn without_projects_the_first_folder_is_asked_for(cx: &mut TestAppContext) {
    let (view, win) = window(cx, Page::Chat);
    win.simulate_resize(size(px(1000.), px(680.)));
    // nothing is offered before the Agent has answered
    assert!(win.debug_bounds("pick-first").is_none());
    edit(&view, win, |s| {
        s.set_chats(json!([]));
        s.set_folders(json!([]));
    });
    assert!(win.debug_bounds("menu-project-menu").is_none());
    for name in ["pick-first", "add-project"] {
        click(win, name);
        win.update(|_, app| assert_eq!(view.read(app).s.modal.as_deref(), Some("project"), "{name}"));
        win.simulate_keystrokes("escape");
        win.run_until_parked();
    }
}

fn draws(win: &mut VisualTestContext, ms: u64) -> usize {
    frames::take();
    for _ in 0..ms / 10 {
        win.background_executor.advance_clock(std::time::Duration::from_millis(10));
        win.run_until_parked();
    }
    frames::take().2.get("draws").copied().unwrap_or_default()
}

#[gpui::test]
fn a_hexagon_that_moves_draws_twenty_times_a_second_and_background_text_never(cx: &mut TestAppContext) {
    let (view, win) = window(cx, Page::Chat);
    win.simulate_resize(size(px(1280.), px(800.)));
    edit(&view, win, |s| {
        projects(s, 3);
        s.outbox.clear();
    });
    let event = |win: &mut VisualTestContext, data: V| {
        win.update(|w, app| {
            view.update(app, |ui, cx| {
                ui.receive_packet(json!({"event":"agent:event","data":data}), w, cx);
                ui.s.outbox.clear();
            })
        });
        win.run_until_parked();
    };
    let turns = |seq: u64, waiting: bool| {
        json!({"type":"turns","chat":"0","seq":seq,"from":0,"len":1,"turns":[{"role":"assistant","content":"text"}],
            "streaming":true,"waiting":waiting})
    };
    assert_eq!(draws(win, 1000), 0, "nothing moves");
    event(win, json!({"type":"status","chat":"0","seq":1,"streaming":true,"waiting":false}));
    assert!(win.debug_bounds("mark-chat-0").is_some());
    for (marks, state) in [("one loader", 2), ("a loader and a pulse", 3)] {
        event(
            win,
            json!({"type":"status","chat":(state - 2).to_string(),"seq":state,"streaming":true,"waiting":state == 3}),
        );
        let drawn = draws(win, 1000);
        assert!((17..=21).contains(&drawn), "{marks}: {drawn} draws in a second");
    }
    // folded, their project says it; with the sidebar hidden nothing moves at all
    edit(&view, win, |s| s.toggle_fold(0));
    assert!(win.debug_bounds("mark-project-f-one").is_some());
    edit(&view, win, |s| s.toggle_sidebar());
    draws(win, 100);
    assert_eq!(draws(win, 1000), 0, "hidden");
    // the text of a chat that is not open draws nothing, what its row says draws once
    frames::take();
    for seq in 3..40 {
        event(win, turns(seq, false));
    }
    assert_eq!(frames::take().2.get("draws"), None);
    event(win, turns(40, true));
    assert_eq!(frames::take().2.get("draws"), Some(&1));
    win.update(|_, app| assert_eq!(view.read(app).s.chat_mark("0"), Some(basalt_desktop::groups::Mark::Waiting)));
}

#[gpui::test]
fn a_long_project_name_leaves_the_send_button_in_the_composer(cx: &mut TestAppContext) {
    let (view, win) = window(cx, Page::Chat);
    edit(&view, win, |s| {
        let name = "a-project-with-a-name-that-is-longer-than-any-composer-would-ever-be-wide";
        s.set_folders(json!([{"id":"long","name":name,"path":format!("/work/{name}")}]));
        s.set_chats(json!([]));
    });
    for panel in [Panel::Closed, Panel::Salty] {
        for (width, height) in [(1280., 800.), (960., 640.)] {
            win.simulate_resize(size(px(width), px(height)));
            edit(&view, win, |s| s.panel = panel);
            let composer = win.debug_bounds("chat-composer").unwrap();
            for name in ["send", "menu-project-menu", "menu-mode", "thinking-toggle"] {
                let Some(part) = win.debug_bounds(name) else { continue };
                assert!(
                    composer.contains(&part.origin) && composer.contains(&part.bottom_right()),
                    "{name} at {width}"
                );
            }
        }
    }
}

#[gpui::test]
fn thinking_turns_on_and_off_in_place_by_click_and_by_key(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("composer.json");
    let (view, win) = window(cx, Page::Chat);
    win.simulate_resize(size(px(1280.), px(800.)));
    edit(&view, win, |s| {
        s.load_composer(file.clone());
        projects(s, 1);
        s.server = json!({"state":"running"});
        s.frame = json!({"models":[{"id":"plain","status":{"value":"loaded"}}]});
    });
    let stored = || serde_json::from_slice::<V>(&std::fs::read(&file).unwrap()).unwrap()["thinking"]["plain"].clone();
    let places = |win: &mut VisualTestContext| {
        ["thinking-toggle", "menu-mode", "send"].map(|name| win.debug_bounds(name).unwrap())
    };
    let on = places(win);
    for value in ["off", "on"] {
        click(win, "thinking-toggle");
        assert_eq!(stored(), value);
        assert_eq!(places(win), on, "nothing moves when it is {value}");
    }
    // the last focus stop of the window; it keeps the focus, so another key turns it back
    win.update(|w, app| view.update(app, |ui, cx| ui.focus.focus(w, cx)));
    win.simulate_keystrokes("shift-tab");
    for (key, value) in [("enter", "off"), ("space", "on"), ("space", "off")] {
        win.simulate_keystrokes(key);
        win.simulate_event(gpui::KeyUpEvent { keystroke: gpui::Keystroke::parse(key).unwrap() });
        win.run_until_parked();
        assert_eq!(stored(), value, "{key}");
        assert_eq!(places(win), on);
    }
    // a model with levels keeps its menu, one without a choice shows nothing
    edit(&view, win, |s| {
        s.frame["models"][0]["reasoning"] = json!({"supported_efforts":["low","high"],"default_effort":"high"})
    });
    assert!(win.debug_bounds("thinking-toggle").is_none() && win.debug_bounds("menu-think").is_some());
    edit(&view, win, |s| s.frame["models"][0]["reasoning"] = json!({"default_effort":null}));
    assert!(win.debug_bounds("thinking-toggle").is_none() && win.debug_bounds("menu-think").is_none());
}

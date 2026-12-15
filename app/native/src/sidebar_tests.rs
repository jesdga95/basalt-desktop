use super::{Page, Panel, State, V, json, parity_scenes, window_tests::window};
use gpui::{TestAppContext, point, px, size};

#[test]
fn chat_edits_require_confirmation_and_target_only_the_named_chat() {
    let mut s = State::default();
    s.go(Page::Chat);
    s.chats = json!([{"id":"test 1","title":"Selected"},{"id":"other","title":"Other"}]);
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
        assert!(s.outbox.iter().any(|r| r["args"][1] == "/a/v1/chats"));
    }
}

#[gpui::test]
fn sidebar_menus_toggle_dismiss_and_leave_the_right_panel_open(cx: &mut TestAppContext) {
    let (view, win) = window(cx, Page::Chat);
    win.simulate_resize(size(px(1360.), px(860.)));
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.chats = json!([{"id":"abc","title":"One","updated":chrono::Local::now().timestamp_millis()}]);
            ui.s.machine = json!({"id":"a","name":"One"});
            ui.s.machines = json!([ui.s.machine,{"id":"b","name":"Two"}]);
            ui.s.panel = Panel::Salty;
            ui.sync(w, cx)
        })
    });
    win.run_until_parked();
    let dots = point(px(232.), px(233.));
    let machine = point(px(86.), px(820.));
    win.simulate_mouse_move(dots, None, Default::default());
    for open in [true, false, true] {
        win.simulate_click(dots, Default::default());
        win.run_until_parked();
        win.update(|_, cx| assert_eq!(view.read(cx).s.modal.as_deref(), open.then_some("chat-options")));
    }
    win.simulate_keystrokes("tab tab enter");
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
#[ignore = "Requires measured Electron controls from the visual comparison runner"]
fn replay_sidebar(cx: &mut TestAppContext) {
    let dir = std::path::PathBuf::from(std::env::var_os("PARITY_DIR").unwrap());
    let sizes: Vec<(u32, u32)> = serde_json::from_str(&std::env::var("PARITY_SIZES").unwrap()).unwrap();
    let fixture = parity_scenes::fixture(&dir);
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
        let reference: V =
            serde_json::from_slice(&std::fs::read(dir.join(format!("{width}-engine-active-electron.json"))).unwrap())
                .unwrap();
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
            ui.s.chats = json!([{"id":"past","title":"Previous","updated":chrono::Local::now().timestamp_millis()}]);
            ui.s.chat.id = "current".into();
            ui.s.chat.title = "Open chat".into();
            ui.sync(w, cx);
        })
    });
    win.run_until_parked();
    // Hide, New chat, Models, Engine, the history title, then its three dots.
    win.simulate_keystrokes("tab tab tab tab tab tab");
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
        assert_eq!(s.outbox[0]["args"], json!(["PATCH","/a/v1/chats/past",{"title":"New"}]));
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
                ui.s.chats = V::Array((0..12).map(|i| json!({"title":"Review","id":i.to_string()})).collect());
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
            ui.s.chats = V::Array((0..32).map(|i| json!({"title":format!("Item {i}"),"id":i.to_string()})).collect());
            ui.sync(w, cx)
        })
    });
    win.run_until_parked();
    let dots = point(px(232.), px(605.));
    win.simulate_mouse_move(dots, None, Default::default());
    win.simulate_click(dots, Default::default());
    win.run_until_parked();
    let menu = win.debug_bounds("chat-menu").expect("open on the last visible row");
    assert!((menu.top() - px(580.)).abs() <= px(1.));
    assert!(menu.bottom() <= px(680.));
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

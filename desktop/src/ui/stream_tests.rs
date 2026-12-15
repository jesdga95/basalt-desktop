use super::{Desktop, Page, Panel, V, json, parity_scenes::long_chat, window_tests::window};
use gpui::{Entity, ScrollDelta, ScrollWheelEvent, TestAppContext, VisualTestContext, point, px, size};
use std::time::Duration;

fn wheel(win: &mut VisualTestContext, delta: f32) {
    let position = win.debug_bounds("chat-composer").unwrap().center();
    let position = point(position.x, px(200.));
    win.simulate_mouse_move(position, None, Default::default());
    win.simulate_event(ScrollWheelEvent {
        position,
        delta: ScrollDelta::Pixels(point(px(0.), px(delta))),
        ..Default::default()
    });
    win.run_until_parked();
}

fn assert_bottom(win: &mut VisualTestContext) {
    let composer = win.debug_bounds("chat-composer").unwrap();
    let last = win.debug_bounds("chat-last").unwrap();
    let stack = win.debug_bounds("chat-stack").unwrap();
    assert!((last.bottom() - stack.bottom()).abs() <= px(1.), "last {last:?} stack {stack:?}");
    assert!((composer.top() - last.bottom() - px(12.)).abs() <= px(1.), "last {last:?} composer {composer:?}");
}

#[gpui::test]
fn scroll_reaches_last_line_after_toggling_files_and_resizing(cx: &mut TestAppContext) {
    let (view, win) = window(cx, Page::Chat);
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.chat.folder = json!({"id":"playground"});
            ui.s.chat.turns = long_chat();
            ui.sync(w, cx);
        })
    });
    for (width, height) in [(1280., 800.), (1000., 680.), (1480., 850.)] {
        win.simulate_resize(size(px(width), px(height)));
        for (panel, hidden) in
            [(Panel::Closed, false), (Panel::Files, false), (Panel::Closed, true), (Panel::Closed, false)]
        {
            win.update(|w, app| {
                view.update(app, |ui, cx| {
                    ui.s.panel = panel;
                    ui.s.side_off = hidden;
                    ui.sync(w, cx);
                })
            });
            win.run_until_parked();
            assert_bottom(win);
            wheel(win, 180.);
            assert!(win.debug_bounds("chat-last").unwrap().bottom() > win.debug_bounds("chat-composer").unwrap().top());
            wheel(win, -10000.);
            assert_bottom(win);
            let actions = win.debug_bounds("chat-last-actions").unwrap();
            assert_eq!(actions.bottom(), win.debug_bounds("chat-last").unwrap().bottom());
        }
    }
}

fn start(view: &Entity<Desktop>, win: &mut VisualTestContext) {
    win.simulate_resize(size(px(1280.), px(800.)));
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.chat.folder = json!({"id":"playground"});
            ui.s.chat.id = "abc".into();
            ui.s.chat.streaming = true;
            ui.s.chat.turns = vec![json!({"role":"user","content":"Explain the picture."})];
            ui.sync(w, cx);
        })
    });
}

fn patch(from: usize, turns: Vec<V>) -> V {
    json!({"event":"agent:event","data":{"chat":"abc","type":"turns","from":from,"len":from+turns.len(),"turns":turns}})
}
fn status() -> V {
    json!({"event":"agent:event","data":{"chat":"abc","type":"status","streaming":false}})
}

fn frame(view: &Entity<Desktop>, win: &mut VisualTestContext, packet: V) {
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.receive_packet(packet, w, cx);
            // The GPUI test window has no display link.
            ui.present_stream(w, cx);
        })
    });
    win.run_until_parked();
}

fn advance(win: &mut VisualTestContext, ms: u64) {
    win.background_executor.advance_clock(Duration::from_millis(ms));
    win.run_until_parked();
}

#[gpui::test]
fn short_tool_preamble_never_appears_as_an_answer_and_final_status_flushes(cx: &mut TestAppContext) {
    let (view, win) = window(cx, Page::Chat);
    start(&view, win);
    frame(&view, win, patch(1, vec![json!({"role":"assistant","content":"Let me check."})]));
    advance(win, 100);
    assert!(win.debug_bounds("chat-last").is_none());
    frame(
        &view,
        win,
        patch(
            1,
            vec![
                json!({"role":"assistant","content":"Let me check.","tool_calls":[{"id":"r","function":{"name":"read"}}]}),
                json!({"role":"tool","tool_call_id":"r","content":"ok"}),
                json!({"role":"assistant","content":"Done."}),
            ],
        ),
    );
    advance(win, 80);
    assert!(win.debug_bounds("chat-last").is_none());
    assert!(win.debug_bounds("activity-header").is_some());
    frame(&view, win, status());
    assert!(win.debug_bounds("chat-last").is_some());
    win.update(|_, app| {
        let ui = view.read(app);
        assert_eq!(ui.s.chat.turns[3]["content"], "Done.");
        assert!(!ui.streams[0].waiting(3));
        assert!(!ui.streams[0].replies.borrow().contains_key(&1));
    });
}

#[gpui::test]
fn rapid_patches_share_a_frame_and_do_not_steal_scroll(cx: &mut TestAppContext) {
    let (view, win) = window(cx, Page::Chat);
    start(&view, win);
    let mut text = String::new();
    // Each display tick collects a burst. The first-character deadline must
    // stay fixed even when another patch arrives before every frame.
    for tick in 0..24 {
        win.update(|w, app| {
            view.update(app, |ui, cx| {
                for chunk in 1..=10 {
                    text.push_str("word ");
                    if tick % 2 == 1 && chunk == 10 {
                        text.push_str("\n\n");
                    }
                    let event = patch(1, vec![json!({"role":"assistant","content":text})]);
                    ui.receive_packet(event, w, cx);
                    assert!(ui.frame_pending);
                }
                assert_eq!(ui.s.chat.turns[1]["content"], text);
                ui.present_stream(w, cx);
                assert!(!ui.frame_pending);
            })
        });
        advance(win, 20);
        assert_eq!(win.debug_bounds("chat-last").is_some(), tick >= 7);
    }
    let mut turns = long_chat();
    turns.last_mut().unwrap()["content"] = json!(text);
    frame(&view, win, patch(0, turns));
    advance(win, 160);
    assert_bottom(win);
    for panel in [Panel::Files, Panel::Closed] {
        win.update(|w, app| {
            view.update(app, |ui, cx| {
                ui.s.panel = panel;
                ui.sync(w, cx);
            })
        });
        win.run_until_parked();
        assert_bottom(win);
    }
    let composer = win.debug_bounds("chat-composer").unwrap();
    wheel(win, 24.);
    let top = win.debug_bounds("chat-stack").unwrap().top();
    let next = format!("{text}\n\nMore text on another line.");
    frame(&view, win, patch(11, vec![json!({"role":"assistant","content":next})]));
    assert_eq!(top, win.debug_bounds("chat-stack").unwrap().top());
    wheel(win, -10000.);
    assert_bottom(win);
    let last = win.debug_bounds("chat-last").unwrap();
    frame(&view, win, status());
    assert_bottom(win);
    assert_eq!(last, win.debug_bounds("chat-last").unwrap());
    assert_eq!(composer, win.debug_bounds("chat-composer").unwrap());
}

#[gpui::test]
fn stop_errors_and_chat_changes_cannot_leave_a_hidden_answer(cx: &mut TestAppContext) {
    let (view, win) = window(cx, Page::Chat);
    start(&view, win);
    for flag in [json!({"stopped":true}), json!({"error":"Connection interrupted"})] {
        frame(&view, win, patch(1, vec![json!({"role":"assistant","content":"Partial"})]));
        assert!(win.debug_bounds("chat-last").is_none());
        let mut turn = flag;
        turn["role"] = json!("assistant");
        turn["content"] = json!("Partial");
        frame(&view, win, patch(1, vec![turn]));
        assert!(win.debug_bounds("chat-last").is_some());
    }
    frame(&view, win, patch(1, vec![json!({"role":"assistant","content":"Old chat"})]));
    advance(win, 100);
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.chat.id = "another".into();
            ui.s.chat.turns[1]["content"] = json!("New chat");
            ui.sync(w, cx);
        })
    });
    win.run_until_parked();
    win.update(|_, app| assert!(view.read(app).streams[0].waiting(1), "new chat starts with its own delay"));
    advance(win, 60);
    win.update(|_, app| assert!(view.read(app).streams[0].waiting(1), "previous chat timer should be inert"));
    // GPUI retains debug selector bounds from earlier frames. Check what
    // actually reached the Markdown renderer for the new conversation.
    win.update(|_, app| assert!(view.read(app).streams[0].replies.borrow().is_empty()));
    advance(win, 100);
    win.update(|_, app| assert!(view.read(app).streams[0].replies.borrow().contains_key(&1)));
    assert!(win.debug_bounds("chat-last").is_some());
}

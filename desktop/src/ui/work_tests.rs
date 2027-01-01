//! A reply at work: its messages stay, its steps are one line, and one click shows them.
use super::{Desktop, Page, V, json, window_tests::window};
use gpui::{Entity, TestAppContext, VisualTestContext, px, size};

fn call(id: &str, name: &str, args: V) -> V {
    json!({"id":id,"function":{"name":name,"arguments":args.to_string()}})
}
fn turns() -> Vec<V> {
    vec![
        json!({"role":"user","content":"Fix it."}),
        json!({"role":"assistant","reasoning":"Look first.","content":"I read the page first.","tool_calls":[
            call("a", "read", json!({"path":"index.html"})), call("b", "edit", json!({"path":"index.html","old":"a","new":"b"}))]}),
        json!({"role":"tool","tool_call_id":"a","content":"<!doctype html>","note":"1 line"}),
        json!({"role":"tool","tool_call_id":"b","content":"Edited.","edit":{"path":"index.html","added":1,"removed":1,"diff":"@@ -1 +1 @@\n-a\n+b\n"}}),
        json!({"role":"assistant","content":"Now the test.","tool_calls":[call("c", "run", json!({"command":"node test.mjs"}))]}),
        json!({"role":"tool","tool_call_id":"c","content":"exit 0","note":"exit 0","command":"node test.mjs","output":"All tests passed."}),
        json!({"role":"assistant","content":"Done."}),
    ]
}
fn show(view: &Entity<Desktop>, win: &mut VisualTestContext, turns: Vec<V>, streaming: bool) {
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.chat.id = "c".into();
            ui.s.chat.folder = json!({"id":"f","name":"demo"});
            ui.s.chat.turns = turns;
            ui.s.chat.streaming = streaming;
            ui.sync(w, cx);
        })
    });
    // text that may only lead up to a call waits a moment
    win.background_executor.advance_clock(std::time::Duration::from_secs(1));
    win.run_until_parked();
}
fn click(win: &mut VisualTestContext, name: &'static str) {
    let at = win.debug_bounds(name).unwrap_or_else(|| panic!("no {name} on screen")).center();
    win.simulate_click(at, Default::default());
    win.run_until_parked();
}

#[gpui::test]
fn one_click_shows_every_step_and_the_next_reply_opens_too(cx: &mut TestAppContext) {
    let (view, win) = window(cx, Page::Chat);
    win.simulate_resize(size(px(1000.), px(900.)));
    show(&view, win, turns(), false);
    assert!(win.debug_bounds("work-summary").is_some());
    assert!(win.debug_bounds("activity-detail").is_none());
    let messages = |win: &mut VisualTestContext| {
        win.update(|_, app| {
            let mut shown: Vec<_> = view.read(app).streams[0].replies.borrow().keys().copied().collect();
            shown.sort();
            shown
        })
    };
    assert_eq!(messages(win), [1, 4, 6], "each message is in the chat without a click");
    click(win, "activity-header");
    assert!(win.debug_bounds("activity-detail").is_some(), "the change and the output are there at once");
    let mut next = turns();
    next.extend(turns());
    next.truncate(turns().len() + 4);
    show(&view, win, next, true);
    win.update(|_, app| {
        let s = &view.read(app).s;
        assert_eq!((s.data("work/false/c/1"), s.data("work/false/c/8")), (&json!(true), &json!(true)));
        assert_eq!(s.data("work/false/c/8/thinking"), false);
    });
}

#[gpui::test]
fn a_message_stays_where_it_is_when_its_steps_begin(cx: &mut TestAppContext) {
    let (view, win) = window(cx, Page::Chat);
    win.simulate_resize(size(px(1000.), px(900.)));
    let mut start = turns();
    start.truncate(4);
    let mut said = start.clone();
    said.push(json!({"role":"assistant","content":"Now the test."}));
    show(&view, win, said, true);
    let end = win.debug_bounds("chat-last").unwrap().top();
    let mut called = turns();
    called.truncate(5);
    show(&view, win, called, true);
    let line = win.debug_bounds("work-status").unwrap();
    // the message has the height of its one line, and the status follows it
    assert!(line.top() > end + px(20.) && line.top() < end + px(50.), "{line:?} after {end:?}");
}

#[gpui::test]
fn a_step_whose_picture_is_missing_says_so(cx: &mut TestAppContext) {
    let (view, win) = window(cx, Page::Chat);
    win.simulate_resize(size(px(1000.), px(900.)));
    let turns = vec![
        json!({"role":"user","content":"Look."}),
        json!({"role":"assistant","content":"","tool_calls":[call("a", "view_image", json!({"path":"a.png"}))]}),
        json!({"role":"tool","tool_call_id":"a","content":"a.png, attached below","note":"9 x 9","image_file":"0.png"}),
        json!({"role":"assistant","content":"Done."}),
    ];
    show(&view, win, turns, false);
    click(win, "activity-header");
    // open the step itself
    win.update(|_, app| {
        view.update(app, |ui, cx| {
            ui.s.cache.insert("work/false/c/1/0".into(), json!(true));
            cx.notify();
        })
    });
    win.run_until_parked();
    assert!(win.debug_bounds("image-missing").is_some());
}

#[gpui::test]
fn the_line_of_a_reply_at_work_says_how_far_a_search_is(cx: &mut TestAppContext) {
    let (view, win) = window(cx, Page::Chat);
    win.simulate_resize(size(px(1000.), px(900.)));
    let search = |note: V| {
        vec![
            json!({"role":"user","content":"Find it."}),
            json!({"role":"assistant","content":"","tool_calls":[call("a", "search", json!({"query":"fog"}))]}),
            json!({"role":"tool","tool_call_id":"a","content":"","note":note}),
        ]
    };
    show(&view, win, search(json!("20 of 300 files")), true);
    assert!(win.debug_bounds("work-status").is_some());
    assert!(win.debug_bounds("work-progress").is_some(), "the steps are closed, so only this line can say it");
    show(&view, win, search(V::Null), true);
    assert!(win.debug_bounds("work-progress").is_none());
}

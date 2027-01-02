use super::super::{Desktop, Page, V, json, window_tests::window};
use gpui::{
    ClipboardItem, Entity, Focusable, Modifiers, MouseButton, MouseDownEvent, Pixels, Point, ScrollDelta, ScrollEvent,
    TestAppContext, VisualTestContext, point, px, size,
};

const REPLY: &str = "\
Some **bold words** and a [link](https://example.org) here.

- one
- two

| Model | Speed |
|---|---|
| Qwen | 96 |

```rust
fn main() {
    run();
}
```

The end.";

fn chat(cx: &mut TestAppContext, turns: Vec<V>) -> (Entity<Desktop>, &mut VisualTestContext) {
    let (view, win) = window(cx, Page::Chat);
    win.simulate_resize(size(px(1280.), px(800.)));
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.chat.id = "c".into();
            ui.s.chat.folder = json!({"id":"work","name":"demo","path":"/work/demo"});
            ui.s.chat.turns = turns;
            ui.sync(w, cx);
        })
    });
    win.run_until_parked();
    (view, win)
}

fn asked(reply: &str) -> Vec<V> {
    vec![json!({"role":"user","content":"What is it?"}), json!({"role":"assistant","content":reply})]
}

/// Where a text that is on screen starts and ends, half way up its row.
fn place(view: &Entity<Desktop>, win: &mut VisualTestContext, text: &str) -> (Point<Pixels>, Point<Pixels>) {
    win.update(|_, app| {
        let s = view.read(app).selecting[0].selection.borrow();
        let (hit, at) = s.hits.iter().find_map(|hit| Some((hit, hit.text.find(text)?))).expect(text);
        let middle = point(px(0.), hit.layout.line_height() / 2.);
        let spot = |at| hit.layout.position_for_index(at).unwrap() + middle;
        (spot(at), spot(at + text.len()))
    })
}

fn drag(win: &mut VisualTestContext, from: Point<Pixels>, to: Point<Pixels>) {
    let none = Modifiers::default();
    win.simulate_mouse_down(from, MouseButton::Left, none);
    win.simulate_mouse_move(from + (to - from) * 0.5, Some(MouseButton::Left), none);
    win.simulate_mouse_move(to, Some(MouseButton::Left), none);
    win.simulate_mouse_up(to, MouseButton::Left, none);
    win.run_until_parked();
}

fn press(win: &mut VisualTestContext, at: Point<Pixels>, click_count: usize, modifiers: Modifiers) {
    win.simulate_event(MouseDownEvent {
        button: MouseButton::Left,
        position: at,
        modifiers,
        click_count,
        first_mouse: false,
    });
}

fn release(win: &mut VisualTestContext, at: Point<Pixels>) {
    win.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
    win.run_until_parked();
}

fn selected(view: &Entity<Desktop>, win: &mut VisualTestContext, markdown: bool) -> String {
    win.update(|_, app| view.update(app, |ui, cx| ui.selected_text(markdown, cx)).unwrap_or_default())
}

fn copied(win: &mut VisualTestContext, keys: &str) -> String {
    win.update(|_, app| app.write_to_clipboard(ClipboardItem::new_string("nothing".into())));
    let main = if cfg!(target_os = "macos") { "cmd" } else { "ctrl" };
    win.simulate_keystrokes(&keys.replace("main", main));
    win.update(|_, app| app.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default())
}

#[gpui::test]
fn a_drag_selects_across_paragraphs_lists_tables_and_code(cx: &mut TestAppContext) {
    let (view, win) = chat(cx, asked(REPLY));
    let from = place(&view, win, "bold").0;
    let to = place(&view, win, "run();").1;
    drag(win, from, to);
    let plain = "bold words and a link here.\n\n- one\n- two\n\nModel\tSpeed\nQwen\t96\n\nfn main() {\n    run();";
    let markdown = "**bold words** and a [link](https://example.org) here.\n\n- one\n- two\n\n| Model | Speed |\n|---|---|\n\
                    | Qwen | 96 |\n\n```rust\nfn main() {\n    run();\n```";
    assert_eq!(copied(win, "main-c"), plain);
    assert_eq!(copied(win, "main-shift-c"), markdown);
    // the other way round takes the same
    drag(win, to, from);
    assert_eq!(selected(&view, win, false), plain);
    // within one code block, the code alone
    let (from, to) = (place(&view, win, "main()").0, place(&view, win, "run()").1);
    drag(win, from, to);
    assert_eq!(selected(&view, win, true), "main() {\n    run()");
    // from the question into the reply
    let (from, to) = (place(&view, win, "is it?").0, place(&view, win, "Some").1);
    drag(win, from, to);
    assert_eq!(selected(&view, win, false), "is it?\n\nSome");
}

#[gpui::test]
fn clicks_take_a_word_then_a_line_and_a_drag_goes_on_by_them(cx: &mut TestAppContext) {
    let (view, win) = chat(cx, asked(REPLY));
    let word = place(&view, win, "words").0 + point(px(12.), px(0.));
    press(win, word, 1, Default::default());
    release(win, word);
    assert_eq!(selected(&view, win, false), "");
    win.update(|w, app| assert!(view.read(app).inputs["message"].read(app).focus_handle(app).is_focused(w)));
    press(win, word, 2, Default::default());
    release(win, word);
    assert_eq!(selected(&view, win, false), "words");
    win.update(|w, app| assert!(view.read(app).selecting[0].focus.is_focused(w), "a click after it is no click"));
    press(win, word, 2, Default::default());
    let to = place(&view, win, "link").0 + point(px(12.), px(0.));
    win.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::default());
    release(win, to);
    assert_eq!(selected(&view, win, false), "words and a link");
    let back = place(&view, win, "Some").0 + point(px(12.), px(0.));
    press(win, word, 2, Default::default());
    win.simulate_mouse_move(back, Some(MouseButton::Left), Modifiers::default());
    release(win, back);
    assert_eq!(selected(&view, win, false), "Some bold words");
    press(win, word, 3, Default::default());
    release(win, word);
    assert_eq!(selected(&view, win, false), "Some bold words and a link here.");
    let line = place(&view, win, "run()").0;
    press(win, line, 3, Default::default());
    release(win, line);
    assert_eq!(selected(&view, win, false), "    run();");
    // with Shift a click moves the end
    let start = place(&view, win, "one").0;
    press(win, start, 1, Default::default());
    release(win, start);
    let end = place(&view, win, "The").1;
    press(win, end, 1, Modifiers::shift());
    release(win, end);
    assert!(selected(&view, win, false).starts_with("- one\n- two\n\nModel"));
    assert!(selected(&view, win, false).ends_with("}\n\nThe"));
}

#[gpui::test]
fn keys_move_the_end_and_typing_goes_to_the_message(cx: &mut TestAppContext) {
    let (view, win) = chat(cx, asked(REPLY));
    let word = place(&view, win, "bold").0 + point(px(3.), px(0.));
    press(win, word, 2, Default::default());
    release(win, word);
    win.simulate_keystrokes("shift-right shift-right shift-right");
    assert_eq!(selected(&view, win, false), "bold wo");
    win.simulate_keystrokes("shift-left");
    assert_eq!(selected(&view, win, false), "bold w");
    win.simulate_keystrokes(if cfg!(target_os = "macos") { "alt-shift-right" } else { "ctrl-shift-right" });
    assert_eq!(selected(&view, win, false), "bold words");
    win.simulate_keystrokes("shift-down");
    assert!(selected(&view, win, false).starts_with("bold words and a link here.\n\n- one"));
    win.simulate_keystrokes("shift-up");
    assert_eq!(selected(&view, win, false), "bold words", "back on the row it came from");
    win.simulate_keystrokes("h i");
    win.update(|w, app| {
        let ui = view.read(app);
        assert_eq!(ui.s.field("message"), "hi");
        assert!(ui.inputs["message"].read(app).focus_handle(app).is_focused(w));
    });
    // nothing is selected in the message, so what is selected in the chat is copied
    assert_eq!(copied(win, "main-c"), "bold words");
    assert_eq!(copied(win, "main-a main-c"), "hi");
    let word = place(&view, win, "bold").0 + point(px(3.), px(0.));
    press(win, word, 2, Default::default());
    release(win, word);
    win.simulate_keystrokes("escape");
    assert_eq!(selected(&view, win, false), "");
}

#[gpui::test]
fn a_link_opens_on_a_click_and_not_after_a_drag(cx: &mut TestAppContext) {
    let (view, win) = chat(cx, asked(REPLY));
    let (from, to) = place(&view, win, "link");
    drag(win, from + point(px(2.), px(0.)), to - point(px(2.), px(0.)));
    assert_eq!(win.opened_url(), None);
    assert!(!selected(&view, win, false).is_empty());
    let middle = from + (to - from) * 0.5;
    press(win, middle, 1, Default::default());
    release(win, middle);
    assert_eq!(win.opened_url().as_deref(), Some("https://example.org"));
}

fn long(turns: usize) -> Vec<V> {
    (0..turns)
        .flat_map(|n| {
            [
                json!({"role":"user","content":format!("Question {n}")}),
                json!({"role":"assistant","content":format!("Answer {n}\n\n{REPLY}")}),
            ]
        })
        .collect()
}

#[gpui::test]
fn a_selection_holds_text_that_is_not_on_screen(cx: &mut TestAppContext) {
    let (view, win) = chat(cx, long(30));
    // a chat opens at its end
    let word = place(&view, win, "Answer 29").0 + point(px(3.), px(0.));
    press(win, word, 2, Default::default());
    release(win, word);
    let scroll = |win: &mut VisualTestContext, by: f32| {
        win.simulate_event(ScrollEvent {
            position: point(px(800.), px(300.)),
            delta: ScrollDelta::Pixels(point(px(0.), px(by))),
            ..Default::default()
        });
        win.run_until_parked();
    };
    scroll(win, 100000.);
    assert_eq!(selected(&view, win, false), "Answer", "scrolled out of the window");
    let start = place(&view, win, "Question 0").0;
    press(win, start, 1, Modifiers::shift());
    release(win, start);
    let text = selected(&view, win, false);
    assert!(text.starts_with("Question 0\n\nAnswer 0\n\nSome bold words"));
    assert!(text.ends_with("The end.\n\nQuestion 29\n\n") || text.ends_with("Question 29"), "{text}");
    win.simulate_keystrokes(if cfg!(target_os = "macos") { "cmd-a" } else { "ctrl-a" });
    let all = selected(&view, win, true);
    assert_eq!(all.matches("| Qwen | 96 |").count(), 30);
    assert!(all.starts_with("Question 0") && all.ends_with("The end."));
}

#[gpui::test]
fn a_drag_past_the_edge_scrolls_until_the_button_is_up(cx: &mut TestAppContext) {
    let (view, win) = chat(cx, long(30));
    let from = place(&view, win, "The end.").1;
    let offset = |win: &mut VisualTestContext| win.update(|_, app| view.read(app).transcripts[0].offset().y);
    let before = offset(win);
    win.simulate_mouse_down(from, MouseButton::Left, Default::default());
    win.simulate_mouse_move(point(from.x, px(-40.)), Some(MouseButton::Left), Default::default());
    let frame = |win: &mut VisualTestContext| {
        win.update(|w, app| w.simulate_next_frame(app));
        win.run_until_parked();
    };
    (0..10).for_each(|_| frame(win));
    assert!(offset(win) > before + px(50.), "{} from {before}", offset(win));
    win.simulate_mouse_up(point(from.x, px(-40.)), MouseButton::Left, Default::default());
    win.run_until_parked();
    let stopped = offset(win);
    (0..3).for_each(|_| frame(win));
    assert_eq!(offset(win), stopped);
    assert!(selected(&view, win, false).ends_with("The end."));
}

#[gpui::test]
fn a_selection_stays_on_its_words_while_the_reply_grows(cx: &mut TestAppContext) {
    let (view, win) = chat(cx, asked("First words.\n\nSecond"));
    let stream = |win: &mut VisualTestContext, text: &str, live: bool| {
        win.update(|w, app| {
            view.update(app, |ui, cx| {
                ui.s.chat.streaming = live;
                ui.s.chat.turns[1]["content"] = json!(text);
                ui.sync(w, cx);
            })
        });
        // a reply shows a moment after it began
        win.executor().advance_clock(std::time::Duration::from_millis(200));
        win.run_until_parked();
    };
    stream(win, "First words.\n\nSecond", true);
    let word = place(&view, win, "Second").0 + point(px(3.), px(0.));
    press(win, word, 2, Default::default());
    release(win, word);
    let mut text = "First words.\n\nSecond".to_owned();
    for n in 0..40 {
        text.push_str(&format!(" and **{n}**\n\n"));
        stream(win, &text, true);
        assert_eq!(selected(&view, win, false), "Second");
    }
    stream(win, &text, false);
    assert_eq!(selected(&view, win, false), "Second");
    // another chat has nothing selected
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.chat.id = "other".into();
            ui.sync(w, cx)
        })
    });
    assert_eq!(selected(&view, win, false), "");
}

/// The end of a growing reply stays in view after a click, and the text stands still while it is selected.
#[gpui::test]
fn a_reply_is_followed_unless_text_is_being_selected(cx: &mut TestAppContext) {
    let (view, win) = chat(cx, long(10));
    let grow = |win: &mut VisualTestContext| {
        win.update(|w, app| {
            view.update(app, |ui, cx| {
                ui.s.chat.streaming = true;
                let last = ui.s.chat.turns.last_mut().unwrap();
                last["content"] = json!(format!("{}\n\nMore.", last["content"].as_str().unwrap()));
                ui.sync(w, cx);
            })
        });
        // the end is reached in the frame after the text has grown
        for _ in 0..3 {
            win.executor().advance_clock(std::time::Duration::from_millis(200));
            win.update(|w, _| w.refresh());
            win.run_until_parked();
        }
    };
    let rest = |win: &mut VisualTestContext| {
        win.update(|_, app| {
            let handle = &view.read(app).transcripts[0];
            handle.max_offset().y + handle.offset().y
        })
    };
    grow(win);
    assert_eq!(rest(win), px(0.));
    let from = place(&view, win, "The end.").0;
    press(win, from, 1, Default::default());
    grow(win);
    release(win, from);
    grow(win);
    assert_eq!(rest(win), px(0.), "a click changes nothing");
    let (from, to) = place(&view, win, "The end.");
    press(win, from, 1, Default::default());
    win.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::default());
    grow(win);
    assert!(rest(win) > px(0.));
    release(win, to);
}

#[gpui::test]
fn the_output_of_a_command_and_an_error_can_be_copied(cx: &mut TestAppContext) {
    let turns = vec![
        json!({"role":"user","content":"Build it."}),
        json!({"role":"assistant","content":"I run it.","tool_calls":[
            {"id":"r","function":{"name":"run","arguments":"{\"command\":\"make\"}"}}]}),
        json!({"role":"tool","tool_call_id":"r","content":"exit 2","command":"make","output":"cc -c a.c\na.c:3: error: no such file\n"}),
        json!({"role":"assistant","content":"It failed.","error":"The engine stopped."}),
    ];
    let (view, win) = chat(cx, turns);
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            for key in ["work/false/c/1", "work/false/c/1/run/1", "work/false/c/1/1"] {
                ui.s.cache.insert(key.into(), json!(true));
            }
            ui.sync(w, cx);
        })
    });
    win.run_until_parked();
    let (from, to) = place(&view, win, "a.c:3: error: no such file");
    drag(win, from, to);
    assert_eq!(selected(&view, win, true), "a.c:3: error: no such file");
    let to = place(&view, win, "The engine stopped.").1;
    drag(win, from, to);
    assert_eq!(selected(&view, win, false), "a.c:3: error: no such file\n\nIt failed.\n\nThe engine stopped.");
}

#[gpui::test]
fn a_right_click_takes_the_word_and_its_menu_copies(cx: &mut TestAppContext) {
    let (view, win) = chat(cx, asked(REPLY));
    let word = place(&view, win, "words").0 + point(px(3.), px(0.));
    let right = |win: &mut VisualTestContext, at| {
        win.simulate_mouse_down(at, MouseButton::Right, Default::default());
        win.simulate_mouse_up(at, MouseButton::Right, Default::default());
        win.run_until_parked();
    };
    right(win, word);
    let click = |win: &mut VisualTestContext, name| {
        let at = win.debug_bounds(name).expect(name).center();
        win.simulate_click(at, Default::default());
        win.run_until_parked();
    };
    click(win, "select-markdown");
    let clipboard = |win: &mut VisualTestContext| win.update(|_, app| app.read_from_clipboard().and_then(|c| c.text()));
    assert_eq!(clipboard(win).as_deref(), Some("**words**"));
    assert_eq!(win.debug_bounds("select-menu"), None);
    // on a selection it leaves the selection
    let (from, to) = (place(&view, win, "bold").0, place(&view, win, "link").1);
    drag(win, from, to);
    right(win, word);
    click(win, "select-copy");
    assert_eq!(clipboard(win).as_deref(), Some("bold words and a link"));
    right(win, word);
    win.simulate_keystrokes("escape");
    assert_eq!(win.debug_bounds("select-menu"), None);
    assert_eq!(selected(&view, win, false), "bold words and a link", "Escape closes the menu alone");
    right(win, word);
    click(win, "select-all");
    assert!(selected(&view, win, false).starts_with("What is it?"));
}

#[gpui::test]
fn the_name_of_a_file_the_project_has_opens_it_at_its_line(cx: &mut TestAppContext) {
    let (view, win) = chat(cx, asked("Look at `src/a.rs:300`, not at src/none.rs:1."));
    let answer = |win: &mut VisualTestContext, route: &str, value: V| {
        win.update(|w, app| {
            view.update(app, |ui, cx| {
                let asked = |p: &&V| p["args"][1].as_str().is_some_and(|path| path.contains(route));
                let id = ui.s.outbox.iter().find(asked).expect(route)["id"].clone();
                ui.s.receive(json!({"id":id,"reply":{"ok":true,"value":value}}));
                ui.sync(w, cx);
            })
        });
        win.run_until_parked();
    };
    let click = |win: &mut VisualTestContext, text: &str| {
        let (from, to) = place(&view, win, text);
        let middle = from + (to - from) * 0.5;
        press(win, middle, 1, Default::default());
        release(win, middle);
    };
    let path = |win: &mut VisualTestContext| win.update(|_, app| view.read(app).s.field("view-path").to_owned());
    click(win, "src/a.rs:300");
    assert_eq!(path(win), "", "not known yet");
    answer(win, "/named", json!({"files":{"src/a.rs":"src/a.rs"}}));
    click(win, "src/none.rs:1");
    assert_eq!(path(win), "");
    click(win, "src/a.rs:300");
    assert_eq!(path(win), "src/a.rs");
    let lines: String = (1..=400).map(|n| format!("let line = {n};\n")).collect();
    answer(win, "/file?", json!({"text":lines}));
    let scrolled = win.update(|_, app| view.read(app).source.read(app).scroll_y());
    assert!(scrolled > px(280. * 21.25) && scrolled < px(299. * 21.25), "{scrolled}");
    assert_eq!(win.opened_url(), None);
}

#[gpui::test]
fn a_drag_selects_the_same_text_at_every_zoom(cx: &mut TestAppContext) {
    let (view, win) = chat(cx, asked(REPLY));
    win.simulate_resize(size(px(2560.), px(1600.)));
    for percent in [80, 125, 200, 100] {
        win.update(|w, app| {
            view.update(app, |ui, cx| {
                ui.s.zoom = basalt_desktop::zoom::Zoom(percent);
                ui.sync(w, cx);
            })
        });
        win.run_until_parked();
        let (from, to) = (place(&view, win, "bold").0, place(&view, win, "run();").1);
        drag(win, from, to);
        let text = selected(&view, win, false);
        assert!(text.starts_with("bold words and a link here.") && text.ends_with("run();"), "{percent}: {text}");
    }
}

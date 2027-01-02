//! The message box in a window: files named with `@`, what Up brings back, long pastes, and the messages that wait.
use super::{Desktop, Page, json, window_tests::window};
use gpui::{ClipboardItem, Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px, size};

const PASTE: &str = if cfg!(target_os = "macos") { "cmd-v" } else { "ctrl-v" };
const UNDO: &str = if cfg!(target_os = "macos") { "cmd-z" } else { "ctrl-z" };

fn chat(cx: &mut TestAppContext) -> (Entity<Desktop>, &mut VisualTestContext) {
    let (view, win) = window(cx, Page::Chat);
    win.simulate_resize(size(px(1000.), px(680.)));
    edit(&view, win, |ui| {
        ui.s.server = json!({"state":"running"});
        ui.s.frame = json!({"models":[{"id":"demo","status":{"value":"loaded"}}]});
        ui.s.chat.id = "a".into();
        ui.s.chat.folder = json!({"id":"f","path":"/work/demo","name":"demo"});
        ui.s.focus = Some("message");
    });
    edit(&view, win, |ui| ui.s.outbox.clear());
    (view, win)
}
fn edit<R>(view: &Entity<Desktop>, win: &mut VisualTestContext, f: impl FnOnce(&mut Desktop) -> R) -> R {
    let r = win.update(|w, app| {
        view.update(app, |ui, cx| {
            let r = f(ui);
            ui.sync(w, cx);
            r
        })
    });
    win.run_until_parked();
    r
}
fn message(view: &Entity<Desktop>, win: &mut VisualTestContext) -> String {
    edit(view, win, |ui| ui.s.field("message").to_owned())
}
fn click(win: &mut VisualTestContext, name: &'static str) {
    let at = win.debug_bounds(name).unwrap_or_else(|| panic!("no {name}")).center();
    win.simulate_click(at, Default::default());
    win.run_until_parked();
}
/// The Agent's answer to the search for files.
fn found(view: &Entity<Desktop>, win: &mut VisualTestContext, files: &[&str]) {
    edit(view, win, |ui| {
        let ask = ui.s.outbox.drain(..).next_back().unwrap();
        assert!(ask["args"][1].as_str().unwrap().starts_with("/a/v1/folders/f/files?q="), "{ask}");
        ui.s.receive(json!({"id":ask["id"],"reply":{"ok":true,"value":{"files":files}}}));
    });
}

#[gpui::test]
fn right_click_edits_the_message_and_escape_dismisses_the_menu(cx: &mut TestAppContext) {
    let (view, win) = chat(cx);
    let open = |win: &mut VisualTestContext| {
        let at = win.debug_bounds("chat-input").unwrap().center();
        win.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
        win.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
        win.run_until_parked();
        assert!(win.debug_bounds("edit-Paste").is_some());
    };
    win.simulate_input("sample");
    open(win);
    click(win, "edit-Select all");
    open(win);
    click(win, "edit-Copy");
    win.update(|_, app| assert_eq!(app.read_from_clipboard().unwrap().text().unwrap(), "sample"));
    open(win);
    click(win, "edit-Cut");
    assert_eq!(message(&view, win), "");
    open(win);
    click(win, "edit-Paste");
    assert_eq!(message(&view, win), "sample");
    open(win);
    win.simulate_keystrokes("escape");
    win.run_until_parked();
    assert!(win.debug_bounds("edit-Paste").is_none());
    assert_eq!(message(&view, win), "sample");
}

#[gpui::test]
fn an_at_offers_files_that_keys_and_clicks_choose(cx: &mut TestAppContext) {
    let (view, win) = chat(cx);
    win.simulate_input("look at @qu");
    found(&view, win, &["src/queue.rs", "src/ui/queue view.rs", "docs/quick.md"]);
    let (list, composer) = (win.debug_bounds("mention-list").unwrap(), win.debug_bounds("chat-composer").unwrap());
    assert!(list.bottom() <= composer.top() && list.left() == composer.left() && list.right() == composer.right());
    win.simulate_keystrokes("down down up enter");
    assert_eq!(message(&view, win), "look at @\"src/ui/queue view.rs\" ");
    assert!(win.debug_bounds("mention-list").is_none());
    assert!(edit(&view, win, |ui| ui.s.outbox.is_empty()), "Enter chose a file and sent nothing");
    win.simulate_keystrokes(UNDO);
    assert_eq!(message(&view, win), "look at @qu");
    win.simulate_keystrokes("backspace backspace backspace");
    win.simulate_input("@");
    found(&view, win, &["a.rs", "b.rs"]);
    click(win, "mention-1");
    assert_eq!(message(&view, win), "look at @b.rs ");
    win.simulate_input("x");
    assert_eq!(message(&view, win), "look at @b.rs x", "the message box kept the focus");
    // Escape closes the list and nothing else; the next Enter sends
    win.simulate_input(" @a");
    found(&view, win, &["a.rs"]);
    win.simulate_keystrokes("escape");
    assert!(win.debug_bounds("mention-list").is_none());
    win.simulate_keystrokes("enter");
    let sent = edit(&view, win, |ui| ui.s.outbox.pop().unwrap());
    assert_eq!(sent["args"][2]["text"], "look at @b.rs x @a");
}

#[gpui::test]
fn a_list_ends_when_the_caret_leaves_the_name(cx: &mut TestAppContext) {
    let (view, win) = chat(cx);
    win.simulate_input("see @a");
    found(&view, win, &["a.rs"]);
    win.simulate_keystrokes("home");
    assert!(win.debug_bounds("mention-list").is_none());
    win.simulate_keystrokes("end");
    win.simulate_input("b");
    found(&view, win, &["ab.rs"]);
    // a click elsewhere closes it too
    win.simulate_click(point(px(600.), px(200.)), Default::default());
    win.run_until_parked();
    assert!(win.debug_bounds("mention-list").is_none());
}

#[gpui::test]
fn up_in_the_empty_box_walks_back_and_an_edit_ends_the_walk(cx: &mut TestAppContext) {
    let (view, win) = chat(cx);
    win.simulate_keystrokes("up");
    assert_eq!(message(&view, win), "");
    edit(&view, win, |ui| {
        ui.s.chat.turns = vec![
            json!({"role":"user","content":"first"}),
            json!({"role":"assistant","content":"reply"}),
            json!({"role":"user","content":"second\nwith two lines"}),
            json!({"role":"assistant","content":"reply"}),
        ]
    });
    win.simulate_keystrokes("up");
    assert_eq!(message(&view, win), "second\nwith two lines");
    // the caret is in the last line: it goes up first
    win.simulate_keystrokes("up");
    assert_eq!(message(&view, win), "second\nwith two lines");
    win.simulate_keystrokes("up");
    assert_eq!(message(&view, win), "first");
    win.simulate_keystrokes("down");
    assert_eq!(message(&view, win), "second\nwith two lines");
    win.simulate_keystrokes("down");
    assert_eq!(message(&view, win), "");
    win.simulate_keystrokes("up !");
    assert_eq!(message(&view, win), "second\nwith two lines!");
    win.simulate_keystrokes("up up down down");
    assert_eq!(message(&view, win), "second\nwith two lines!", "changed, it is the user's own text");
}

#[gpui::test]
fn a_long_paste_is_attached_and_undo_gives_the_text_back(cx: &mut TestAppContext) {
    let (view, win) = chat(cx);
    let long = "line of a log\n".repeat(400);
    let paste = |win: &mut VisualTestContext, value: &str| {
        win.update(|_, app| app.write_to_clipboard(ClipboardItem::new_string(value.into())));
        win.simulate_keystrokes(PASTE);
        win.run_until_parked();
    };
    win.simulate_input("why ");
    paste(win, &long);
    assert_eq!(message(&view, win), "why ");
    assert_eq!(edit(&view, win, |ui| ui.s.chat.files[0]["name"].clone()), "Pasted text.txt");
    assert!(win.debug_bounds("draft-name-false-0").is_some());
    win.simulate_keystrokes(UNDO);
    assert_eq!(message(&view, win), format!("why {long}"));
    assert!(edit(&view, win, |ui| ui.s.chat.files.is_empty()));
    win.simulate_keystrokes(UNDO);
    assert_eq!(message(&view, win), "why ");
    // typing after the paste: Undo is about the typing, the file stays
    paste(win, &long);
    win.simulate_input("x");
    win.simulate_keystrokes(UNDO);
    assert_eq!(message(&view, win), "why ");
    assert_eq!(edit(&view, win, |ui| ui.s.chat.files.len()), 1);
    // up to the limit it is text, and never means never
    paste(win, &"y".repeat(4000));
    assert_eq!(message(&view, win).len(), 4004);
    edit(&view, win, |ui| {
        ui.s.fields.remove("message");
        ui.s.set_long_paste(0)
    });
    paste(win, &long);
    assert_eq!(message(&view, win), long);
}

fn queue(waiting: &[&str], paused: bool) -> serde_json::Value {
    let row = |t: &&str| json!({"id":format!("q_{t}"),"text":t,"files":[],"model":"demo","held":false});
    json!({"type":"queue","chat":"a","streaming":!paused,"queue":waiting.iter().map(row).collect::<Vec<_>>(),
        "paused":paused,"due":null})
}
/// The last message or change to a waiting one. The Agent takes every change, so the next one follows.
fn last(view: &Entity<Desktop>, win: &mut VisualTestContext) -> (String, String, serde_json::Value) {
    let r = edit(view, win, |ui| {
        let mut last = None;
        while !ui.s.outbox.is_empty() {
            for r in std::mem::take(&mut ui.s.outbox) {
                let route = r["args"][1].as_str().unwrap_or_default();
                if route.contains("/queue/") {
                    ui.s.receive(json!({"id":r["id"],"reply":{"ok":true,"value":{}}}));
                } else if !route.ends_with("/send") {
                    continue;
                }
                last = Some(r);
            }
        }
        last.unwrap()
    });
    let word = |i: usize| r["args"][i].as_str().unwrap().to_owned();
    (word(0), word(1).replace("/a/v1/chats/a/", ""), r["args"][2].clone())
}

#[gpui::test]
fn messages_that_wait_are_sent_changed_moved_and_deleted_in_their_rows(cx: &mut TestAppContext) {
    let (view, win) = chat(cx);
    edit(&view, win, |ui| {
        ui.s.chat.streaming = true;
        ui.s.chat.turns = vec![json!({"role":"user","content":"go"}), json!({"role":"assistant","content":"on it"})];
        ui.s.agent_event(&queue(&["one", "two", "three"], false));
    });
    // Enter puts the next one behind them; with words in the box Stop and Send stand side by side
    assert!(win.debug_bounds("stop").is_none());
    win.simulate_input("four");
    let (stop, send) = (win.debug_bounds("stop").unwrap(), win.debug_bounds("send").unwrap());
    assert!(stop.right() <= send.left() && stop.size == send.size);
    win.simulate_keystrokes("enter");
    let (_, path, body) = last(&view, win);
    assert_eq!((path.as_str(), &body["text"]), ("send", &json!("four")));
    let (card, composer) = (win.debug_bounds("queue").unwrap(), win.debug_bounds("chat-composer").unwrap());
    assert!(card.bottom() < composer.top() && card.left() == composer.left() && card.right() == composer.right());

    click(win, "queued-now-1");
    assert_eq!(last(&view, win), ("PATCH".into(), "queue/q_two".into(), json!({"now":true})));
    click(win, "queued-delete-2");
    assert_eq!(last(&view, win).0, "DELETE");
    win.run_until_parked();
    assert!(win.debug_bounds("queued-2").is_none(), "its row is gone");
    edit(&view, win, |ui| ui.s.agent_event(&queue(&["one", "two", "three"], false)));
    // in place, the draft in the message box is not touched
    win.simulate_input("draft");
    click(win, "queued-edit-0");
    assert_eq!(last(&view, win), ("PATCH".into(), "queue/q_one".into(), json!({"held":true})));
    win.simulate_input(" more");
    win.simulate_keystrokes("enter");
    assert_eq!(last(&view, win), ("PATCH".into(), "queue/q_one".into(), json!({"text":"one more","held":false})));
    assert_eq!(message(&view, win), "draft");
    click(win, "queued-edit-0");
    win.simulate_keystrokes("escape");
    assert_eq!(last(&view, win), ("PATCH".into(), "queue/q_one".into(), json!({"held":false})));

    // dragged onto the first row
    let (from, to) = (win.debug_bounds("queued-2").unwrap(), win.debug_bounds("queued-0").unwrap());
    let grab = point(from.left() + px(60.), from.center().y);
    win.simulate_mouse_down(grab, MouseButton::Left, Modifiers::default());
    win.simulate_mouse_move(grab - point(px(0.), px(20.)), MouseButton::Left, Modifiers::default());
    let drop = point(to.left() + px(60.), to.center().y);
    win.simulate_mouse_move(drop, MouseButton::Left, Modifiers::default());
    win.simulate_mouse_up(drop, MouseButton::Left, Modifiers::default());
    win.run_until_parked();
    assert_eq!(last(&view, win), ("PATCH".into(), "queue/q_three".into(), json!({"at":0})));
}

#[gpui::test]
fn many_or_long_messages_scroll_in_the_card_and_never_push_the_message_box_away(cx: &mut TestAppContext) {
    let (view, win) = chat(cx);
    let long = "a very long message ".repeat(60);
    let many: Vec<&str> = std::iter::repeat_n(long.as_str(), 30).collect();
    edit(&view, win, |ui| ui.s.agent_event(&queue(&many, true)));
    for (w, h) in [(1280., 800.), (960., 640.)] {
        win.simulate_resize(size(px(w), px(h)));
        win.run_until_parked();
        let (card, composer) = (win.debug_bounds("queue").unwrap(), win.debug_bounds("chat-composer").unwrap());
        assert!(card.size.height <= px(220.), "{card:?}");
        assert_eq!(composer.bottom(), px(h - 22.));
        let delete = win.debug_bounds("queued-delete-0").unwrap();
        assert!(delete.right() <= card.right(), "the actions stay in sight: {delete:?} {card:?}");
    }
}

use super::super::{Desktop, Page, Panel, State, frames, input};
use super::{At, Buddy, Mood, Place, Root};
use gpui::{
    AppContext as _, Entity, Focusable as _, Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext,
    point, px, size,
};
use serde_json::json;
use std::{cell::Cell, rc::Rc, time::Duration};

/// An open chat in a window that is in front.
fn window(cx: &mut TestAppContext) -> (Entity<Desktop>, Entity<Buddy>, &mut VisualTestContext) {
    cx.update(input::bindings);
    let (root, cx) = cx.add_window_view(|w, cx| {
        let desktop = cx.new(|cx| {
            let mut ui = Desktop::build(w, cx);
            ui.s.go(Page::Chat);
            ui.s.chat.folder = json!({"path":"/work/demo","name":"demo"});
            ui.s.buddy.met = true;
            ui.s.focus = Some("message");
            ui.s.outbox.clear();
            ui.sync(w, cx);
            ui
        });
        Root::new(desktop, w, cx)
    });
    cx.update(|w, _| w.activate_window());
    let (desktop, buddy) = cx.update(|_, app| (root.read(app).desktop.clone(), root.read(app).buddy.clone()));
    pass(cx, 200);
    (desktop, buddy, cx)
}
/// Time passes, one frame after the other.
fn pass(cx: &mut VisualTestContext, ms: u64) {
    for _ in 0..ms / 10 {
        cx.executor().advance_clock(Duration::from_millis(10));
        cx.update(|w, _| w.refresh());
        cx.run_until_parked();
    }
}
/// The middle of him.
fn him(buddy: &Entity<Buddy>, cx: &mut VisualTestContext) -> Point<Pixels> {
    cx.update(|w, app| {
        let (b, scale) = (buddy.read(app), w.scale_factor());
        assert!(b.there());
        point(px(b.x / scale), px((b.y - 20. * b.k as f32) / scale))
    })
}

#[gpui::test]
fn a_click_on_him_opens_the_panel_once_he_is_gone_and_typing_goes_there(cx: &mut TestAppContext) {
    let (desktop, buddy, cx) = window(cx);
    cx.simulate_keystrokes("a");
    let at = him(&buddy, cx);
    cx.simulate_click(at, Modifiers::none());
    cx.simulate_keystrokes("h i");
    cx.update(|_, app| {
        let s = &desktop.read(app).s;
        assert_eq!((s.panel, s.buddy.opening), (Panel::Closed, true));
    });
    pass(cx, 400);
    cx.simulate_keystrokes("!");
    cx.update(|_, app| {
        let s = &desktop.read(app).s;
        assert_eq!((s.panel, s.field("message"), s.field("salty")), (Panel::Salty, "a", "hi!"));
        assert_eq!(buddy.read(app).place, Some(Place::Panel));
    });
}
#[gpui::test]
fn dropped_from_high_up_he_shakes_the_text_field_and_the_caret_stays(cx: &mut TestAppContext) {
    let (desktop, buddy, cx) = window(cx);
    let from = him(&buddy, cx);
    let to = from - point(px(120.), px(300.));
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    pass(cx, 50);
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    let mut most = px(0.);
    for _ in 0..80 {
        pass(cx, 10);
        let push = cx.update(|_, app| buddy.read(app).stage.push.get());
        most = most.max(push.map_or(px(0.), |(_, by)| by));
    }
    assert!((px(2.)..=px(8.)).contains(&most), "{most:?}");
    let landed = him(&buddy, cx);
    assert!((landed.x - to.x).abs() < px(3.) && (landed.y - from.y).abs() < px(3.), "{from:?} {to:?} {landed:?}");
    cx.simulate_keystrokes("o k");
    cx.update(|_, app| {
        let s = &desktop.read(app).s;
        assert_eq!((s.panel, s.field("message")), (Panel::Closed, "ok"));
        assert_eq!(buddy.read(app).stage.push.get(), None);
    });
}
#[gpui::test]
fn only_a_click_beside_him_focuses_the_message_box(cx: &mut TestAppContext) {
    let (desktop, buddy, cx) = window(cx);
    let blur = |cx: &mut VisualTestContext| {
        cx.update(|w, app| w.blur(app));
        cx.run_until_parked();
    };
    let focused = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.update(|w, app| desktop.read(app).inputs["message"].read(app).focus_handle(app).is_focused(w))
    };
    let from = him(&buddy, cx);
    let beside = from - point(px(120.), px(0.));
    // a press on the chat that is let go somewhere else
    cx.simulate_mouse_down(from - point(px(30.), px(0.)), MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(point(px(5.), px(5.)), MouseButton::Left, Modifiers::none());
    blur(cx);
    // picked up, and dropped where that press was
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    for to in [from - point(px(0.), px(200.)), from - point(px(30.), px(0.))] {
        cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
        pass(cx, 50);
    }
    cx.update(|_, app| assert!(buddy.read(app).press.held));
    cx.simulate_mouse_up(from - point(px(30.), px(0.)), MouseButton::Left, Modifiers::none());
    pass(cx, 1500);
    assert!(!focused(cx));
    cx.simulate_click(beside, Modifiers::none());
    assert!(focused(cx));
}
#[gpui::test]
fn asleep_or_in_a_window_behind_others_he_asks_for_no_frames(cx: &mut TestAppContext) {
    let (desktop, buddy, cx) = window(cx);
    let count = Rc::new(Cell::new(0));
    let seen = count.clone();
    cx.update(|_, app| app.observe(&buddy, move |_, _| seen.set(seen.get() + 1)).detach());
    let asked = |cx: &mut VisualTestContext, seconds: u64| {
        count.set(0);
        for _ in 0..seconds * 10 {
            cx.executor().advance_clock(Duration::from_millis(100));
            cx.run_until_parked();
        }
        count.get()
    };
    // the caret blinks by itself
    cx.update(|w, app| w.blur(app));
    cx.run_until_parked();
    frames::take();
    assert!(asked(cx, 300) > 100);
    assert_eq!(frames::take().2.get("draws"), None, "his frames do not draw the rest of the window");
    assert_eq!(cx.update(|_, app| buddy.read(app).mind.mood()), Mood::Sleep);
    assert_eq!(asked(cx, 60), 0);
    let at = him(&buddy, cx);
    cx.simulate_mouse_move(at, None, Modifiers::none());
    // not by a click near him: he may have gone to sleep beside the message box
    cx.update(|w, app| desktop.read(app).inputs["message"].read(app).focus_handle(app).focus(w, app));
    cx.simulate_keystrokes("a");
    assert!(asked(cx, 20) > 0, "typing wakes him");
    cx.deactivate_window();
    asked(cx, 1);
    assert_eq!(asked(cx, 60), 0);
}
#[gpui::test]
fn he_survives_a_tiny_window_a_new_page_and_a_button_let_go_elsewhere(cx: &mut TestAppContext) {
    let (desktop, buddy, cx) = window(cx);
    let from = him(&buddy, cx);
    let to = from - point(px(60.), px(200.));
    // text that is selected across him is no stroke
    for i in 0..60 {
        let at = from + point(px(if i % 2 == 0 { 14. } else { -14. }), px(0.));
        cx.simulate_mouse_move(at, MouseButton::Left, Modifiers::none());
    }
    cx.update(|_, app| assert!(buddy.read(app).press.strokes.is_empty()));
    // held while the window shrinks to less than he needs
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.update(|_, app| assert!(buddy.read(app).press.held));
    let wide = cx.update(|w, _| w.viewport_size());
    cx.simulate_resize(size(px(300.), px(200.)));
    pass(cx, 100);
    cx.simulate_mouse_move(from, None, Modifiers::none());
    pass(cx, 1500);
    cx.update(|_, app| assert!(!buddy.read(app).press.held));
    cx.simulate_resize(wide);
    // another page and back: he simply stands there
    for page in [Page::Settings, Page::Chat] {
        cx.update(|w, app| {
            desktop.update(app, |ui, cx| {
                ui.s.go(page);
                ui.sync(w, cx);
            })
        });
        pass(cx, 100);
    }
    assert!((him(&buddy, cx).y - from.y).abs() < px(3.));
}
/// Changes the state as a click does.
fn change(desktop: &Entity<Desktop>, cx: &mut VisualTestContext, change: impl FnOnce(&mut State)) {
    cx.update(|w, app| {
        desktop.update(app, |ui, cx| {
            change(&mut ui.s);
            ui.sync(w, cx);
        })
    });
}
/// A chat that is longer than the window, which has room beside the text field.
fn fill(desktop: &Entity<Desktop>, cx: &mut VisualTestContext) {
    change(desktop, cx, |s| {
        s.folders = json!([{"id":"demo","path":"/work/demo","name":"demo"}]);
        s.chat.id = "c".into();
        s.chat.turns = (0..20)
            .flat_map(|_| {
                [json!({"role":"user","content":"Next"}), json!({"role":"assistant","content":"One\n\nTwo\n\nThree"})]
            })
            .collect();
    });
    scroll(desktop, cx, true);
}
fn scroll(desktop: &Entity<Desktop>, cx: &mut VisualTestContext, end: bool) {
    cx.update(|_, app| {
        desktop.update(app, |ui, cx| {
            let handle = &ui.transcripts[0];
            if end {
                handle.scroll_to_bottom()
            } else {
                handle.set_offset(point(px(0.), px(0.)))
            }
            cx.notify();
        })
    });
    pass(cx, 10);
}
/// Presses him where he is and pulls: he has to come along.
fn grab(buddy: &Entity<Buddy>, cx: &mut VisualTestContext) {
    let from = him(buddy, cx);
    let to = from - point(px(50.), px(150.));
    cx.simulate_mouse_move(from, None, Modifiers::none());
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    pass(cx, 100);
    let at = him(buddy, cx);
    assert!((at.x - to.x).abs() < px(3.) && (at.y - to.y).abs() < px(30.), "he is at {at:?}, the pointer at {to:?}");
}
fn at(buddy: &Entity<Buddy>, cx: &mut VisualTestContext) -> At {
    cx.update(|_, app| buddy.read(app).at)
}
/// Waits until he is `there` on his way.
fn until(buddy: &Entity<Buddy>, cx: &mut VisualTestContext, there: At) {
    for _ in 0..800 {
        if at(buddy, cx) == there {
            return;
        }
        pass(cx, 10);
    }
    panic!("he is never at {there:?}");
}
#[gpui::test]
fn a_new_chat_while_he_walks_out_from_behind_the_field_leaves_him_in_reach(cx: &mut TestAppContext) {
    let (desktop, buddy, cx) = window(cx);
    cx.simulate_resize(size(px(1500.), px(800.)));
    for walked in [0, 600, 2000] {
        fill(&desktop, cx);
        pass(cx, 5000);
        scroll(&desktop, cx, false);
        until(&buddy, cx, At::Slip);
        pass(cx, walked);
        assert_eq!(at(&buddy, cx), At::Slip);
        change(&desktop, cx, |s| s.new_chat_in("demo"));
        pass(cx, 6000);
        assert_eq!(at(&buddy, cx), At::Edge, "after {walked} ms");
        grab(&buddy, cx);
        cx.simulate_mouse_up(point(px(5.), px(5.)), MouseButton::Left, Modifiers::none());
        pass(cx, 4000);
    }
    // the other way round: he walks back in and the text comes again
    fill(&desktop, cx);
    pass(cx, 5000);
    scroll(&desktop, cx, false);
    until(&buddy, cx, At::Beside);
    scroll(&desktop, cx, true);
    until(&buddy, cx, At::Slip);
    scroll(&desktop, cx, false);
    pass(cx, 6000);
    assert_eq!(at(&buddy, cx), At::Beside);
    grab(&buddy, cx);
}
#[gpui::test]
fn text_that_scrolls_while_he_hops_does_not_leave_him_in_the_air(cx: &mut TestAppContext) {
    let (desktop, buddy, cx) = window(cx);
    cx.simulate_resize(size(px(1500.), px(800.)));
    fill(&desktop, cx);
    pass(cx, 5000);
    cx.update(|_, app| buddy.update(app, |buddy, cx| buddy.play("hop", cx)));
    until(&buddy, cx, At::Air);
    pass(cx, 700);
    scroll(&desktop, cx, false);
    pass(cx, 3000);
    assert_eq!(at(&buddy, cx), At::Beside);
}
#[gpui::test]
fn a_long_draft_in_a_new_chat_does_not_push_him_behind_the_field(cx: &mut TestAppContext) {
    let (desktop, buddy, cx) = window(cx);
    cx.simulate_resize(size(px(960.), px(640.)));
    change(&desktop, cx, |s| {
        s.chat.folder = json!(null);
        s.folders = json!([]);
        s.fields.insert("message", "line\n".repeat(12));
    });
    pass(cx, 3000);
    assert!(cx.update(|_, app| desktop.read(app).transcripts[0].max_offset().y) > px(20.));
    grab(&buddy, cx);
}
#[gpui::test]
fn he_can_be_picked_up_again_as_soon_as_he_has_landed(cx: &mut TestAppContext) {
    let (_, buddy, cx) = window(cx);
    grab(&buddy, cx);
    let hand = him(&buddy, cx);
    cx.simulate_mouse_up(hand, MouseButton::Left, Modifiers::none());
    until(&buddy, cx, At::Edge);
    grab(&buddy, cx);
    // the window goes behind another one while he falls
    let hand = him(&buddy, cx);
    cx.simulate_mouse_up(hand, MouseButton::Left, Modifiers::none());
    pass(cx, 50);
    assert_eq!(at(&buddy, cx), At::Air);
    cx.deactivate_window();
    cx.update(|w, _| w.activate_window());
    pass(cx, 100);
    grab(&buddy, cx);
}
#[gpui::test]
fn zoomed_in_he_is_larger_and_stands_on_the_same_spot(cx: &mut TestAppContext) {
    let (desktop, buddy, cx) = window(cx);
    let (from, small) = (him(&buddy, cx), cx.update(|_, app| buddy.read(app).k));
    let zoom = |cx: &mut VisualTestContext, percent: u32| {
        cx.update(|w, app| {
            desktop.update(app, |ui, cx| {
                ui.s.zoom = basalt_desktop::zoom::Zoom(percent);
                ui.sync(w, cx);
            })
        });
        pass(cx, 100);
    };
    let window = cx.update(|w, _| w.viewport_size());
    cx.simulate_resize(size(window.width * 2., window.height * 2.));
    zoom(cx, 200);
    let to = him(&buddy, cx);
    assert_eq!(cx.update(|_, app| buddy.read(app).k), small * 2);
    assert!((to.x - from.x * 2.).abs() < px(4.) && (to.y - from.y * 2.).abs() < px(4.), "{from:?} {to:?}");
    // he is where the pointer finds him
    cx.simulate_click(to, Modifiers::none());
    pass(cx, 1500);
    cx.update(|_, app| assert_eq!(desktop.read(app).s.panel, Panel::Salty));
    zoom(cx, 100);
}

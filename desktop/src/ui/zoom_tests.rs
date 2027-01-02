use super::{Desktop, Page, Panel, parity_scenes, scroll_tests, window_tests::window, zoom};
use basalt_desktop::{state::ServerTab, zoom::Zoom};
use gpui::{Bounds, Keystroke, Modifiers, Pixels, TestAppContext, VisualTestContext, px, size};
use serde_json::json;
use std::{cell::RefCell, collections::BTreeMap};

type Setup = fn(&mut Desktop);
type Boxes = BTreeMap<String, Bounds<Pixels>>;
thread_local! {
    static SEEN: RefCell<Boxes> = RefCell::default();
}

#[gpui::test]
fn a_sidebar_drag_follows_the_pointer_and_saves_unscaled_width(cx: &mut TestAppContext) {
    use gpui::{MouseButton, point};
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("composer.json");
    let (view, win) = window(cx, Page::Chat);
    win.simulate_resize(size(px(1600.), px(1000.)));
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.load_composer(file.clone());
            ui.s.zoom = Zoom(125);
            ui.sync(w, cx);
        })
    });
    win.run_until_parked();
    let before = win.debug_bounds("sidebar").unwrap().size.width;
    let start = win.debug_bounds("sidebar-resize").unwrap().center();
    let end = start + point(px(100.), px(0.));
    win.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    win.simulate_mouse_move(end, MouseButton::Left, Modifiers::default());
    win.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
    win.run_until_parked();
    let after = win.debug_bounds("sidebar").unwrap().size.width;
    assert_eq!(after - before, px(100.));
    let mut reopened = basalt_desktop::state::State::default();
    reopened.load_composer(file);
    assert_eq!(reopened.sidebar_width, Some(f32::from(after) / 1.25));
}

fn short_chat(ui: &mut Desktop) {
    ui.s.chat.folder = json!({"id":"f1","name":"project","path":"/work/project"});
    ui.s.chat.turns = parity_scenes::long_chat();
}

/// Every named box of a page at `percent`, in a window that is larger by the same factor.
fn boxes(cx: &mut TestAppContext, percent: u32, page: Page, setup: Setup) -> Boxes {
    cx.update(|app| {
        app.set_global(super::LayoutObserver(|name, b| {
            SEEN.with_borrow_mut(|seen| seen.insert(name.into(), b));
        }))
    });
    let (view, win) = window(cx, page);
    let factor = percent as f32 / 100.;
    win.simulate_resize(size(px(1280. * factor), px(800. * factor)));
    win.update(|w, cx| {
        view.update(cx, |ui, cx| {
            setup(ui);
            ui.sync(w, cx);
        })
    });
    win.run_until_parked();
    // rows measured at the first size have to be measured again
    win.update(|w, cx| {
        view.update(cx, |ui, cx| {
            ui.s.zoom = Zoom(percent);
            ui.sync(w, cx);
        })
    });
    win.run_until_parked();
    SEEN.with_borrow_mut(|seen| seen.clear());
    win.update(|w, _| w.refresh());
    win.run_until_parked();
    let seen = SEEN.with_borrow_mut(std::mem::take);
    win.update(|w, cx| {
        view.update(cx, |ui, cx| {
            ui.s.zoom = Zoom::default();
            ui.sync(w, cx);
        })
    });
    seen
}

#[gpui::test]
fn every_page_is_the_same_layout_at_another_size(cx: &mut TestAppContext) {
    let blank: Setup = |_| ();
    let mut pages: Vec<(&str, Page, Setup)> = vec![
        ("welcome", Page::Welcome, blank),
        ("machines", Page::Machines, blank),
        ("address", Page::Address, blank),
        ("ssh", Page::Ssh, blank),
        ("pair", Page::Pair, blank),
        ("engine", Page::Engine, blank),
        ("models", Page::Models, blank),
        ("chat", Page::Chat, scroll_tests::chat),
    ];
    pages.push(("salty", Page::Chat, |ui| {
        ui.s.salty.turns = parity_scenes::long_chat();
        ui.s.panel = Panel::Salty;
    }));
    pages.push(("folded sidebar", Page::Chat, |ui| {
        ui.s.chat.turns = parity_scenes::long_chat();
        ui.s.side_off = true;
    }));
    pages.push(("engine with data", Page::Engine, |ui| {
        ui.s.frame = json!({"experts_map":{"tier":[0,1,2,3,0,1,2,3],"recent":[1,2,3,4,5,6,7,8],"routed":[],"total":64},
            "models":[{"id":"qwen4","status":{"value":"loaded"}}]});
        ui.s.server = json!({"state":"running"});
    }));
    pages.push(("api", Page::Settings, |ui| ui.s.open_tab(ServerTab::Api)));
    pages.push(("about", Page::Settings, |ui| ui.s.open_tab(ServerTab::About)));
    pages.push(("connections", Page::Settings, |ui| ui.s.open_tab(ServerTab::Connections)));
    pages.push(("model list", Page::Models, scroll_tests::models));
    pages.push(("model settings", Page::Models, |ui| {
        scroll_tests::models(ui);
        ui.s.config = json!({"text":json!({"models":[{"model":"/m/1.basalt","alias":"m1"}]}).to_string()});
        ui.s.open_model("m1");
    }));
    pages.push(("files", Page::Chat, |ui| {
        short_chat(ui);
        ui.s.panel = Panel::Files;
        let entries: Vec<_> = (0..90).map(|n| json!({"path":format!("module_{n}.rs"),"dir":false})).collect();
        ui.s.cache.insert("tree".into(), json!({"entries":entries}));
    }));
    pages.push(("open file", Page::Chat, |ui| {
        short_chat(ui);
        ui.s.panel = Panel::Files;
        ui.s.fields.insert("view-path", "src/lib.rs".into());
        ui.s.project.viewer_generation += 1;
        ui.s.cache.insert("viewer".into(), json!({"text":"fn main() {}\n".repeat(200)}));
    }));
    pages.push(("changes", Page::Chat, |ui| {
        short_chat(ui);
        ui.s.panel = Panel::Changes;
        let files: Vec<_> =
            (0..9).map(|n| json!({"path":format!("src/file_{n}.rs"),"code":"M","added":9,"removed":2})).collect();
        ui.s.cache.insert("git".into(), json!({"branch":"main","staged":[],"unstaged":files,"head":true}));
        ui.s.toggle_diff("unstaged", "src/file_1.rs");
        let diff = format!("@@ -1 +1 @@\n{}", "+let a = 1;\n-let a = 2;\n".repeat(60));
        ui.s.cache.insert("diff/unstaged/src/file_1.rs".into(), json!({"diff":diff}));
    }));
    pages.push(("log", Page::Engine, |ui| {
        ui.s.open_tab(ServerTab::Log);
        ui.s.logs = (0..300).map(|n| json!({"id":n,"source":"engine","text":format!("line {n}")})).collect();
    }));
    pages.push(("config", Page::Engine, |ui| {
        ui.s.open_tab(ServerTab::Config);
        let text = format!("{{\n{}}}", "  \"a\": 1,\n".repeat(60));
        ui.s.config = json!({"text":text,"path":"/m/basalt_config.json"});
        ui.s.fields.insert("settings-draft", text);
    }));
    pages.push(("folder picker", Page::Chat, |ui| {
        short_chat(ui);
        ui.s.modal = Some("folder".into());
    }));
    pages.push(("plus menu", Page::Chat, |ui| {
        short_chat(ui);
        ui.s.modal = Some("plus".into());
    }));
    pages.push(("agent settings", Page::Chat, |ui| {
        short_chat(ui);
        ui.s.modal = Some("agent-settings".into());
    }));
    pages.push(("question", Page::Chat, |ui| {
        short_chat(ui);
        ui.s.chat.turns = vec![
            json!({"role":"user","content":"go"}),
            json!({"role":"assistant","content":"","tool_calls":[{"id":"q","function":{"name":"ask","arguments":"{}"}}]}),
            json!({"role":"tool","tool_call_id":"q","content":"",
                "ask":{"question":"Which database?","options":["Postgres","SQLite"]}}),
        ];
    }));
    pages.push(("commands and messages that wait", Page::Chat, |ui| {
        short_chat(ui);
        ui.s.chat.id = "c".into();
        let jobs: Vec<_> = (1..=5)
            .map(|n| json!({"id":format!("run-{n}"),"command":"npm run dev","started":0,"tail":"ready","bytes":5}))
            .collect();
        ui.s.agent_event(&json!({"type":"jobs","chat":"c","jobs":jobs}));
        ui.s.chat.queue.items = vec![json!({"id":"q1","text":"and then the tests"})];
    }));
    pages.push(("inline code in a panel", Page::Chat, |ui| {
        ui.s.panel = Panel::Salty;
        let words = "Set `--gpu-mode peer` in the config, then **restart** the engine. ".repeat(12);
        ui.s.salty.turns = vec![json!({"role":"user","content":"how?"}), json!({"role":"assistant","content":words})];
    }));
    pages.push(("notice", Page::Chat, |ui| ui.s.notice = "Saved model settings.".into()));
    let mut wrong = vec![];
    for (name, page, setup) in pages {
        let normal = boxes(cx, 100, page, setup);
        assert!(!normal.is_empty(), "{name}");
        let large = boxes(cx, 200, page, setup);
        for id in normal.keys().chain(large.keys()).filter(|id| !normal.contains_key(*id) || !large.contains_key(*id)) {
            wrong.push(format!("{name}/{id}: only at one size"));
        }
        for (id, a) in &normal {
            let Some(b) = large.get(id) else { continue };
            let off = [
                b.origin.x - a.origin.x * 2.,
                b.origin.y - a.origin.y * 2.,
                b.size.width - a.size.width * 2.,
                b.size.height - a.size.height * 2.,
            ];
            // borders stay one pixel and boxes round to whole pixels, which adds up over the rows of a long chat
            let allowed = px(8.).max(b.size.height * 0.02);
            if off.iter().any(|d| d.abs() > allowed) {
                wrong.push(format!("{name}/{id}: {a:?} -> {b:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[gpui::test]
fn the_shortcuts_zoom_every_page(cx: &mut TestAppContext) {
    let key = if cfg!(target_os = "macos") { "cmd" } else { "ctrl" };
    for page in [Page::Machines, Page::Ssh, Page::Chat] {
        let (view, win) = window(cx, page);
        let press = |win: &mut VisualTestContext, keys: &str| {
            for k in keys.split(' ') {
                win.simulate_keystrokes(&format!("{key}-{k}"));
            }
            win.run_until_parked();
            (win.update(|_, app| view.read(app).s.zoom), zoom::factor())
        };
        assert_eq!(press(win, "="), (Zoom(110), 1.1));
        assert_eq!(press(win, "="), (Zoom(125), 1.25));
        assert_eq!(press(win, "- - -"), (Zoom(90), 0.9));
        assert_eq!(press(win, "0"), (Zoom(100), 1.));
        let other = if key == "cmd" { "ctrl" } else { "cmd" };
        win.simulate_keystrokes(&format!("{other}-="));
        assert_eq!(win.update(|_, app| view.read(app).s.zoom), Zoom(100));
        // macOS tries a key again that the window does not report as handled
        for k in ["=", "+", "-", "0"] {
            let mac = cfg!(target_os = "macos");
            let modifiers = Modifiers { platform: mac, control: !mac, ..Default::default() };
            let press = Keystroke { modifiers, key: k.into(), key_char: None };
            assert!(win.update(|w, cx| w.dispatch_keystroke(press, cx)), "{k}");
        }
    }
}

#[gpui::test]
fn a_chat_read_to_its_end_stays_there(cx: &mut TestAppContext) {
    for folded in [false, true] {
        let (view, win) = window(cx, Page::Chat);
        win.simulate_resize(size(px(1280.), px(800.)));
        let end = |win: &mut VisualTestContext, change: fn(&mut Desktop)| {
            win.update(|w, cx| {
                view.update(cx, |ui, cx| {
                    change(ui);
                    ui.sync(w, cx);
                })
            });
            win.run_until_parked();
            let handle = win.update(|_, app| view.read(app).transcripts[0].clone());
            (handle.max_offset().y, handle.max_offset().y + handle.offset().y)
        };
        win.update(|_, app| view.update(app, |ui, _| ui.s.side_off = folded));
        let mut seen = vec![end(win, |ui| ui.s.chat.turns = parity_scenes::long_chat())];
        for _ in 0..4 {
            seen.push(end(win, |ui| ui.s.zoom_in()));
        }
        for _ in 0..5 {
            seen.push(end(win, |ui| ui.s.zoom_out()));
        }
        end(win, |ui| ui.s.reset_zoom());
        assert!(seen.iter().all(|(room, left)| *room > px(500.) && *left <= px(1.)), "folded {folded}: {seen:?}");
    }
}

#[gpui::test]
fn settings_has_the_zoom_too(cx: &mut TestAppContext) {
    let (view, win) = window(cx, Page::Settings);
    win.simulate_resize(size(px(1280.), px(900.)));
    win.update(|w, cx| {
        view.update(cx, |ui, cx| {
            ui.s.open_tab(ServerTab::About);
            ui.sync(w, cx);
        })
    });
    let click = |win: &mut VisualTestContext, id: &'static str| {
        win.run_until_parked();
        let at = win.debug_bounds(id).unwrap().center();
        win.simulate_click(at, Default::default());
        win.update(|_, app| view.read(app).s.zoom)
    };
    assert_eq!(click(win, "zoom-in"), Zoom(110));
    assert_eq!(click(win, "zoom-out"), Zoom(100));
}

#[gpui::test]
fn the_largest_zoom_leaves_the_smallest_window_usable(cx: &mut TestAppContext) {
    let (view, win) = window(cx, Page::Engine);
    win.update(|w, cx| {
        view.update(cx, |ui, cx| {
            ui.s.zoom = Zoom(250);
            ui.sync(w, cx);
        })
    });
    for (width, height, percent) in [(960., 640., 150), (1920., 1080., 250), (960., 640., 150)] {
        win.simulate_resize(size(px(width), px(height)));
        win.run_until_parked();
        assert_eq!(zoom::factor(), percent as f32 / 100., "{width}x{height}");
        let tools = win.debug_bounds("chat-tools").unwrap();
        assert!(tools.right() <= px(width) && tools.left() > px(0.), "{width}x{height}: {tools:?}");
    }
    win.update(|w, cx| {
        view.update(cx, |ui, cx| {
            assert_eq!(ui.s.zoom, Zoom(250));
            ui.s.zoom = Zoom::default();
            ui.sync(w, cx);
        })
    });
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn nothing_shrinks_under_the_window_buttons(cx: &mut TestAppContext) {
    let brand = boxes(cx, 80, Page::Chat, |_| ())["brand"].left();
    let toggle = boxes(cx, 80, Page::Chat, |ui| ui.s.side_off = true)["expand"].left();
    // the buttons end at 78 on macOS 26
    assert!(brand >= px(84.) && toggle >= px(84.), "{brand:?} {toggle:?}");
}

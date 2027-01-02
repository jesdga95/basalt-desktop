// This target reuses the desktop window without starting a session or touching a profile.
#[allow(dead_code)]
#[path = "../src/ui/mod.rs"]
mod desktop;
#[path = "../tests/support/scenes.rs"]
mod scenes;
use gpui::{px, size};
use serde_json::Value;
#[cfg(target_os = "macos")]
static CARD_READY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn main() {
    let dir = std::path::PathBuf::from(std::env::var_os("PARITY_DIR").unwrap());
    let [scene, width, height]: [String; 3] = std::env::args().skip(1).collect::<Vec<_>>().try_into().unwrap();
    let fixture = scenes::fixture(&dir);
    desktop::launch::launch(size(px(width.parse().unwrap()), px(height.parse().unwrap())), false, move |w, cx| {
        #[cfg(debug_assertions)]
        cx.set_global(desktop::LayoutObserver(|name, b| {
            #[cfg(target_os = "macos")]
            if name == "bench-png" {
                CARD_READY.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            println!(
                "{}",
                serde_json::json!([
                    name,
                    [f32::from(b.origin.x), f32::from(b.origin.y), f32::from(b.size.width), f32::from(b.size.height)]
                ])
            );
        }));
        let mut ui = desktop::Desktop::build(w, cx);
        let initial = match scene.as_str() {
            "saving-api" | "saving-key" => "settings-api",
            "saving-agent" => "agent-dialog",
            "bench-style" => "bench-result",
            "hover-release" => "engine-versions",
            "hover-chart" => "engine-running",
            "multiline" => "long",
            "reset" => "reply",
            _ => &scene,
        };
        scenes::load(&mut ui.s, &fixture, initial);
        if let Some(offset) = fixture["pages"][initial]["scroll"].as_f64() {
            ui.settings_scroll.set_offset(gpui::point(px(0.), px(-offset as f32)));
        }
        #[cfg(target_os = "macos")]
        if scene.starts_with("hover-") {
            let (x, y) = if scene == "hover-chart" {
                let path = dir.join(format!("{width}-engine-running-gpui.json"));
                let bounds: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
                let chart = &bounds["engine-chart"];
                let (end, _) = ui.s.history.plot(0, 60);
                ui.s.frame["live"] = serde_json::json!({"state":"idle"});
                for t in 1..=12 {
                    ui.s.history.record(&ui.s.frame, end + t);
                }
                (chart[0].as_f64().unwrap() + chart[2].as_f64().unwrap() * 0.55, chart[1].as_f64().unwrap() + 50.)
            } else if scene == "hover-release" {
                let data = scenes::measurement(&dir, &width, initial);
                ui.s.cache.get_mut("/m/v1/engine/releases").unwrap()[2]["notes"] =
                    "A patch release with a new pack. Qwen4-35B-A3B has an 8-bit pack (MXFP8 routed experts, Q8_0 projections) published beside the NVFP4 one. This release also updates prompt processing and batched decode.".into();
                let row = &data["anchors"]["engine-version-2"];
                (row[0].as_f64().unwrap() + row[2].as_f64().unwrap() - 122., row[1].as_f64().unwrap() + 48.)
            } else {
                let data = scenes::measurement(&dir, &width, initial);
                let event = data["events"].as_array().unwrap().last().unwrap();
                assert!(event["hover"].is_string());
                (event["x"].as_f64().unwrap(), event["y"].as_f64().unwrap())
            };
            let height = height.parse::<f64>().unwrap();
            cx.spawn(async move |_, cx| {
                cx.background_executor().timer(std::time::Duration::from_millis(120)).await;
                let win = mouse(x, y, height, false);
                cx.background_executor().timer(std::time::Duration::from_millis(80)).await;
                display(&win);
            })
            .detach();
        }
        if matches!(scene.as_str(), "reset" | "multiline") {
            let data: Value = scenes::measurement(&dir, &width, &scene);
            let event = data["events"].as_array().unwrap().last().unwrap().clone();
            if scene == "reset" {
                let draft = data["events"].as_array().unwrap().iter().rev().find_map(|e| e["input"].as_str()).unwrap();
                ui.s.fields.insert("salty", draft.to_owned());
            }
            let view = cx.entity();
            w.on_next_frame(move |w, app| {
                if let Some(input) = event["input"].as_str() {
                    view.update(app, |ui, cx| {
                        ui.s.fields.insert("salty", input.to_owned());
                        ui.sync(w, cx);
                    });
                } else {
                    assert_eq!(event["click"], "#drawer [data-snew]");
                    view.update(app, |ui, cx| {
                        ui.s.reset_salty();
                        ui.sync(w, cx);
                    });
                }
                w.refresh();
            });
        }
        #[cfg(target_os = "macos")]
        if scene.starts_with("saving-") || initial == "bench-result" {
            let mut switch = (scene == "bench-style").then(|| {
                let data: Value = scenes::measurement(&dir, &width, "bench-result");
                let rect = &data["anchors"]["card-style"];
                let center = |i: usize| rect[i].as_f64().unwrap() + rect[i + 2].as_f64().unwrap() / 2.;
                (center(0), center(1))
            });
            // Ask AppKit to present later frames even if the test window is occluded.
            let height = height.parse::<f64>().unwrap();
            cx.spawn(async move |_, cx| {
                for _ in 0..15 {
                    cx.background_executor().timer(std::time::Duration::from_millis(300)).await;
                    if CARD_READY.load(std::sync::atomic::Ordering::Relaxed)
                        && let Some((x, y)) = switch.take()
                    {
                        mouse(x, y, height, true);
                    }
                    display(&fixture_window(height));
                }
            })
            .detach();
        }
        if scene.starts_with("chat-end") {
            ui.transcripts[0].scroll_to_bottom();
        }
        ui.transcripts[1].scroll_to_bottom();
        ui.sync(w, cx);
        match scene.as_str() {
            "saving-api" => ui.s.toggle_share("share_api"),
            "saving-key" => ui.s.toggle_share("share_key"),
            "saving-agent" => ui.s.patch_agent("subagents", Value::Bool(false)),
            _ => (),
        }
        ui
    });
}

#[cfg(target_os = "macos")]
fn display(win: &objc2_app_kit::NSWindow) {
    for child in win.contentView().unwrap().subviews().iter() {
        child.setNeedsDisplay(true);
        child.displayIfNeeded();
    }
    win.display();
}

#[cfg(target_os = "macos")]
fn fixture_window(height: f64) -> objc2::rc::Retained<objc2_app_kit::NSWindow> {
    let app = objc2_app_kit::NSApplication::sharedApplication(objc2::MainThreadMarker::new().unwrap());
    app.windows().iter().find(|w| w.frame().size.height == height).unwrap()
}

// Dispatch only to this fixture's content view. The system pointer and other windows stay untouched.
#[cfg(target_os = "macos")]
fn mouse(x: f64, y: f64, height: f64, click: bool) -> objc2::rc::Retained<objc2_app_kit::NSWindow> {
    use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType};
    use objc2_foundation::NSPoint;
    let win = fixture_window(height);
    let event = |kind| {
        NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
        kind,
        NSPoint::new(x,height-y),
        NSEventModifierFlags::empty(),
        0.,
        win.windowNumber(),
        None,
        0,
        if click {1} else {0},
        0.,
    ).unwrap()
    };
    let moved = event(NSEventType::MouseMoved);
    let target = win.contentView().unwrap().hitTest(moved.locationInWindow()).unwrap();
    target.mouseMoved(&moved);
    if click {
        target.mouseDown(&event(NSEventType::LeftMouseDown));
        target.mouseUp(&event(NSEventType::LeftMouseUp));
    }
    win
}

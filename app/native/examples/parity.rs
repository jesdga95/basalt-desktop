// This target reuses the desktop window without starting a session or touching a profile.
#[allow(dead_code)]
#[path = "../src/main.rs"]
mod desktop;
#[path = "../tests/support/scenes.rs"]
mod scenes;
use gpui::{px, size};
use serde_json::Value;
fn main() {
    let dir = std::path::PathBuf::from(std::env::var_os("PARITY_DIR").unwrap());
    let [scene, width, height]: [String; 3] = std::env::args().skip(1).collect::<Vec<_>>().try_into().unwrap();
    let fixture = scenes::fixture(&dir);
    desktop::launch(size(px(width.parse().unwrap()), px(height.parse().unwrap())), false, move |w, cx| {
        #[cfg(debug_assertions)]
        cx.set_global(desktop::LayoutObserver(|name, b| {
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
            "hover-release" => "engine-versions",
            "multiline" => "long",
            "reset" => "reply",
            _ => &scene,
        };
        scenes::load(&mut ui.s, &fixture, initial);
        #[cfg(target_os = "macos")]
        if scene.starts_with("hover-") {
            let data: Value =
                serde_json::from_slice(&std::fs::read(dir.join(format!("{width}-{initial}-electron.json"))).unwrap())
                    .unwrap();
            let (x, y) = if scene == "hover-release" {
                ui.s.cache.get_mut("/m/v1/engine/releases").unwrap()[2]["notes"] =
                    "A patch release with a new pack. Qwen4-35B-A3B has an 8-bit pack (MXFP8 routed experts, Q8_0 projections) published beside the NVFP4 one. This release also updates prompt processing and batched decode.".into();
                let row = &data["anchors"]["engine-version-2"];
                (row[0].as_f64().unwrap() + row[2].as_f64().unwrap() - 122., row[1].as_f64().unwrap() + 48.)
            } else {
                let event = data["events"].as_array().unwrap().last().unwrap();
                assert!(event["hover"].is_string());
                (event["x"].as_f64().unwrap(), event["y"].as_f64().unwrap())
            };
            let height = height.parse::<f64>().unwrap();
            cx.spawn(async move |_, _| {
                gpui::Timer::after(std::time::Duration::from_millis(120)).await;
                let win = hover(x, y, height);
                gpui::Timer::after(std::time::Duration::from_millis(80)).await;
                let view = win.contentView().unwrap();
                for child in view.subviews().iter() {
                    child.setNeedsDisplay(true);
                    child.displayIfNeeded();
                }
                win.display();
            })
            .detach();
        }
        if matches!(scene.as_str(), "reset" | "multiline") {
            let data: Value =
                serde_json::from_slice(&std::fs::read(dir.join(format!("{width}-{scene}-electron.json"))).unwrap())
                    .unwrap();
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
        if scene.starts_with("chat-end") {
            ui.transcripts[0].scroll_to_bottom();
        }
        ui.transcripts[1].scroll_to_bottom();
        ui.sync(w, cx);
        ui
    });
}

// Dispatch only to this fixture's content view. The system pointer and other windows stay untouched.
#[cfg(target_os = "macos")]
fn hover(x: f64, y: f64, height: f64) -> objc2::rc::Retained<objc2_app_kit::NSWindow> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSEvent, NSEventModifierFlags, NSEventType};
    use objc2_foundation::NSPoint;
    let app = NSApplication::sharedApplication(MainThreadMarker::new().unwrap());
    let win = app.windows().iter().find(|w| w.frame().size.height == height).unwrap();
    let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
        NSEventType::MouseMoved,
        NSPoint::new(x,height-y),
        NSEventModifierFlags::empty(),
        0.,
        win.windowNumber(),
        None,
        0,
        0,
        0.,
    ).unwrap();
    win.contentView().unwrap().hitTest(event.locationInWindow()).unwrap().mouseMoved(&event);
    win
}

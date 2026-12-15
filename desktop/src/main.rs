//! Basalt Desktop, GPUI frontend: the app is only the agent's screen, in Rust.
//!
//! This binary replaces the Electron shell (`app/`): it starts the bundled agent beside it, pairs with Managers
//! (local, LAN by code, or over SSH), and draws the same pages: first run, machines, models, engine, chat, Salty
//! and settings. The agent and the Manager protocols are unchanged; see `docs/protocol.md` and `docs/pairing.md`.

mod agent;
mod app;
mod discover;
mod editor;
mod entry;
mod http1;
mod machines;
mod manager;
mod markdown;
mod model;
mod paths;
mod pinned;
mod service;
mod spake;
mod ssh;
mod theme;
mod views;

use gpui::prelude::*;
use gpui::{px, Application, Bounds, WindowBounds, WindowOptions};

fn main() {
    Application::new().run(|cx: &mut gpui::App| {
        let bounds = Bounds::centered(None, gpui::size(px(1440.0), px(900.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some("Basalt".into()),
                    appears_transparent: false,
                    traffic_light_position: None,
                }),
                ..Default::default()
            },
            |window, cx| cx.new(|cx| app::BasaltApp::new(window, cx)),
        )
        .expect("failed to open the Basalt window");
        cx.activate(true);
    });
}

//! First run: shown until a machine is paired. Says what Basalt Desktop is and offers the ways to a machine:
//! this computer, a box on the network, or a box over SSH.

use gpui::prelude::*;
use gpui::{div, px, Context, InteractiveElement, IntoElement, ParentElement, Styled, Window};

use crate::app::{BasaltApp, Page};
use crate::theme;
use crate::views::{heading, note, primary_btn, quiet_btn};

pub fn render(app: &mut BasaltApp, _window: &mut Window, cx: &mut Context<BasaltApp>) -> impl IntoElement {
    let mut col = div()
        .flex_1()
        .min_h(px(0.0))
        .id("page-first")
        .overflow_y_scroll()
        .px(px(24.0))
        .py(px(20.0))
        .flex()
        .flex_col()
        .gap_3()
        .child(heading("Welcome to Basalt"))
        .child(note("Basalt Desktop installs, configures and runs the Basalt engine, either on this computer or on a GPU box elsewhere. Chats, files and approvals stay on this computer; the model runs where the engine runs."))
        .child(note("Nothing runs until you pair a machine. Three ways in:"));

    let gpu = app.local_gpu;
    let has_local = app.machines.iter().any(|m| m.kind == crate::model::MachineKind::Local);
    match gpu {
        Some(true) if !has_local => {
            col = col.child(
                div()
                    .rounded_lg()
                    .bg(theme::CARD)
                    .px(px(16.0))
                    .py(px(14.0))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().child("Use this PC"))
                    .child(note("An NVIDIA GPU is present here. The app starts its bundled Manager on this computer and pairs with it."))
                    .child(
                        div().flex().gap_2().child(
                            primary_btn("first-local", if app.is_busy("pair-local") { "Starting…" } else { "Use this PC" })
                                .on_click(cx.listener(|this, _ev, _w, cx| this.pair_local(cx))),
                        ),
                    ),
            );
        }
        Some(true) => {
            col = col.child(note("This computer is already paired as a machine."));
        }
        Some(false) => {
            col = col.child(note("No NVIDIA GPU was found on this computer, so the engine cannot run here. Pair a GPU box by LAN or SSH instead."));
        }
        None => {
            col = col.child(note("Checking whether this computer can run the engine…"));
        }
    }

    col = col.child(
        div()
            .rounded_lg()
            .bg(theme::CARD)
            .px(px(16.0))
            .py(px(14.0))
            .flex()
            .flex_col()
            .gap_2()
            .child(div().child("A GPU box elsewhere"))
            .child(note("On the network with a pairing code, or over SSH with your own key. The app carries every Manager build and copies the box's own over; it downloads nothing."))
            .child(
                div().flex().gap_2().child(
                    primary_btn("first-machines", "Set up a machine")
                        .on_click(cx.listener(|this, _ev, _w, cx| this.go(Page::Machines, cx))),
                ),
            ),
    );

    if !app.machines.is_empty() {
        col = col.child(
            quiet_btn("first-chat", "Skip for now — go to chat")
                .on_click(cx.listener(|this, _ev, _w, cx| this.go(Page::Chat, cx))),
        );
    }
    col
}

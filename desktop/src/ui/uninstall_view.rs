//! The Remove Basalt dialog: the switches and what removing frees, the same card's footer as the progress, then the
//! result with what stays, the OS's last step and Quit.
use super::{pages::line, settings_view::face, shell::*, *};
use basalt_desktop::uninstall::{self as un, Phase};

const INK: u32 = 0xe9eaec;
const AMBER: u32 = 0xd9a35a;
const RULE: u32 = 0xffffff10;

fn switch_row(cx: &Cx, id: &'static str, title: &'static str, meta: String, on: bool, locked: bool) -> Stateful<Div> {
    let row = row()
        .w_full()
        .flex_none()
        .gap(px(12.))
        .py(px(12.))
        .border_t_1()
        .border_color(rgba(RULE))
        .child(
            col()
                .flex_1()
                .min_w_0()
                .child(label(title, 15., INK).font_family("BasaltMedium").line_height(px(23.)))
                .child(label(meta, 13., MUTED).line_height(px(20.))),
        )
        .child(toggle_switch(on, false));
    if locked {
        return row.measure(id, cx).id(id);
    }
    action(cx, id, row, move |s| s.toggle_uninstall(id == "uninstall-chats"))
}

fn disk_note(text: String) -> Div {
    row()
        .flex_1()
        .min_w_0()
        .gap(px(8.))
        .child(icon("disk").size(px(16.)))
        .child(label(text, 14., SOFT).line_height(px(21.7)).truncate())
}

impl Desktop {
    /// Models → Storage, last row: where Remove Basalt starts.
    pub(super) fn uninstall_entry(&self, cx: &Cx) -> Div {
        line("Remove Basalt", format!("From {}", un::places(&self.s.machines)))
            .mt(px(30.))
            .measure("uninstall-entry", cx)
            .child(action(cx, "uninstall-open", face("Remove…"), State::open_uninstall))
    }

    pub(super) fn uninstall_dialog(&self, window: &Window, cx: &Cx) -> Div {
        let u = &self.s.uninstall;
        let done = u.phase == Phase::Done;
        if u.phase == Phase::Running || (u.plan.is_null() && u.phase == Phase::Form) {
            window.request_animation_frame();
        }
        let title = if done { "Basalt is removed" } else { "Remove Basalt" };
        let header = row()
            .flex_none()
            .min_h(px(32.))
            .gap(px(12.))
            .child(dialog_heading(title).flex_1().min_w_0().truncate())
            .when(u.phase == Phase::Form, |d| {
                d.child(icon_button(cx, "uninstall-close", "x", "Close", State::close_uninstall).mr(px(-8.)))
            });
        let card = dialog_card().measure("uninstall-card", cx).child(header);
        let card = if done { card.children(self.uninstall_done(cx)) } else { card.children(self.uninstall_form(cx)) };
        dialog_layer(card)
    }

    fn uninstall_form(&self, cx: &Cx) -> Vec<Div> {
        let s = &self.s;
        let u = &s.uninstall;
        let locked = u.phase == Phase::Running;
        let measuring = u.plan.is_null();
        let size = |n: f64| if measuring { "Measuring…".to_owned() } else { bytes(n) };
        let switches = col()
            .flex_none()
            .when(locked, |d| d.opacity(0.45))
            .child(switch_row(
                cx,
                "uninstall-models",
                "Also remove models",
                size(un::models_bytes(&u.plan)),
                u.models,
                locked,
            ))
            .child(
                switch_row(cx, "uninstall-chats", "Also remove chats", size(un::chats_bytes(&u.plan)), u.chats, locked)
                    .border_b_1(),
            );
        let elapsed = self.started.elapsed().as_secs_f32();
        let footer = row().w_full().flex_none().h(px(38.)).mt(px(14.)).measure("uninstall-footer", cx);
        let footer = if locked {
            let (done, total) = (number(&u.progress["done"]), number(&u.progress["total"]));
            let step = match text(&u.progress["step"]) {
                "" => "Starting…".to_owned(),
                step => format!("{step}…"),
            };
            let bar = div()
                .w_full()
                .h(px(3.))
                .rounded(px(2.))
                .bg(rgb(LINE))
                .overflow_hidden()
                .child(div().h_full().bg(rgb(ACCENT)).w(relative(un::fraction(done, total))));
            footer.child(
                col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(6.))
                    .child(
                        row()
                            .w_full()
                            .gap(px(12.))
                            .child(label(step, 15., INK).line_height(px(23.)).flex_1().min_w_0().truncate())
                            .child(
                                row()
                                    .flex_none()
                                    .gap(px(8.))
                                    .child(steps::small_spinner(elapsed))
                                    .child(label(un::progress_text(done, total), 13., MUTED).line_height(px(20.))),
                            ),
                    )
                    .child(bar.measure("uninstall-bar", cx)),
            )
        } else {
            let note = if measuring {
                row().flex_1().gap(px(8.)).child(steps::small_spinner(elapsed)).child(label(
                    "Measuring what Basalt takes…",
                    14.,
                    SOFT,
                ))
            } else {
                disk_note(format!("Frees {}", bytes(un::frees(&u.plan, u.models, u.chats))))
            };
            footer
                .gap(px(8.))
                .child(note)
                .child(action(cx, "uninstall-cancel", dialog_cancel(), State::close_uninstall))
                .when_else(
                    measuring,
                    |d| d.child(dialog_disabled("Remove")),
                    |d| d.child(action(cx, "uninstall-remove", dialog_danger("Remove"), State::start_uninstall)),
                )
        };
        vec![dialog_summary(un::summary(&s.machines)).mb(px(6.)), switches, footer]
    }

    fn uninstall_done(&self, cx: &Cx) -> Vec<Div> {
        let s = &self.s;
        let u = &s.uninstall;
        let mut parts = Vec::new();
        let kept = un::kept_line(&u.plan, u.models, u.chats);
        if !kept.is_empty() {
            parts.push(dialog_summary(kept));
        }
        let problems = un::problem_lines(&u.result);
        if !problems.is_empty() {
            let unreachable = list(&u.result["problems"]).iter().any(|p| p["kind"] == "unreachable");
            let commands = un::copy_text(&u.result, u.models);
            let copy = div()
                .id("uninstall-copy")
                .cursor_pointer()
                .child(underlined_label(if u.copied { "Copied" } else { "Copy the commands" }, 14., SOFT))
                .on_click(cx.listener(move |ui, _, w, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(commands.clone()));
                    ui.s.uninstall.copied = true;
                    ui.sync(w, cx);
                }));
            let links = row()
                .gap(px(16.))
                .mt(px(6.))
                .child(action(cx, "uninstall-retry", underlined_label("Try again", 14., SOFT), State::retry_uninstall))
                .when(unreachable, |d| d.child(copy));
            parts.push(
                row()
                    .items_start()
                    .flex_none()
                    .gap(px(10.))
                    .measure("uninstall-problem", cx)
                    .child(div().mt(px(5.)).child(steps::status_hexagon(AMBER, 10., 11.)))
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .children(problems.into_iter().map(|p| label(p, 14., INK).line_height(px(21.7))))
                            .child(links),
                    ),
            );
        }
        parts.push(dialog_summary(text(&u.plan["last_step"]).to_owned()));
        parts.push(
            row()
                .w_full()
                .flex_none()
                .gap(px(8.))
                .mt(px(14.))
                .measure("uninstall-footer", cx)
                .child(disk_note(format!("Freed {}", bytes(s.uninstall_freed()))))
                .child(action(cx, "uninstall-quit", dialog_accept("Quit Basalt"), State::quit_uninstall)),
        );
        parts
    }
}

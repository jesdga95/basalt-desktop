use super::{fields_view::*, shell::*, *};
use basalt_desktop::agent_settings::{OUTPUTS, TIMEOUTS};

fn item(title: impl Into<SharedString>, hint: impl Into<SharedString>) -> Div {
    row()
        .flex_none()
        .w_full()
        .min_h(px(60.))
        .gap(px(16.))
        .px(px(16.))
        .py(px(12.))
        .rounded(px(10.))
        .bg(rgb(FIELD))
        .child(
            col()
                .flex_1()
                .min_w_0()
                .child(word(title, 14.5, FG).font_family("BasaltMedium").truncate())
                .child(word(hint, 13., SOFT)),
        )
}
fn group(title: &'static str) -> Div {
    col().gap(px(4.)).flex_none().child(word(title, 14., SOFT).mt(px(18.)).mb(px(2.)))
}
fn options(s: &State, cx: &Cx, key: &'static str, id: &'static str, values: &[(u64, &str)]) -> Div {
    let now = &s.data("/a/v1/settings")[key];
    let items = values.iter().map(|&(n, title)| Choice::new(n.to_string(), title, "", *now == n)).collect();
    let display =
        values.iter().find(|(n, _)| *now == *n).map(|(_, t)| t.to_string()).unwrap_or_else(|| now.to_string());
    Select { key, id, items, display, hint: String::new() }.field(s, cx, true, |s, k, v| {
        if let Ok(n) = v.parse::<u64>() {
            s.patch_agent(k, json!(n))
        }
    })
}
fn close(s: &mut State) {
    s.cache.remove("field-menu");
    s.modal = None;
    s.error.clear();
}
fn cancel_prompt(s: &mut State) {
    s.error.clear();
    s.modal = Some("agent-settings".into())
}
impl Desktop {
    fn agent_rows(&self, cx: &Cx) -> Div {
        let s = &self.s;
        let st = s.data("/a/v1/settings");
        if !st.is_object() {
            return col()
                .when(s.error.is_empty(), |d| d.child(word("Loading…", 14., SOFT)))
                .when(!s.error.is_empty(), |d| d.child(button(cx, "Retry", State::agent_settings)));
        }
        let rounds =
            |key: &'static str, id: &'static str, title: &'static str, hint: &'static str| {
                let row = item(title, hint);
                if s.modal.as_deref() == Some("agent-edit") && s.data("agent-key") == key {
                    row.child(number_field(self.inputs["agent-rounds"].clone(), 64., HOVER))
                } else {
                    row.child(action(
                        cx,
                        key,
                        div().flex_none().w(px(64.)).px(px(8.)).rounded(px(6.)).bg(rgb(HOVER)).cursor_text().child(
                            word(st[key].to_string(), 13., FG).text_right().line_height(px(28.)).measure(id, cx),
                        ),
                        move |s| s.edit_agent(key),
                    ))
                }
            };
        let toggle = |key: &'static str, id: &'static str, title: &'static str, hint: &'static str| {
            let on = st[key] == true;
            let saving = s.agent_saving();
            let row = item(title, hint).child(toggle_switch(on, saving == Some(key)));
            if saving.is_some() {
                return row.measure(id, cx).id(id);
            }
            action(cx, id, row.hover(|d| d.bg(rgb(HOVER))), move |s| s.patch_agent(key, json!(!on)))
        };
        let mut hint = "Added to the agent's prompt in every chat".to_string();
        if let Some(line) = text(&st["system_prompt"]).trim().lines().next() {
            hint.push_str(": ");
            if line.chars().count() > 48 {
                hint.extend(line.chars().take(47));
                hint.push_str("...")
            } else {
                hint.push_str(line)
            }
        }
        let mut allowed = group("Allowed commands");
        let mut i = 0usize;
        for f in list(&s.folders) {
            for p in list(&f["allow"]) {
                let id = text(&f["id"]).to_owned();
                let prefix = text(p).to_owned();
                let path = SharedString::from(text(&f["path"]).to_owned());
                allowed = allowed.child(
                    item(prefix.clone(), text(&f["name"]).to_owned())
                        .child(action(cx, ("unallow", i), quiet_button("Remove"), move |s| {
                            s.revoke_command(&id, &prefix)
                        }))
                        .id(("allowed", i))
                        .tooltip(move |_, cx| cx.new(|_| Tip(path.clone())).into()),
                );
                i += 1;
            }
        }
        if i == 0 {
            allowed = allowed.child(row().p(px(16.)).rounded(px(10.)).bg(rgb(FIELD)).child(word(
                "None yet. \"Allow always\" on a command's card adds it here.",
                13.,
                SOFT,
            )));
        }
        col()
            .flex_none()
            .child(
                group("Limits")
                    .child(rounds("tool_rounds", "agent-tool", "Tool rounds", "Per message. 0 is no limit."))
                    .child(
                        item("Command timeout", "A command running longer is ended, with everything it started")
                            .child(options(s, cx, "command_timeout_s", "agent-timeout", TIMEOUTS)),
                    )
                    .child(item("Command output", "How much of each command's output the model reads").child(options(
                        s,
                        cx,
                        "command_output_kb",
                        "agent-output",
                        OUTPUTS,
                    ))),
            )
            .child(
                group("Subagents")
                    .child(toggle(
                        "subagents",
                        "agent-sub",
                        "Use subagents",
                        "The agent can hand a task to a subagent and waits for its result",
                    ))
                    .child(toggle(
                        "subagents_edit",
                        "agent-edit",
                        "Subagents can edit",
                        "Write files and run commands, with the same approvals as the chat",
                    ))
                    .child(rounds("subagent_rounds", "agent-round", "Subagent rounds", "Per task. 0 is no limit.")),
            )
            .child(
                group("Instructions")
                    .child(item("System prompt", hint).child(action(
                        cx,
                        "agent-prompt",
                        div().child(settings_view::face("Edit").h(px(30.)).px(px(12.)).text_size(px(13.))),
                        |s| s.edit_agent("system_prompt"),
                    )))
                    .child(toggle(
                        "read_agents_md",
                        "agent-read",
                        "Read AGENTS.md",
                        "Loads the folder's AGENTS.md into the chat's context at the start, if present",
                    )),
            )
            .child(allowed)
    }
    pub(super) fn agent_dialog(&self, mode: &str, window: &Window, cx: &Cx) -> Div {
        let s = &self.s;
        let prompt = mode == "agent-edit" && s.data("agent-key") == "system_prompt";
        let busy = s.agent_saving().is_some();
        let card = col()
            .w(px(640.))
            .max_w(relative(0.92))
            .max_h(window.viewport_size().height * 0.84)
            .py(px(22.))
            .rounded(px(12.))
            .bg(rgb(CARD))
            .occlude()
            .measure("agent-dialog", cx)
            .when(!prompt && s.data("field-menu").is_null(), |v| {
                v.on_mouse_down_out(cx.listener(|ui, _, w, cx| {
                    close(&mut ui.s);
                    ui.sync(w, cx)
                }))
            })
            .child(
                row()
                    .px(px(24.))
                    .flex_none()
                    .gap(px(12.))
                    .child(dialog_heading("Agent settings").flex_1().measure("agent-heading", cx))
                    .child(icon_button(cx, "agent-close", "x", "Close", close).size(px(36.)).my(px(-6.)).mr(px(-8.))),
            )
            .child(
                word(
                    "How the agent works in your folders. Stop always ends a turn and anything it is running.",
                    14.,
                    SOFT,
                )
                .px(px(24.))
                .mt(px(4.))
                .flex_none(),
            )
            .child(
                col()
                    .px(px(24.))
                    .mt(px(4.))
                    .min_h_0()
                    .measure("agent-body", cx)
                    .id("agent-options")
                    .overflow_y_scroll()
                    .child(self.agent_rows(cx)),
            )
            .when(!prompt && !s.error.is_empty(), |v| {
                v.child(word(s.error.clone(), 13., RED).px(px(24.)).pt(px(8.)).flex_none())
            });
        dialog_layer(card).when(prompt, |d| {
            d.child(dialog_layer(
                dialog_card()
                    .child(dialog_heading("System prompt"))
                    .child(word("Added to the agent's prompt in every chat, and to its subagents'.", 14., SOFT))
                    .child(word("Prompt", 13., SOFT))
                    .child(self.field("agent-prompt"))
                    .when(!s.error.is_empty(), |v| v.child(word(s.error.clone(), 13., RED)))
                    .child(dialog_actions().child(action(cx, "agent-cancel", dialog_cancel(), cancel_prompt)).child(
                        action(
                            cx,
                            "agent-save",
                            dialog_accept(if busy { "Saving…" } else { "Save" }),
                            State::save_agent_edit,
                        ),
                    )),
            ))
        })
    }
}

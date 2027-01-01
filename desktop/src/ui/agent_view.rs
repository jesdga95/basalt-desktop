use super::{fields_view::*, shell::*, *};
use basalt_desktop::{
    agent_settings::{ASIDE, LONGEST, OUTPUTS, SEARCHES, TIMEOUTS},
    message_box::LONG_PASTE,
};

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
fn long_paste(s: &State, cx: &Cx) -> Div {
    let now = s.long_paste().unwrap_or_default() as u64;
    let items = LONG_PASTE.iter().map(|&(n, title)| Choice::new(n.to_string(), title, "", now == n)).collect();
    let display = LONG_PASTE.iter().find(|(n, _)| now == *n).map_or_else(|| now.to_string(), |(_, t)| t.to_string());
    Select { key: "long-paste", id: "long-paste", items, display, hint: String::new() }.field(s, cx, true, |s, _, v| {
        if let Ok(n) = v.parse::<u64>() {
            s.set_long_paste(n)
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
                        item("Move to the background", "A command running longer goes on there, and so does the agent")
                            .child(options(s, cx, "background_after_s", "agent-aside", ASIDE)),
                    )
                    .child(
                        item("Command timeout", "Ends a command the agent set no limit for. Servers keep running.")
                            .child(options(s, cx, "command_timeout_s", "agent-timeout", TIMEOUTS)),
                    )
                    .child(item("Longest timeout", "The most the agent may set for a command").child(options(
                        s,
                        cx,
                        "command_timeout_max_s",
                        "agent-longest",
                        LONGEST,
                    )))
                    .child(item("Command output", "How much of each command's output the model reads").child(options(
                        s,
                        cx,
                        "command_output_kb",
                        "agent-output",
                        OUTPUTS,
                    )))
                    .child(
                        item("Files searched at once", "More is often faster on a fast disk and processor")
                            .child(options(s, cx, "search_files", "agent-search", SEARCHES)),
                    ),
            )
            .child(
                group("Message box").child(
                    item("Long paste", "A longer text goes along as a file, counted in characters")
                        .child(long_paste(s, cx)),
                ),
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
        let card = dialog_frame(640.)
            .max_h(window.viewport_size().height * 0.84)
            .py(px(22.))
            .measure("agent-dialog", cx)
            .when(!prompt && s.data("field-menu").is_null(), |v| {
                v.on_mouse_down_out(cx.listener(|ui, _, w, cx| {
                    close(&mut ui.s);
                    ui.sync(w, cx)
                }))
            })
            .child(dialog_header("Agent settings", "agent-close", close, cx).mx(px(24.)).measure("agent-heading", cx))
            .child(
                word("How the agent works in your folders. Stop ends a reply and the command it waits for.", 14., SOFT)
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
            let body = dialog_body()
                .child(dialog_heading("System prompt"))
                .child(dialog_summary("Added to the agent's prompt in every chat, and to its subagents'."))
                .child(word("Prompt", 13., SOFT))
                .child(self.field("agent-prompt"))
                .when(!s.error.is_empty(), |v| v.child(word(s.error.clone(), 13., RED)));
            let actions = dialog_actions()
                .child(action(cx, "agent-cancel", dialog_cancel(), cancel_prompt))
                .when(busy, |d| d.child(dialog_disabled("Saving…")))
                .when(!busy, |d| d.child(action(cx, "agent-save", dialog_accept("Save"), State::save_agent_edit)));
            d.child(action_dialog(dialog_card(), body, actions, cx))
        })
    }
}

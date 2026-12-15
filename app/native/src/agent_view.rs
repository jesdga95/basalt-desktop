use super::{pages::line, shell::*, *};
use basalt_desktop::agent_settings::{OUTPUTS, TIMEOUTS};

fn options(cx: &Cx, key: &'static str, name: &str, values: &[(u64, &str)], now: &V) -> Div {
    col().gap(px(5.)).flex_none().child(label(name.to_owned(), 15., FG)).child(row().gap(px(4.)).flex_wrap().children(
        values.iter().enumerate().map(|(i, &(n, title))| {
            action(cx, (key, i), control(if *now == n { "check" } else { "" }, title.to_owned()), move |s| {
                s.patch_agent(key, json!(n))
            })
        }),
    ))
}
impl Desktop {
    pub fn agent_dialog(&self, mode: &str, cx: &Cx) -> (String, Div) {
        let s = &self.s;
        let st = s.data("/a/v1/settings");
        if mode == "agent-edit" {
            let key = text(s.data("agent-key"));
            let (title, field, hint) = match key {
                "system_prompt" => ("System prompt", "agent-prompt", "Added to the agent’s prompt in every chat"),
                "tool_rounds" => ("Tool rounds", "agent-rounds", "Per message. 0 is no limit."),
                _ => ("Subagent rounds", "agent-rounds", "Per task. 0 is no limit."),
            };
            return (
                title.into(),
                section().child(label(hint, 14., SOFT)).child(self.field(field)).child(
                    row()
                        .justify_end()
                        .gap(px(10.))
                        .child(button(cx, "Cancel", |s| {
                            s.error.clear();
                            s.modal = Some("agent-settings".into())
                        }))
                        .child(button(cx, "Save", State::save_agent_edit)),
                ),
            );
        }
        if !st.is_object() {
            return (
                "Agent settings".into(),
                if s.error.is_empty() {
                    col().child(label("Loading…", 14., SOFT))
                } else {
                    col().child(button(cx, "Retry", State::agent_settings))
                },
            );
        }
        let edit = |key: &'static str, title: &'static str, detail: String| {
            line(title, detail).child(action(cx, key, control("", "Edit"), move |s| s.edit_agent(key)))
        };
        let toggle = |key: &'static str, title: &'static str, detail: &'static str| {
            let on = st[key] == true;
            line(title, detail).child(action(
                cx,
                key,
                control(if on { "check" } else { "" }, if on { "On" } else { "Off" }),
                move |s| s.patch_agent(key, json!(!on)),
            ))
        };
        let rounds = |key: &str| if st[key] == 0 { "No limit".into() } else { st[key].to_string() };
        let prompt =
            text(&st["system_prompt"]).trim().lines().next().unwrap_or("Added to the agent’s prompt in every chat");
        let mut body = scroll("agent-options")
            .max_h(px(490.))
            .flex_initial()
            .gap(px(10.))
            .child(head("Limits"))
            .child(edit("tool_rounds", "Tool rounds", rounds("tool_rounds")))
            .child(options(cx, "command_timeout_s", "Command timeout", TIMEOUTS, &st["command_timeout_s"]))
            .child(options(cx, "command_output_kb", "Command output", OUTPUTS, &st["command_output_kb"]))
            .child(head("Subagents"))
            .child(toggle(
                "subagents",
                "Use subagents",
                "The agent can hand a task to a subagent and wait for its result.",
            ))
            .child(toggle(
                "subagents_edit",
                "Subagents can edit",
                "Write files and run commands with the same approvals as the chat.",
            ))
            .child(edit("subagent_rounds", "Subagent rounds", rounds("subagent_rounds")))
            .child(head("Instructions"))
            .child(edit("system_prompt", "System prompt", prompt.to_owned()))
            .child(toggle("read_agents_md", "Read AGENTS.md", "Load the folder’s AGENTS.md when the chat starts."))
            .child(head("Always allowed commands"));
        let mut count = 0usize;
        for f in list(&s.folders) {
            for p in list(&f["allow"]) {
                let id = text(&f["id"]).to_owned();
                let prefix = text(p).to_owned();
                body = body.child(line(prefix.clone(), text(&f["name"]).to_owned()).child(action(
                    cx,
                    ("unallow", count),
                    control("", "Revoke"),
                    move |s| s.revoke_command(&id, &prefix),
                )));
                count += 1;
            }
        }
        if count == 0 {
            body = body.child(label("No commands are always allowed.", 14., SOFT))
        }
        (
            "Agent settings".into(),
            col().min_h_0().child(body).when(s.data("agent-saving") == true, |d| d.child(label("Saving…", 13., SOFT))),
        )
    }
}

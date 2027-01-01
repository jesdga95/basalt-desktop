//! The cards docked above the message box, where the assistant waits for the user.
use super::{shell::*, *};

impl Desktop {
    pub(super) fn approval(&self, pending: &[&V], salty: bool, cx: &Cx) -> Div {
        use basalt_desktop::approvals::{prefix_key, reason_key};
        let p = pending[0];
        let a = &self.s.conv(salty).approval;
        let id = text(&p["id"]).to_owned();
        let reject = id.clone();
        let always = id.clone();
        let edit = p["kind"] == "edit";
        let title = |v: &V| {
            if v["kind"] == "browser" {
                "Wants to use the browser"
            } else if v["background"] == true {
                "Wants to start a command in the background"
            } else if v["kind"] != "edit" {
                "Wants to run a command"
            } else if v["create"] == true {
                "Wants to create a file"
            } else {
                "Wants to change a file"
            }
        };
        let mut body = col()
            .gap(px(8.))
            .p(px(14.))
            .bg(rgb(CARD))
            .rounded_md()
            .child(
                row()
                    .gap(px(8.))
                    .child(icon("hand"))
                    .child(label(title(p), 14., FG).font_family("BasaltSemibold"))
                    .when(pending.len() > 1, |d| d.child(label(format!("1 of {}", pending.len()), 13., SOFT)))
                    .child(div().flex_1())
                    .child(label("Waiting for you", 13., 0xd9a35a).debug_selector(|| "approval-waiting".into())),
            )
            .when(p["kind"] == "browser" && !salty, |d| {
                d.child(label("Page text goes to the model and chat history.", 13., SOFT)).when(
                    p["preview"] == true && self.s.panel != Panel::Browser,
                    |d| {
                        d.child(row().child(button(cx, "View browser", |s| {
                            if s.panel != Panel::Browser {
                                s.show_panel(Panel::Browser)
                            }
                        })))
                    },
                )
            })
            .when(edit, |d| {
                d.child(
                    row()
                        .gap(px(8.))
                        .child(
                            label(text(&p["path"]).to_owned(), 13., FG).font_family("Geist Mono").truncate().flex_1(),
                        )
                        .child(label(format!("+{}", number(&p["added"])), 13., GREEN))
                        .child(label(format!("-{}", number(&p["removed"])), 13., RED)),
                )
            })
            .child(scroll(if salty { "salty-approval" } else { "approval" }).flex_initial().max_h(px(170.)).child(
                if edit {
                    let diffs = &self.streams[usize::from(salty)].diffs;
                    let diff = || code::Diff::new(text(&p["diff"]), text(&p["path"]));
                    diffs.get(text(&p["id"]), kept::fingerprint(&p["diff"]), diff).block(None)
                } else {
                    code::command(text(&p["command"]))
                },
            ));
        if p["kind"] == "browser" && self.s.chat.browser.manual {
            if self.s.panel == Panel::Browser {
                return body.child(label("Paused while you control the browser", 14., SOFT));
            }
            return body.child(button(cx, "Return control to model", |s| s.browser_input(json!({"action":"resume"}))));
        }
        if a.sending {
            body = body.child(label("Sending decision", 14., SOFT));
        } else {
            let actions = row()
                .gap(px(6.))
                .flex_wrap()
                .child(button(cx, "Allow once", move |s| s.decide(salty, id.clone(), true, None)))
                .when(!edit && !text(&p["prefix"]).is_empty(), |d| {
                    d.child(button(cx, "Allow always", move |s| {
                        s.decide(salty, always.clone(), true, Some(s.field(prefix_key(salty)).to_owned()))
                    }))
                    .child(div().flex_1().min_w(px(110.)).child(self.field(prefix_key(salty))))
                })
                .when(!a.denying, |d| d.child(button(cx, "Deny", move |s| s.begin_denial(salty, &reject))));
            let target = a.id.clone();
            body = body.child(actions).when(a.denying, |d| {
                d.child(
                    row()
                        .gap(px(6.))
                        .child(self.field(reason_key(salty)))
                        .child(button(cx, "Deny", move |s| s.decide(salty, target.clone(), false, None))),
                )
            });
        }
        body.when(pending.len() > 1, |d| {
            d.child(scroll(if salty { "salty-later" } else { "later" }).flex_initial().max_h(px(72.)).children(
                pending[1..].iter().map(|p| {
                    row().gap(px(6.)).child(icon("hand")).child(label(title(p), 13., SOFT)).child(
                        label(text(&p[if p["kind"] == "edit" { "path" } else { "command" }]).to_owned(), 13., SOFT)
                            .truncate()
                            .flex_1(),
                    )
                }),
            ))
        })
    }
}

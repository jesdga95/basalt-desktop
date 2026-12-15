use super::{shell::*, *};
use basalt_desktop::chat::{edit_key, held};
fn toggle(key: String, s: &mut State) {
    let enabled = s.data(&key) != true;
    s.cache.insert(key, json!(enabled));
}
impl Desktop {
    fn empty_chat(&self, cx: &Cx) -> Div {
        let s = &self.s;
        let who = if s.model().is_empty() { "the model" } else { s.model() };
        let start = s.configured() && s.server["state"] != "running" && s.server["state"] != "starting";
        col()
            .w_full()
            .max_w(px(540.))
            .gap(px(12.))
            .child(label("What are we working on?", 26., FG).font_weight(FontWeight::SEMIBOLD))
            .child(label(format!("Pick the folder {who} works in. It reads and edits files only there."), 15., SOFT))
            .child(
                col()
                    .gap(px(5.))
                    .children(list(&s.folders).iter().take(5).enumerate().map(|(i, f)| {
                        let path = text(&f["path"]).to_owned();
                        action(
                            cx,
                            ("folder", i),
                            control("folder", text(&f["name"]).to_owned())
                                .h(px(40.))
                                .when(s.chat.folder["path"] == path, |d| d.bg(rgb(HOVER)))
                                .child(label(path.clone(), 13., SOFT).truncate()),
                            move |s| s.folder(path.clone()),
                        )
                    }))
                    .child(action(cx, "choose", control("plus", "Choose another folder").h(px(40.)), |s| {
                        s.picker("folder")
                    })),
            )
            .when(s.model().is_empty(), |d| {
                d.child(label(
                    if start {
                        "The engine is not running."
                    } else if s.server["state"] == "starting" {
                        "The model is loading. Your first message goes as soon as it is ready."
                    } else {
                        "Pick a model in Models."
                    },
                    14.,
                    SOFT,
                ))
                .when(start, |d| d.child(row().child(button(cx, "Start the engine", |s| s.server_op("start")))))
                .when(!start, |d| d.child(row().child(button(cx, "Open Models", |s| s.go(Page::Models)))))
            })
    }
    fn turn(&self, salty: bool, i: usize, t: &V, cx: &Cx) -> Div {
        let c = self.s.conv(salty);
        let mine = t["role"] == "user";
        let key = format!("reasoning-{}-{i}", c.id);
        let open = self.s.data(&key) == true;
        let (thought, body, closed) = if t["role"] == "assistant" {
            markdown::split(text(&t["reasoning"]), text(&t["content"]))
        } else {
            ("", text(&t["content"]), true)
        };
        let content = body.to_owned();
        let mut d = col().w_full().flex_none().gap(px(6.)).when(mine, |d| d.items_end());
        if mine && !list(&t["files"]).is_empty() {
            d = d.child(attachments::sent(list(&t["files"]), &format!("{}-{i}", c.id), cx))
        }
        if mine && c.edit == Some(i) {
            let key = edit_key(salty);
            return d.child(div().w_full().child(self.field(key))).child(
                row()
                    .flex_wrap()
                    .child(label("Sending again replaces the reply and everything after it.", 13., SOFT))
                    .child(action(cx, ("cancel-edit", salty as usize), control("", "Cancel"), move |s| {
                        s.cancel_edit(salty)
                    }))
                    .child(if self.s.can_edit_send(salty) {
                        action(cx, ("submit-edit", salty as usize), control("", "Send"), move |s| s.submit_edit(salty))
                            .into_any_element()
                    } else {
                        label("Send", 14., SOFT).into_any_element()
                    }),
            );
        }
        if !thought.is_empty() {
            d = d
                .child(action(
                    cx,
                    SharedString::from(key.clone()),
                    control(if open { "down" } else { "chev" }, if closed { "Thought" } else { "Thinking" }),
                    move |s| toggle(key.clone(), s),
                ))
                .when(open, |d| d.child(label(thought.to_owned(), 14., SOFT)));
        }
        if t["role"] == "tool" {
            d = d.child(label(text(&t["note"]).to_owned(), 13., SOFT));
            if t["edit"]["diff"].is_string() {
                d = d.child(code_block(text(&t["edit"]["diff"])))
            }
            if t["command"].is_string() {
                d = d.child(code_block(&format!("{}\n{}", text(&t["command"]), text(&t["output"]))))
            }
        } else if !content.is_empty() || mine || t["error"].is_string() || t["stopped"] == true {
            d = d
                .child(if mine {
                    label(content.clone(), 15., FG)
                        .max_w(relative(0.86))
                        .bg(rgb(0x202125))
                        .px(px(16.))
                        .py(px(10.))
                        .rounded(px(15.))
                } else {
                    markdown::render(&content, &format!("reply-{}-{i}", c.id), cx)
                })
                .child(
                    row()
                        .child(
                            control("copy", "")
                                .id((if salty { "salty-copy" } else { "copy" }, i))
                                .cursor_pointer()
                                .on_click(move |_, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(content.clone()))
                                }),
                        )
                        .when(mine && !c.streaming && c.queued.is_none(), |d| {
                            d.child(action(
                                cx,
                                (if salty { "salty-edit" } else { "edit" }, i),
                                control("edit", ""),
                                move |s| s.begin_edit(salty, i),
                            ))
                        })
                        .when(!mine && !c.streaming && c.queued.is_none(), |d| {
                            d.child(action(
                                cx,
                                (if salty { "salty-regen" } else { "regen" }, i),
                                control("redo", ""),
                                move |s| s.regenerate(salty, i),
                            ))
                        })
                        .when(!mine && !salty && !c.streaming, |d| {
                            d.child(action(cx, ("branch", i), control("fork", ""), move |s| {
                                s.post(
                                    "/a/v1/chats",
                                    json!({"folder":s.chat.folder,"turns":&s.chat.turns[..=i]}),
                                    |s, v| s.open_chat(text(&v["id"]).to_owned()),
                                )
                            }))
                        })
                        .child(label(text(&t["stats"]).to_owned(), 12., SOFT)),
                );
        }
        d.when(t["error"].is_string(), |d| d.child(label(text(&t["error"]).to_owned(), 14., RED)))
            .when(t["stopped"] == true, |d| d.child(label("Stopped", 13., SOFT)))
    }
    fn approval(&self, pending: &[&V], salty: bool, cx: &Cx) -> Div {
        use basalt_desktop::approvals::{prefix_key, reason_key};
        let p = pending[0];
        let a = &self.s.conv(salty).approval;
        let id = text(&p["id"]).to_owned();
        let reject = id.clone();
        let always = id.clone();
        let edit = p["kind"] == "edit";
        let title = |v: &V| {
            if v["kind"] != "edit" {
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
                    .child(label(title(p), 14., FG).font_weight(FontWeight::SEMIBOLD))
                    .when(pending.len() > 1, |d| d.child(label(format!("1 of {}", pending.len()), 13., SOFT))),
            )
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
            .child(
                scroll(if salty { "salty-approval" } else { "approval" })
                    .flex_initial()
                    .max_h(px(170.))
                    .child(code_block(text(&p[if edit { "diff" } else { "command" }]))),
            );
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
    pub fn conversation(&self, salty: bool, cx: &Cx) -> Div {
        let s = &self.s;
        let c = s.conv(salty);
        let key = if salty { "salty" } else { "message" };
        let pending = held(&c.turns);
        let empty = c.turns.is_empty();
        let mut messages = scroll(if salty { "salty-turns" } else { "turns" })
            .track_scroll(&self.transcripts[usize::from(salty)])
            .w_full()
            .items_center()
            .px(px(20.))
            .py(px(18.));
        if empty {
            messages = messages.justify_center().child(if salty {
                col().gap(px(8.)).child(head("Ask Salty")).child(label(
                    "Ask about Basalt, your server or a model.",
                    14.,
                    SOFT,
                ))
            } else {
                self.empty_chat(cx)
            });
        } else {
            messages = messages.child(
                col()
                    .w_full()
                    .max_w(px(760.))
                    .gap(px(15.))
                    .flex_none()
                    .children(c.turns.iter().enumerate().map(|(i, t)| self.turn(salty, i, t, cx))),
            );
        }
        let composer = col()
            .w_full()
            .max_w(px(800.))
            .px(px(20.))
            .pb(px(20.))
            .gap(px(8.))
            .when(!pending.is_empty(), |d| d.child(self.approval(&pending, salty, cx)))
            .when_some(c.queued.as_ref(), |d, q| {
                d.child(action(cx, "restore", control("undo", format!("Queued · {}", text(&q["text"]))), move |s| {
                    s.restore_queue(salty)
                }))
            })
            .when(!salty && !c.folder.is_null(), |d| {
                d.child(row().child(action(
                    cx,
                    "folder-switch",
                    control("folder", text(&c.folder["name"]).to_owned()),
                    |s| s.picker("folder"),
                )))
            })
            .child(
                col()
                    .gap(px(10.))
                    .rounded(px(16.))
                    .bg(rgb(0x1a1b1f))
                    .border_1()
                    .border_color(rgb(0x303136))
                    .p(px(12.))
                    .when(!c.files.is_empty(), |d| d.child(attachments::draft(&c.files, cx)))
                    .child(self.inputs[key].clone())
                    .child(
                        row()
                            .gap(px(3.))
                            .when(!salty, |d| {
                                d.child(action(cx, "attach", control("plus", ""), |s| s.picker("attach")))
                                    .child(action(
                                        cx,
                                        "mode",
                                        control("hand", if s.field("mode") == "auto" { "Auto" } else { "Ask" }),
                                        |s| s.modal = Some("mode".into()),
                                    ))
                                    .child(action(
                                        cx,
                                        "think",
                                        control(
                                            "bulb",
                                            if s.field("think").is_empty() {
                                                "Thinking".to_owned()
                                            } else {
                                                s.field("think").to_owned()
                                            },
                                        ),
                                        |s| s.modal = Some("think".into()),
                                    ))
                            })
                            .child(div().flex_1())
                            .when(c.streaming, |d| {
                                d.child(action(
                                    cx,
                                    if salty { "stop-salty" } else { "stop" },
                                    control("stop", ""),
                                    move |s| s.stop(salty),
                                ))
                            })
                            .child(action(
                                cx,
                                if salty { "send-salty" } else { "send" },
                                control("up", "").bg(rgb(HOVER)).rounded_full(),
                                move |s| s.send(salty),
                            )),
                    ),
            );
        col().h_full().flex_1().min_w_0().items_center().child(messages).child(composer).when(!salty, |d| {
            d.on_drop(cx.listener(|ui, paths: &ExternalPaths, w, cx| {
                if ui.s.modal.is_some() {
                    return;
                }
                for path in paths.paths() {
                    if let Some(file) = path.to_str() {
                        ui.s.attach(file)
                    } else {
                        ui.s.error = "The file path is not valid UTF-8.".into()
                    }
                }
                ui.sync(w, cx)
            }))
        })
    }
    pub fn chat_dialog(&self, mode: &str, cx: &Cx) -> (String, Div) {
        let s = &self.s;
        if matches!(mode, "mode" | "think") {
            let kind = if mode == "mode" { "mode" } else { "think" };
            let mut opts = vec![("ask", "Ask for edits"), ("auto", "Auto")];
            if kind == "think" {
                opts = vec![("off", "Off")];
                if let Some(row) = list(&s.frame["models"]).iter().find(|v| v["id"] == s.model()) {
                    for pair in [
                        ("minimal", "Minimal"),
                        ("low", "Low"),
                        ("medium", "Medium"),
                        ("high", "High"),
                        ("xhigh", "Extra high"),
                        ("max", "Max"),
                    ] {
                        if list(&row["reasoning"]["supported_efforts"]).iter().any(|v| v == pair.0) {
                            opts.push(pair)
                        }
                    }
                }
                if opts.len() == 1 {
                    opts.push(("on", "On"))
                }
            }
            return (
                if kind == "mode" { "Edits and commands" } else { "Thinking" }.into(),
                col().children(opts.into_iter().map(|(value, title)| {
                    action(cx, value, control(if value == s.field(kind) { "check" } else { "" }, title), move |s| {
                        s.fields.insert(kind, value.into());
                        s.modal = None;
                        s.focus = Some("message")
                    })
                })),
            );
        }
        let id = text(&s.data("selected-chat")["id"]).to_owned();
        let route = format!("/a/v1/chats/{}", encode(&id));
        if mode == "delete-chat" {
            return (
                "Delete this chat?".into(),
                col().gap(px(15.)).child(label("This cannot be undone.", 14., SOFT)).child(row().child(button(
                    cx,
                    "Delete",
                    move |s| {
                        let id = id.clone();
                        s.call("agent:request", json!(["DELETE", route]), move |s, _| {
                            s.modal = None;
                            if s.chat.id == id { s.open_chat(String::new()) } else { s.load_chats() }
                        })
                    },
                ))),
            );
        }
        (
            "Rename chat".into(),
            col().gap(px(12.)).child(self.field("rename")).child(
                row()
                    .justify_between()
                    .child(button(cx, "Rename", move |s| {
                        let title = s.field("rename").trim().to_owned();
                        if title.is_empty() {
                            return;
                        }
                        let id = id.clone();
                        s.call("agent:request", json!(["PATCH",route,{"title":title}]), move |s, _| {
                            if s.chat.id == id {
                                s.chat.title = title
                            }
                            s.modal = None;
                            s.load_chats()
                        })
                    }))
                    .child(button(cx, "Delete chat", |s| s.modal = Some("delete-chat".into()))),
            ),
        )
    }
}
impl Desktop {
    pub fn switcher_view(&self, cx: &Cx) -> (String, Div) {
        let search = &self.s.search;
        let rows = std::iter::once(None).chain(search.hits.iter().map(Some)).enumerate().map(|(i, hit)| {
            let (title, snippet, folder) = hit
                .map(|v| (text(&v["title"]), text(&v["snippet"]), text(&v["folder"]["name"])))
                .unwrap_or(("New chat", "", ""));
            let body = col()
                .min_w_0()
                .flex_1()
                .child(label(title.to_owned(), 14., FG).truncate())
                .when(!snippet.is_empty(), |d| d.child(label(snippet.to_owned(), 13., SOFT).truncate()));
            let d = row()
                .rounded_md()
                .p(px(10.))
                .flex_none()
                .gap(px(10.))
                .hover(|d| d.bg(rgb(HOVER)))
                .when(i == search.selected, |d| d.bg(rgb(HOVER)))
                .child(body)
                .child(label(folder.to_owned(), 13., SOFT));
            action(cx, ("result", i), d, move |s| s.open_result(i))
        });
        (
            "Search chats".into(),
            col()
                .gap(px(8.))
                .child(self.field("query"))
                .child(scroll("results").h(px(310.)).flex_initial().children(rows)),
        )
    }
}

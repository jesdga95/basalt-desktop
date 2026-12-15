use super::{shell::*, *};
use basalt_desktop::chat::{edit_key, held};
fn message_action(name: &'static str) -> Div {
    row()
        .size(px(28.))
        .justify_center()
        .rounded(px(7.))
        .text_color(rgb(0x5f6268))
        .hover(|d| d.bg(rgb(CARD)).text_color(rgb(0xe9eaec)))
        .group("message-action")
        .child(
            icon(name)
                .size(px(16.))
                .text_color(rgb(0x5f6268))
                .group_hover("message-action", |d| d.text_color(rgb(0xe9eaec))),
        )
}
impl Desktop {
    fn empty_chat(&self, cx: &Cx) -> Div {
        let s = &self.s;
        let who = if s.chat_model().is_empty() { "the model" } else { s.chat_model() };
        let start = s.configured() && s.server["state"] != "running" && s.server["state"] != "starting";
        col()
            .w_full()
            .max_w(px(520.)).flex_none()
            .child(label("What are we working on?",30.,FG).line_height(px(33.)).font_family("BasaltSemibold").text_center())
            .child(label(format!("Pick the folder {who} works in. It reads and edits files only there."), 15., SOFT).text_center().mt(px(10.)).mb(px(28.)))
            .child(
                col()
                    .gap(px(5.))
                    .children(list(&s.folders).iter().take(5).enumerate().map(|(i, f)| {
                        let path = text(&f["path"]).to_owned();
                        action(
                            cx,
                            ("folder", i),
                            control("folder", text(&f["name"]).to_owned()).bg(rgb(CARD)).px(px(16.)).gap(px(12.)).rounded(px(10.)).h(px(50.)).child(div().flex_1())
                                .when(s.chat.folder["path"] == path, |d| d.bg(rgb(HOVER)))
                                .child(label(path.clone(), 13., MUTED).font_family("Geist Mono").truncate()),
                            move |s| s.folder(path.clone()),
                        )
                    }))
                    .child(action(cx, "choose", control("plus", "Choose another folder").h(px(50.)).bg(rgb(CARD)).px(px(16.)).rounded(px(10.)), |s| {
                        s.picker("folder")
                    })),
            )
            .when(s.chat_model().is_empty(), |d| {
                d.child(label(
                    if start {
                        "The engine is not running. Start it here. You can type your first message while the model loads."
                    } else if s.model_coming() {
                        "The model is loading. Your first message goes as soon as it is ready."
                    } else {
                        "Pick a model in Models."
                    },
                    14.,
                    MUTED,
                ).text_center().mt(px(22.)).mb(px(12.)))
                .when(start, |d| d.child(row().justify_center().child(primary_button(cx, "Start the engine", |s| s.server_op("start")))))
                .when(!start && !s.model_coming(), |d| {
                    d.child(row().justify_center().child(primary_button(cx, "Open Models", |s| s.go(Page::Models))))
                })
            })
    }
    pub fn turn(&self, salty: bool, i: usize, end: usize, cx: &Cx) -> Div {
        let c = self.s.conv(salty);
        let t = &c.turns[i];
        let mine = t["role"] == "user";
        let content =
            if mine { text(&t["content"]) } else { markdown::split(text(&t["reasoning"]), text(&t["content"])).1 }
                .to_owned();
        let mut d =
            col().group("turn").w_full().flex_none().gap(px(if salty { 4. } else { 6. })).when(mine, |d| d.items_end());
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
        if !content.is_empty() || mine || t["error"].is_string() || t["stopped"] == true {
            d = d
                .child(if mine {
                    label(content.clone(), if salty { 14. } else { 15. }, 0xe9eaec)
                        .max_w(relative(if salty { 0.85 } else { 0.86 }))
                        .bg(rgb(0x1e1f23))
                        .px(px(if salty { 12. } else { 16. }))
                        .py(px(if salty { 8. } else { 10. }))
                        .rounded(px(if salty { 12. } else { 14. }))
                        .when(salty && i == 0, |d| d.measure("salty-question", cx))
                        .when(salty, |d| d.line_height(px(21.7)))
                } else {
                    markdown::message(&content, &format!("reply-{}-{i}", c.id), salty, cx)
                        .when(salty && i == 1, |d| d.measure("salty-answer", cx))
                })
                .when(mine || (!salty && !c.streaming), |d| {
                    d.child(
                        row()
                            .opacity(0.)
                            .group_hover("turn", |d| d.opacity(1.))
                            .gap(px(2.))
                            .when(mine && (salty || (!c.streaming && c.queued.is_none())), |d| {
                                d.child(action(
                                    cx,
                                    (if salty { "salty-edit" } else { "edit" }, i),
                                    message_action("edit"),
                                    move |s| s.begin_edit(salty, i),
                                ))
                            })
                            .child(
                                message_action("copy")
                                    .id((if salty { "salty-copy" } else { "copy" }, i))
                                    .cursor_pointer()
                                    .on_click(move |_, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(content.clone()))
                                    }),
                            )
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
                                        json!({"folder":s.chat.folder,"turns":&s.chat.turns[..end]}),
                                        |s, v| s.open_chat(text(&v["id"]).to_owned()),
                                    )
                                }))
                            })
                            .child(label(text(&t["stats"]).to_owned(), 12., SOFT)),
                    )
                });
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
                    .child(label(title(p), 14., FG).font_family("BasaltSemibold"))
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
    pub fn conversation(&self, salty: bool, height: f32, cx: &Cx) -> Div {
        let s = &self.s;
        let c = s.conv(salty);
        let key = "message";
        let pending = held(&c.turns);
        let empty = c.turns.is_empty();
        let mut messages = scroll(if salty { "salty-turns" } else { "turns" })
            .track_scroll(&self.transcripts[usize::from(salty)])
            .w_full()
            .items_center()
            .px(px(if salty { 20. } else { 28. }))
            .py(px(12.))
            .when(salty, |d| d.pt(px(20.)));
        if empty {
            messages = messages
                .when(salty, |d| d.justify_center().child(self.salty_greeting(cx)))
                .when(!salty, |d| d.pt(px(height * 0.14 + 12.)).child(self.empty_chat(cx)));
        } else {
            messages = messages.child(
                col()
                    .w_full()
                    .max_w(px(704.))
                    .gap(px(if salty { 16. } else { 15. }))
                    .flex_none()
                    .children(self.transcript(salty, cx)),
            );
        }
        let ready = !c.streaming && (!s.field("salty").trim().is_empty() || !c.files.is_empty()) && pending.is_empty();
        let composer = col()
            .flex_none()
            .w_full()
            .max_w(px(760.))
            .px(px(if salty { 12. } else { 28. }))
            .pb(px(if salty { 12. } else { 22. }))
            .gap(px(8.))
            .when(!pending.is_empty(), |d| d.child(self.approval(&pending, salty, cx)))
            .when_some(c.queued.as_ref(), |d, q| {
                d.child(action(cx, "restore", control("undo", format!("Queued · {}", text(&q["text"]))), move |s| {
                    s.restore_queue(salty)
                }))
            })
            .when(salty, |d| {
                d.child(
                    col()
                        .bg(rgb(CARD))
                        .rounded(px(12.))
                        .px(px(8.))
                        .pl(px(14.))
                        .py(px(8.))
                        .measure("salty-composer", cx)
                        .when(!c.files.is_empty(), |d| d.child(attachments::draft(&c.files, true, cx)))
                        .child(
                            row()
                                .gap(px(8.))
                                .items_end()
                                .child(
                                    div()
                                        .measure("salty-input", cx)
                                        .min_w_0()
                                        .flex_1()
                                        .py(px(4.))
                                        .child(self.inputs["salty"].clone()),
                                )
                                .child(action(
                                    cx,
                                    "salty-submit",
                                    row()
                                        .size(px(28.))
                                        .justify_center()
                                        .rounded_full()
                                        .bg(rgb(if ready { ACCENT } else { 0x1e1f23 }))
                                        .child(icon(if c.streaming { "stop" } else { "up" }).size(px(15.)).text_color(
                                            rgb(if c.streaming {
                                                0xe9eaec
                                            } else if ready {
                                                0x111111
                                            } else {
                                                0x74777e
                                            }),
                                        )),
                                    |s| if s.salty.streaming { s.stop(true) } else { s.send(true) },
                                )),
                        ),
                )
            })
            .when(!salty, |d| {
                d.child(
                    col()
                        .gap(px(2.))
                        .rounded(px(14.))
                        .bg(rgb(CARD))
                        .pt(px(12.))
                        .pl(px(16.))
                        .pr(px(10.))
                        .pb(px(8.))
                        .when(c.reading_files > 0, |d| {
                            d.child(label(format!("Reading {} remaining…", c.reading_files), 13., SOFT))
                        })
                        .when(!c.files.is_empty(), |d| d.child(attachments::draft(&c.files, salty, cx)))
                        .child(self.inputs[key].clone())
                        .child(
                            row()
                                .gap(px(3.))
                                .child(self.composer_menu("plus", control("plus", ""), cx))
                                .child(self.composer_menu(
                                    "mode",
                                    control(
                                        if s.field("mode") == "auto" { "bolt" } else { "hand" },
                                        if s.field("mode") == "auto" { "Auto" } else { "Ask for edits" },
                                    ),
                                    cx,
                                ))
                                .when(!s.chat_model().is_empty(), |d| {
                                    d.child(self.composer_menu("think", control("bulb", s.level_label()), cx))
                                })
                                .child(div().flex_1())
                                .when_some(s.context_usage(salty), |d, usage| d.child(context_ring(usage, salty)))
                                .when(c.streaming, |d| {
                                    d.child(action(cx, "stop", control("stop", ""), move |s| s.stop(salty)))
                                })
                                .child(action(
                                    cx,
                                    "send",
                                    control("up", "")
                                        .size(px(36.))
                                        .bg(rgb(if !s.field(key).trim().is_empty() && !c.folder.is_null() {
                                            ACCENT
                                        } else {
                                            0x1e1f23
                                        }))
                                        .rounded(px(10.)),
                                    move |s| s.send(salty),
                                )),
                        ),
                )
            });
        let body = col();
        #[cfg(debug_assertions)]
        let body = if let Some(observer) = cx.try_global::<LayoutObserver>().filter(|_| salty) {
            let report = observer.0;
            body.on_children_prepainted(move |bounds, _, _| report("salty-turns", bounds[0]))
        } else {
            body
        };
        body.min_h_0()
            .flex_1()
            .min_w_0()
            .when(!salty, |d| d.h_full())
            .items_center()
            .child(messages)
            .child(composer)
            .when(!salty, |d| {
                d.on_drop(cx.listener(|ui, paths: &ExternalPaths, w, cx| {
                    if ui.s.modal.is_some() {
                        return;
                    }
                    let files =
                        paths.paths().iter().filter_map(|path| path.to_str().map(str::to_owned)).collect::<Vec<_>>();
                    if files.len() != paths.paths().len() {
                        ui.s.error = "The file path is not valid UTF-8.".into();
                    }
                    ui.s.attach_many(files);
                    ui.sync(w, cx)
                }))
            })
    }
    fn composer_menu(&self, mode: &'static str, trigger: Div, cx: &Cx) -> Div {
        let open = self.s.modal.as_deref() == Some(mode);
        div()
            .relative()
            .child(action(cx, mode, trigger.debug_selector(move || format!("menu-{mode}")), move |s| {
                s.modal = (!open).then(|| mode.to_owned())
            }))
            .when(open, |d| {
                let (_, content) = self.chat_dialog(mode, cx);
                d.child(deferred(
                    div().absolute().bottom(px(40.)).left_0().w(px(300.)).child(overlays::popover(content, cx)),
                ))
            })
    }
    pub fn chat_dialog(&self, mode: &str, cx: &Cx) -> (String, Div) {
        let s = &self.s;
        if mode == "plus" {
            let models = list(&s.frame["models"]).iter().filter(|m| !text(&m["id"]).is_empty()).collect::<Vec<_>>();
            let mut d = col().gap(px(6.));
            if models.len() > 1 {
                d = d.child(head("Model")).child(scroll("chat-models").flex_initial().max_h(px(270.)).children(
                    models.into_iter().enumerate().map(|(i, m)| {
                        let id = text(&m["id"]).to_owned();
                        let state = m["status"]["value"].as_str().unwrap_or("idle").to_owned();
                        action(
                            cx,
                            ("pick-model", i),
                            control(if s.chat_model() == id { "check" } else { "" }, id.clone())
                                .justify_between()
                                .child(label(state, 13., SOFT)),
                            move |s| s.pick_model(&id),
                        )
                    }),
                ));
            }
            return (
                "Chat options".into(),
                d.child(action(cx, "attach", control("clip", "Attach files"), |s| s.picker("attach"))).child(action(
                    cx,
                    "agent-settings",
                    control("sliders", "Agent settings"),
                    State::agent_settings,
                )),
            );
        }
        if matches!(mode, "mode" | "think") {
            let (key, current, opts) = if mode == "mode" {
                (
                    "mode",
                    if s.field("mode") == "auto" { "auto" } else { "ask" },
                    vec![
                        ("ask", "Ask for edits", "Edits and commands wait for your OK"),
                        ("auto", "Auto", "Edits and commands run, and git keeps every change"),
                    ],
                )
            } else {
                ("think", s.level(), s.levels())
            };
            return (
                if key == "mode" { "Edits and commands" } else { "Thinking" }.into(),
                col().gap(px(5.)).children(opts.into_iter().map(|(value, title, hint)| {
                    action(
                        cx,
                        value,
                        overlays::menu_option(
                            match value {
                                "auto" => "bolt",
                                "ask" => "hand",
                                _ => "bulb",
                            },
                            title,
                            hint,
                            value == current,
                        ),
                        move |s| s.choose_composer(key, value),
                    )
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

impl Desktop {
    fn salty_greeting(&self, cx: &Cx) -> Div {
        let s = &self.s;
        let mut body = col()
            .w_full()
            .flex_none()
            .measure("salty-greeting", cx)
            .items_center()
            .child(img(self.salty_art.clone()).object_fit(ObjectFit::Contain).size(px(132.)).mb(px(6.75)));
        if s.model().is_empty() {
            if s.config["text"].is_string() && !s.configured() {
                return body.child(label("Salty needs a model. The server needs a model before it can start. Add one on the Models page.", 14., SOFT).text_center().line_height(px(21.7)).mb(px(16.))).child(button(
                    cx,
                    "Open Models",
                    |s| s.go(Page::Models),
                ));
            }
            body = body.child(
                label(format!("Salty needs a model running on {}.", s.name()), 14., SOFT)
                    .text_center()
                    .line_height(px(21.7))
                    .mb(px(16.)),
            );
            if s.configured()
                && s.engine["active"].is_string()
                && !matches!(text(&s.server["state"]), "running" | "starting")
                && s.data("engine-busy") != true
            {
                body = body.child(button(cx, "Start the engine", |s| s.server_op("start")));
            }
            return body;
        }
        body.child(head("Ask me about Basalt.").text_color(rgb(0xe9eaec)).mt(px(8.)).mb(px(6.)).line_height(px(23.75)))
            .child(
                label(
                    format!(
                        "I read the live state of {} and Basalt's docs, and suggest config changes for you to save.",
                        s.name()
                    ),
                    14.,
                    SOFT,
                )
                .line_height(px(21.7))
                .text_center()
                .mb(px(16.)),
            )
            .children(list(s.data("salty-suggestions")).iter().enumerate().map(|(i, q)| {
                let q = text(q).to_owned();
                action(
                    cx,
                    ("salty-suggestion", i),
                    label(q.clone(), 14., 0xe9eaec)
                        .when(i == 0, |d| d.measure("salty-first", cx))
                        .w_full()
                        .line_height(px(21.7))
                        .px(px(14.))
                        .py(px(10.))
                        .mb(px(8.))
                        .rounded(px(8.))
                        .bg(rgb(CARD))
                        .hover(|d| d.bg(rgb(0x1e1f23))),
                    move |s| s.ask_salty(&q),
                )
            }))
            .when_some(s.data("salty-error").as_str(), |d, e| {
                d.child(label(e.to_owned(), 13., SOFT)).child(button(cx, "Retry", State::greet_salty))
            })
    }
}

struct ContextTip(basalt_desktop::context_usage::Usage);
impl Render for ContextTip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        col()
            .w(px(285.))
            .gap(px(5.))
            .rounded_md()
            .p(px(12.))
            .bg(rgb(CARD))
            .border_1()
            .border_color(rgb(LINE))
            .child(label(self.0.description(), 14., FG))
            .child(label(self.0.detail(), 13., SOFT))
    }
}
fn context_ring(usage: basalt_desktop::context_usage::Usage, salty: bool) -> impl IntoElement {
    let fraction = usage.fraction();
    let color = if fraction > 0.8 { 0xd9a35a } else { SOFT };
    let ring = canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let arc = |portion: f64| {
                (0..=48)
                    .map(|i| {
                        let angle = std::f64::consts::TAU * portion * i as f64 / 48.;
                        bounds.center() + point(px(6. * angle.sin() as f32), px(-6. * angle.cos() as f32))
                    })
                    .collect::<Vec<_>>()
            };
            steps::stroke(window, &arc(1.), 1.6, rgb(0x3a3d42), true);
            if fraction > 0. {
                steps::stroke(window, &arc(fraction), 1.6, rgb(color), false)
            }
        },
    )
    .size(px(16.))
    .flex_none();
    row()
        .id(if salty { "salty-context" } else { "chat-context" })
        .gap(px(4.))
        .mr(px(8.))
        .child(ring)
        .child(label(format!("{:.0}%", (fraction * 100.).round()), 12., color))
        .tooltip(move |_, cx| cx.new(|_| ContextTip(usage)).into())
}

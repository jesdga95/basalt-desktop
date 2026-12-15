use super::{shell::*, *};
use basalt_desktop::chat::held;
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
        let content = text(&t["content"]).to_owned();
        let mut d = col().w_full().flex_none().gap(px(6.)).when(mine, |d| d.items_end());
        if !text(&t["reasoning"]).is_empty() {
            d = d
                .child(action(
                    cx,
                    SharedString::from(key.clone()),
                    control(if open { "down" } else { "chev" }, "Thinking"),
                    move |s| toggle(key.clone(), s),
                ))
                .when(open, |d| d.child(label(text(&t["reasoning"]).to_owned(), 14., SOFT)));
        }
        if t["role"] == "tool" {
            d = d.child(label(text(&t["note"]).to_owned(), 13., SOFT));
            if t["edit"]["diff"].is_string() {
                d = d.child(code_block(text(&t["edit"]["diff"])))
            }
            if t["command"].is_string() {
                d = d.child(code_block(&format!("{}\n{}", text(&t["command"]), text(&t["output"]))))
            }
        } else if !content.is_empty() {
            d =
                d.child(label(content.clone(), 15., FG).when(mine, |d| {
                    d.max_w(relative(0.86)).bg(rgb(0x202125)).px(px(16.)).py(px(10.)).rounded(px(15.))
                }))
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
                        .when(mine && !salty && !c.streaming, |d| {
                            d.child(action(cx, ("edit", i), control("edit", ""), move |s| {
                                s.chat.edit = Some(i);
                                s.fields.insert("message", text(&s.chat.turns[i]["content"]).to_owned());
                                s.focus = Some("message")
                            }))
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
    fn approval(&self, p: &V, salty: bool, cx: &Cx) -> Div {
        let id = text(&p["id"]).to_owned();
        let reject = id.clone();
        let always = id.clone();
        let prefix = text(&p["prefix"]).to_owned();
        let edit = p["kind"] == "edit";
        col()
            .gap(px(9.))
            .p(px(14.))
            .bg(rgb(CARD))
            .rounded_md()
            .child(head(if edit {
                format!("Allow edits to {}?", text(&p["path"]))
            } else {
                "Run this command?".into()
            }))
            .child(
                scroll(if salty { "salty-approval" } else { "approval" })
                    .flex_initial()
                    .max_h(px(210.))
                    .child(code_block(text(&p[if edit { "diff" } else { "command" }]))),
            )
            .child(self.field("reason"))
            .child(
                row()
                    .gap(px(6.))
                    .child(button(cx, "Allow", move |s| s.decide(salty, id.clone(), true, None)))
                    .child(button(cx, "Deny", move |s| s.decide(salty, reject.clone(), false, None)))
                    .when(!prefix.is_empty(), |d| {
                        d.child(action(cx, "always", control("", format!("Always allow {prefix}")), move |s| {
                            s.decide(salty, always.clone(), true, Some(prefix.clone()))
                        }))
                    }),
            )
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
            .when_some(pending.first(), |d, p| d.child(self.approval(p, salty, cx)))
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
            .when(c.edit.is_some(), |d| {
                d.child(button(cx, "Cancel edit", |s| {
                    s.chat.edit = None;
                    s.fields.remove("message");
                }))
            })
            .child(
                col()
                    .gap(px(10.))
                    .rounded(px(16.))
                    .bg(rgb(0x1a1b1f))
                    .border_1()
                    .border_color(rgb(0x303136))
                    .p(px(12.))
                    .children(c.files.iter().enumerate().map(|(i, f)| {
                        action(cx, ("remove", i), control("x", text(&f["name"]).to_owned()), move |s| {
                            s.chat.files.remove(i);
                        })
                    }))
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
        col().h_full().flex_1().min_w_0().items_center().child(messages).child(composer)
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

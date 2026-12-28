use super::{shell::*, *};
use basalt_desktop::chat::{edit_key, held};
/// What a conversation says as a whole: that a step waits for an answer, and how full the context is.
pub(super) struct Read {
    waits: bool,
    usage: Option<basalt_desktop::context_usage::Usage>,
}
fn message_action(name: &'static str) -> Div {
    row()
        .size(px(28.))
        .justify_center()
        .rounded(px(7.))
        .text_color(rgb(0x6c6f76))
        .hover(|d| d.bg(rgb(CARD)).text_color(rgb(0xe9eaec)))
        .group("message-action")
        .child(
            icon(name)
                .size(px(16.))
                .text_color(rgb(0x6c6f76))
                .group_hover("message-action", |d| d.text_color(rgb(0xe9eaec))),
        )
}
/// Names an icon under a message while the pointer rests on it.
fn named(icon: Stateful<Div>, name: &'static str) -> Stateful<Div> {
    icon.debug_selector(move || format!("message-{name}")).tooltip(move |_, cx| cx.new(|_| Tip(name.into())).into())
}
impl Desktop {
    pub(super) fn turn(&self, salty: bool, i: usize, end: usize, place: select::Place, width: f32, cx: &Cx) -> Div {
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
                    select::selectable(&place, content.clone(), if salty { 14. } else { 15. }, 0xe9eaec)
                        .max_w(relative(if salty { 0.85 } else { 0.86 }))
                        .bg(rgb(0x1e1f23))
                        .px(px(if salty { 12. } else { 16. }))
                        .py(px(if salty { 8. } else { 10. }))
                        .rounded(px(if salty { 12. } else { 14. }))
                        .when(salty && i == 0, |d| d.measure("salty-question", cx))
                        .when(salty, |d| d.line_height(px(21.7)))
                } else {
                    self.reply_body(salty, i, place.at(0), &content, width, cx)
                })
                // Keep previous replies and the final line stationary when actions reappear.
                .when(!mine && c.streaming, |d| d.child(div().h(px(32.)).flex_none()))
                .when(mine || !c.streaming, |d| {
                    d.child(
                        row()
                            .when(!mine && i + 1 == c.turns.len(), |d| {
                                d.measure(if salty { "salty-last-actions" } else { "chat-last-actions" }, cx)
                            })
                            .opacity(0.)
                            .group_hover("turn", |d| d.opacity(1.))
                            .gap(px(2.))
                            .when(mine && (salty || (!c.streaming && !self.s.waits(salty))), |d| {
                                let edit = action(
                                    cx,
                                    (if salty { "salty-edit" } else { "edit" }, i),
                                    message_action("edit"),
                                    move |s| s.begin_edit(salty, i),
                                );
                                d.child(named(edit, "Edit"))
                            })
                            .child(named(
                                message_action("copy")
                                    .id((if salty { "salty-copy" } else { "copy" }, i))
                                    .cursor_pointer()
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                    .on_click(cx.listener(move |ui, _, _, cx| {
                                        ui.copy_text(content.clone(), "Copied.", cx);
                                    })),
                                "Copy",
                            ))
                            .when(!mine && !c.streaming && !self.s.waits(salty), |d| {
                                let retry = action(
                                    cx,
                                    (if salty { "salty-regen" } else { "regen" }, i),
                                    control("redo", ""),
                                    move |s| s.regenerate(salty, i),
                                );
                                d.child(named(retry, "Retry"))
                            })
                            .when(!mine && !salty && !c.streaming, |d| {
                                let branch =
                                    action(cx, ("branch", i), control("fork", ""), move |s| s.branch_chat(end));
                                d.child(named(branch, "Branch: opens a copy of the chat up to here"))
                            })
                            // Salty's replies have their speed on a line of its own.
                            .when(!salty, |d| d.child(label(text(&t["stats"]).to_owned(), 12., SOFT))),
                    )
                });
        }
        d.when(!mine && i + 1 == c.turns.len(), |d| d.measure(if salty { "salty-last" } else { "chat-last" }, cx))
            .when(t["error"].is_string(), |d| {
                let again = !mine && i + 1 == c.turns.len() && !c.streaming && !self.s.waits(salty);
                d.child(
                    row()
                        .gap(px(8.))
                        .child(select::selectable(&place.at(1), text(&t["error"]).to_owned(), 14., RED).min_w_0())
                        .when(again, |d| {
                            let id = if salty { "salty-retry" } else { "retry" };
                            let face = control("redo", "Retry").flex_none().debug_selector(move || id.into());
                            d.child(action(cx, id, face, move |s| s.regenerate(salty, i)))
                        }),
                )
            })
            .when(t["stopped"] == true, |d| d.child(label("Stopped", 13., SOFT)))
    }
    pub fn conversation(&self, salty: bool, window: &Window, cx: &Cx) -> Div {
        let height = f32::from(window.viewport_size().height);
        let inset = if salty { 20. } else { 28. };
        let s = &self.s;
        let c = s.conv(salty);
        // found by reading the whole conversation
        let read = self.streams[usize::from(salty)]
            .read
            .get("", self.changes, || Read { waits: !held(&c.turns).is_empty(), usage: s.context_usage(salty) });
        let pending = if read.waits { held(&c.turns) } else { vec![] };
        let empty = c.turns.is_empty();
        let handle = &self.transcripts[usize::from(salty)];
        let detached = salty && self.pet.chatting();
        let width = if detached {
            f32::from(window.viewport_size().width)
        } else if salty {
            panels::panel_width(compact_panel(s, window))
        } else {
            workspace_width(s, window)
        };
        let selecting = &self.selecting[usize::from(salty)];
        selecting.begin();
        // the text stays under the pointer that selects in it
        if !selecting.dragging() {
            self.streams[usize::from(salty)].follow(handle, size(px(width), px(height)), c.streaming);
        }
        // Clicking the chat surface puts the cursor in the composer, unless the
        // press lands on a button, a link or a drag that selects text. Buttons
        // stop the press bubbling here; a press that moves is a selection, so
        // only a press released where it landed counts. `s.focus` is drained by
        // `apply`, which focuses the input itself.
        let mut messages = scroll(if salty { "salty-turns" } else { "turns" })
            .track_scroll(handle)
            .track_focus(&selecting.focus)
            .key_context(select::CONTEXT)
            .on_key_down(cx.listener(move |ui, e: &KeyDownEvent, w, cx| ui.select_key(salty, e, w, cx)))
            .on_action(cx.listener(move |ui, _: &input::SelectAll, _, cx| {
                ui.selecting[usize::from(salty)].select_all();
                cx.notify();
            }))
            .w_full()
            .items_center()
            .px(px(inset))
            .py(px(12.))
            .when(salty, |d| d.pt(px(20.)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |ui, e: &MouseDownEvent, w, cx| {
                    ui.chat_press[usize::from(salty)] = Some(e.position);
                    ui.select_press(salty, e, w, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |ui, e: &MouseDownEvent, w, cx| ui.select_menu(salty, e, w, cx)),
            )
            .on_mouse_up(MouseButton::Left, {
                let key: &'static str = if salty { "salty" } else { "message" };
                cx.listener(move |ui, e: &MouseUpEvent, w, cx| {
                    if ui.chat_press[usize::from(salty)]
                        .take()
                        .is_some_and(|p| (e.position - p).magnitude() <= f64::from(px(4.)))
                        && ui.selecting[usize::from(salty)].is_empty()
                    {
                        ui.s.focus = Some(key);
                        ui.sync(w, cx);
                    }
                })
            });
        if empty {
            messages = messages
                .when(salty, |d| d.justify_center().child(self.salty_greeting(cx)))
                .when(!salty && c.folder.is_null(), |d| d.pt(px(height * 0.14 + 12.)))
                .when(!salty && !c.folder.is_null(), |d| d.justify_center())
                .when(!salty, |d| d.child(self.empty_chat(cx)));
        } else {
            let column = (width - 2. * inset).clamp(1., 704.);
            messages = messages.pb(self.stage.below(window)).child(
                col()
                    // The scroll range comes from the first layout pass. Wrap text at
                    // its final column width there, before measuring the stack height.
                    .w(px(column))
                    .flex_none()
                    .measure(if salty { "salty-stack" } else { "chat-stack" }, cx)
                    .child(self.transcript(salty, column, cx).gap(if salty { 16. } else { 15. })),
            );
        }
        let jobs = !salty && !s.jobs_of(&c.id).is_empty();
        let waits = jobs || !pending.is_empty() || !c.queue.items.is_empty();
        let docked = waits || !salty && (c.folder.is_null() && !empty || s.asks());
        let composer = self.composer(salty, width, read.usage, &pending, cx);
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
            .child(if detached {
                composer.into_any_element()
            } else {
                self.stage.field(salty, width, docked, composer).into_any_element()
            })
            .child(self.select_events(salty, cx))
            .when(!salty, |d| {
                // GPUI finds nothing under the pointer after a key press until the mouse moves, and a file dragged in
                // from another app does not count as a move: without one of our own the drop would be lost.
                d.on_drag_move::<ExternalPaths>(|drag, w, cx| {
                    if w.last_input_was_keyboard() {
                        let moved = PlatformInput::MouseMove(drag.event.clone());
                        w.defer(cx, |w, cx| {
                            w.dispatch_event(moved, cx);
                        })
                    }
                })
                .on_drop(cx.listener(|ui, paths: &ExternalPaths, w, cx| {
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
            .when(!self.pet.chatting(), |d| d.child(div().mb(px(6.75)).flex_none().child(self.stage.slot())));
        if s.model().is_empty() {
            if s.config["text"].is_string() && !s.configured() {
                if self.pet.chatting() {
                    return body.child(label("Salty needs a model.", 14., SOFT)).child(
                        label("Open Models", 14., ACCENT)
                            .mt(px(16.))
                            .id("pet-models")
                            .cursor_pointer()
                            .on_click(cx.listener(|ui, _, _, cx| ui.raise_main(cx, |s| s.go(Page::Models)))),
                    );
                }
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
                body = body.child(button(cx, "Start the engine", State::start_engine));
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
            .children(s.greeting.questions().into_iter().enumerate().map(|(i, q)| {
                let q = q.to_owned();
                action(
                    cx,
                    ("salty-suggestion", i),
                    label(q.clone(), 14., 0xe9eaec)
                        .measure(if i == 0 { "salty-first" } else { "salty-second" }, cx)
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
            .when_some(s.greeting.error.as_deref(), |d, e| {
                d.child(label(e.to_owned(), 13., SOFT)).child(button(cx, "Retry", State::greet_salty))
            })
    }
}

#[cfg(test)]
mod greeting_tests {
    use super::super::{Page, Panel, default_window_size, json, window_tests::window};
    use gpui::{TestAppContext, px, size};

    #[gpui::test]
    fn immediate_open_and_delayed_questions_keep_the_same_layout(cx: &mut TestAppContext) {
        assert_eq!(default_window_size(), size(px(1280.), px(800.)));
        for dimensions in [default_window_size(), size(px(960.), px(640.))] {
            let (view, win) = window(cx, Page::Chat);
            win.simulate_resize(dimensions);
            win.update(|w, app| {
                view.update(app, |ui, cx| {
                    ui.s.machine = json!({"id":"demo","name":"Studio"});
                    ui.s.server = json!({"state":"running"});
                    ui.s.receive(
                        json!({"event":"stream:message","data":{"type":"state","data":{"engine":{"model":"demo"}}}}),
                    );
                    ui.s.show_panel(Panel::Salty);
                    assert_eq!(ui.s.outbox.iter().filter(|p| p["args"][1] == "/a/v1/salty/suggest").count(), 1);
                    ui.sync(w, cx);
                })
            });
            win.run_until_parked();
            let items = ["salty-greeting", "salty-first", "salty-second", "salty-composer"];
            let before = items.map(|key| win.debug_bounds(key).unwrap());
            assert!(before[2].bottom() < before[3].top());
            win.update(|w,app|view.update(app,|ui,cx| {
                let id = ui.s.outbox.iter().find(|p|p["args"][1]=="/a/v1/salty/suggest").unwrap()["id"].clone();
                ui.s.receive(json!({"id":id,"reply":{"ok":true,"value":{"suggestions":["This delayed question is long enough to wrap onto a second line","Next"]}}}));
                ui.sync(w,cx);
            }));
            win.run_until_parked();
            assert_eq!(before, items.map(|key| win.debug_bounds(key).unwrap()));
            win.simulate_click(before[1].center(), Default::default());
            win.run_until_parked();
            win.update(|_, app| {
                let s = &view.read(app).s;
                assert_eq!(s.sending[&(true, s.salty.generation)][0]["text"], "How is my server doing?");
            });
        }
    }
}

use super::{shell::*, *};

impl Desktop {
    pub fn panel(&self, height: f32, cx: &Cx) -> Div {
        let s = &self.s;
        let (title, body) = match s.panel {
            Panel::Files => ("Files", self.files(cx)),
            Panel::Changes => ("Changes", self.changes(cx)),
            Panel::Salty => ("Salty", self.conversation(true, height, cx)),
            Panel::Closed => unreachable!(),
        };
        col()
            .w(px(400.))
            .h_full()
            .flex_none()
            .bg(rgb(SIDE))
            .when(s.panel != Panel::Salty || !s.salty.turns.is_empty(), |d| {
                d.child(
                    row()
                        .group("panel-heading")
                        .gap(px(9.))
                        .px(px(14.))
                        .h(px(42.))
                        .justify_between()
                        .when(s.panel == Panel::Files, |d| d.child(icon("folder").size(px(15.))))
                        .child(
                            label(
                                if s.panel == Panel::Files {
                                    text(&s.chat.folder["name"]).to_owned()
                                } else {
                                    title.to_owned()
                                },
                                14.,
                                FG,
                            )
                            .truncate()
                            .flex_1(),
                        )
                        .when(s.panel == Panel::Salty && !s.salty.turns.is_empty(), |d| {
                            d.child(action(cx, "new-salty", control("plus", "New chat"), State::reset_salty))
                        })
                        .when(s.panel != Panel::Salty, |d| {
                            d.child(action(
                                cx,
                                "refresh-panel",
                                control("redo", "").opacity(0.).group_hover("panel-heading", |d| d.opacity(1.)),
                                State::refresh_panel,
                            ))
                        })
                        .child(action(
                            cx,
                            "close-panel",
                            control("x", "").opacity(0.).group_hover("panel-heading", |d| d.opacity(1.)),
                            |s| s.show_panel(Panel::Closed),
                        )),
                )
            })
            .child(body)
    }
    fn files(&self, cx: &Cx) -> Div {
        let s = &self.s;
        if s.chat.folder.is_null() {
            return col().p(px(12.)).child(label("Pick the chat’s folder first", 14., SOFT));
        }
        let viewer = s.data("viewer");
        let mut body = scroll("project-files").px(px(10.));
        if !viewer.is_null() {
            let content = text(&viewer["text"]).to_owned();
            let back =
                action(cx, "files-back", control("back", s.field("view-path").to_owned()).flex_1().min_w_0(), |s| {
                    s.clear_project_item("viewer");
                    s.fields.remove("view-path");
                });
            let bar = row()
                .child(back)
                .when(viewer["too_large"] != true, |d| {
                    d.child(action(cx, "file-attach", control("clip", "Attach"), State::attach_viewer))
                })
                .when(viewer["text"].is_string(), |d| {
                    let copy = content.clone();
                    d.child(
                        control("copy", "")
                            .id("file-copy")
                            .cursor_pointer()
                            .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))),
                    )
                });
            #[cfg(target_os = "macos")]
            let bar = if preview::html(s) && viewer["text"].is_string() && viewer["too_large"] != true {
                let source = s.data("view-source") == true;
                let bar =
                    bar.child(action(cx, "view-source", control(if source { "eye" } else { "code" }, ""), move |s| {
                        s.cache.insert("view-source".into(), json!(!source));
                    }));
                if !source {
                    return col()
                        .flex_1()
                        .min_h_0()
                        .px(px(10.))
                        .child(bar.child(action(
                            cx,
                            "reload-preview",
                            control("redo", "").opacity(0.).group_hover("panel-heading", |d| d.opacity(1.)),
                            |s| s.open_file(s.field("view-path").to_owned()),
                        )))
                        .child(self.preview_area(cx));
                }
                bar
            } else {
                bar
            };
            let contents = if viewer["too_large"] == true {
                label("This file is too large to preview.", 14., SOFT)
            } else if let Some(bytes) = viewer["base64"].as_str() {
                let mime = text(&viewer["mime"]);
                let file = json!({"image":format!("data:{mime};base64,{bytes}"),"size":viewer["size"],"name":s.field("view-path")});
                attachments::picture("project-image".into(), &file, cx)
            } else {
                code_block(&content)
            };
            body = body.child(bar).child(contents);
        } else {
            let git = s.data("git");
            let changed: std::collections::HashMap<_, _> =
                list(&git["staged"]).iter().chain(list(&git["unstaged"])).map(|c| (text(&c["path"]), c)).collect();
            if s.file_rows().is_empty() && !s.data("tree").is_null() {
                body = body.child(label("This folder is empty", 14., MUTED).text_center().mt(px(144.)))
            }
            body =
                body.children(s.file_rows().into_iter().enumerate().map(|(i, (e, depth, open))| {
                    let path = text(&e["path"]).to_owned();
                    let dir = e["dir"] == true;
                    let name = path.rsplit('/').next().unwrap_or_default().to_owned();
                    let line = row()
                        .flex_none()
                        .h(px(32.))
                        .pl(px(8. + 16. * depth as f32))
                        .gap(px(6.))
                        .rounded(px(5.))
                        .hover(|d| d.bg(rgb(HOVER)))
                        .child(div().w(px(14.)).when(dir, |d| d.child(icon(if open { "down" } else { "chev" }))))
                        .child(icon(if dir { "folder" } else { "file" }))
                        .child(label(name, 14., FG).min_w_0().flex_1().truncate())
                        .when_some(changed.get(path.as_str()), |d, c| {
                            let counts = if let Some(n) = c["added"].as_u64() {
                                format!("+{n} −{}", c["removed"].as_u64().unwrap_or_default())
                            } else if c["code"] == "U" {
                                "new".into()
                            } else {
                                "changed".into()
                            };
                            d.child(label(counts, 12., SOFT))
                        });
                    action(cx, ("file", i), line, move |s| {
                        if dir { s.toggle_dir(path.clone()) } else { s.open_file(path.clone()) }
                    })
                }));
        }
        col().flex_1().min_h_0().child(body)
    }
}

use super::{shell::*, *};

impl Desktop {
    pub fn panel(&self, height: f32, compact: bool, cx: &Cx) -> Div {
        let s = &self.s;
        let mut header = row()
            .measure("panel-heading", cx)
            .flex_none()
            .h(px(44.))
            .pl(px(16.))
            .pr(px(10.))
            .gap(px(8.))
            .on_mouse_down(MouseButton::Left, |_, w, _| w.start_window_move());
        let body = match s.panel {
            Panel::Salty => {
                header = header.justify_end().when(!s.salty.turns.is_empty(), |d| {
                    d.child(panel_button(cx, "new-salty", "plus", "New conversation", false, State::reset_salty))
                });
                self.conversation(true, height, cx)
            }
            Panel::Files | Panel::Changes => {
                let name = text(&s.chat.folder["name"]);
                let (symbol, title) = if name.is_empty() {
                    if s.panel == Panel::Files { ("folder", "Files") } else { ("branch", "Changes") }
                } else {
                    ("folder", name)
                };
                header = header
                    .child(icon(symbol).size(px(16.)).text_color(rgb(0x74777e)))
                    .child(label(title.to_owned(), 14., 0xe9eaec).font_family("BasaltMedium").truncate());
                if s.panel == Panel::Files { self.files(cx) } else { self.changes(cx) }
            }
            Panel::Closed => unreachable!(),
        };
        col()
            .measure("panel", cx)
            .w(px(if compact { 360. } else { 400. }))
            .h_full()
            .min_h_0()
            .flex_none()
            .bg(rgb(SIDE))
            .child(header)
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
                        .child(bar.child(action(cx, "reload-preview", control("redo", ""), |s| {
                            s.open_file(s.field("view-path").to_owned())
                        })))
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

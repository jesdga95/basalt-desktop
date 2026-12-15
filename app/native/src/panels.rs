use super::{shell::*, *};
use basalt_desktop::project::join;
impl Desktop {
    pub fn picker_view(&self, mode: &str, cx: &Cx) -> (String, Div) {
        let s = &self.s;
        let listing = s.data("listing");
        let places = s.data("places");
        let attach = mode == "attach";
        let server = mode == "server-folder";
        let mut shortcuts = col().w(px(145.)).flex_none();
        for (key, title, i) in
            [("home", "Home", "home"), ("downloads", "Downloads", "dl"), ("models", "Models", "cube")]
        {
            if let Some(path) = places[key].as_str() {
                let path = path.to_owned();
                shortcuts = shortcuts.child(action(cx, key, control(i, title), move |s| s.browse(path.clone())));
            }
        }
        for (i, disk) in list(&places["disks"]).iter().enumerate() {
            let path = text(&disk["path"]).to_owned();
            shortcuts = shortcuts
                .child(action(cx, ("disk", i), control("disk", path.clone()), move |s| s.browse(path.clone())));
        }
        let path = text(&listing["path"]).to_owned();
        let parent = text(&listing["parent"]).to_owned();
        let query = s.field("filter").to_lowercase();
        let entries = scroll("listing").h_full().children(
            list(&listing["entries"])
                .iter()
                .filter(|e| text(&e["name"]).to_lowercase().contains(&query))
                .enumerate()
                .map(|(i, e)| {
                    let name = text(&e["name"]);
                    let next = join(&path, name);
                    let dir = e["kind"] == "dir";
                    let d = control(if dir { "folder" } else { "file" }, name.to_owned()).flex_none();
                    if !dir && !attach {
                        d.opacity(0.45).into_any_element()
                    } else {
                        action(cx, ("entry", i), d, move |s| if dir { s.browse(next.clone()) } else { s.attach(&next) })
                            .into_any_element()
                    }
                }),
        );
        let form = col()
            .gap(px(10.))
            .child(
                row()
                    .gap(px(8.))
                    .when(!parent.is_empty(), |d| {
                        d.child(action(cx, "up-dir", control("up", ""), move |s| s.browse(parent.clone())))
                    })
                    .child(self.field("path"))
                    .child(div().w(px(156.)).flex_none().child(self.field("filter"))),
            )
            .child(row().h(px(320.)).items_start().gap(px(12.)).child(shortcuts).child(entries))
            .when(!attach && !path.is_empty() && path == s.field("path"), |d| {
                d.child(row().justify_end().child(button(cx, "Use this folder", move |s| {
                    if server {
                        s.call("manager:request", json!(["PATCH","/m/v1/settings",{"model_dir":path}]), |s, _| {
                            s.modal = None;
                            s.go(s.page)
                        })
                    } else {
                        s.modal = None;
                        s.folder(path.clone())
                    }
                })))
            });
        (
            if attach {
                "Attach a file"
            } else if server {
                "Choose a models folder"
            } else {
                "Pick a folder to work in"
            }
            .into(),
            form,
        )
    }
    pub fn panel(&self, cx: &Cx) -> Div {
        let s = &self.s;
        let (title, body) = match s.panel {
            Panel::Files => ("Files", self.files(cx)),
            Panel::Changes => ("Changes", self.changes(cx)),
            Panel::Salty => ("Salty", self.conversation(true, cx)),
            Panel::Closed => unreachable!(),
        };
        col()
            .w(px(400.))
            .h_full()
            .flex_none()
            .bg(rgb(SIDE))
            .child(
                row()
                    .px(px(14.))
                    .h(px(42.))
                    .justify_between()
                    .child(head(title))
                    .when(s.panel != Panel::Salty, |d| {
                        d.child(action(cx, "refresh-panel", control("redo", ""), State::refresh_panel))
                    })
                    .child(action(cx, "close-panel", control("x", ""), |s| s.show_panel(Panel::Closed))),
            )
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

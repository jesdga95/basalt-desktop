use super::{shell::*, *};

impl Desktop {
    pub fn picker_view(&self, mode: &str, cx: &Cx) -> (String, Div) {
        let s = &self.s;
        let listing = s.data("listing");
        let places = s.data("places");
        let pack = mode == "server-pack";
        let attach = mode == "attach" || pack;
        let server = mode == "server-folder";
        let mut shortcuts = col().id("places").overflow_y_scroll().h_full().w(px(155.)).flex_none();
        for (key, title, i) in
            [("home", "Home", "home"), ("downloads", "Downloads", "dl"), ("models", "Models", "cube")]
        {
            if let Some(path) = places[key].as_str() {
                let path = path.to_owned();
                shortcuts = shortcuts.child(action(cx, key, control(i, title), move |s| s.browse(path.clone())));
            }
        }
        for (i, disk) in list(&places["disks"]).iter().enumerate() {
            let Some(mount) = disk["mount"].as_str().filter(|m| !m.is_empty()) else { continue };
            let path = mount.to_owned();
            let name = disk["label"].as_str().unwrap_or(mount).to_owned();
            shortcuts = shortcuts.child(action(
                cx,
                ("disk", i),
                control("disk", name).flex_none().debug_selector(move || format!("disk-{i}")),
                move |s| s.browse(path.clone()),
            ));
        }
        if (server || pack)
            && places["home"].as_str().is_some_and(|p| p.starts_with('/'))
            && !list(&places["disks"]).iter().any(|d| d["mount"] == "/")
        {
            shortcuts = shortcuts.child(action(cx, "root-folder", control("disk", "System"), |s| s.browse("/".into())));
        }
        let path = text(&listing["path"]).to_owned();
        let parent = text(&listing["parent"]).to_owned();
        let rows = s.picker_entries();
        let empty = rows.is_empty();
        let entries = scroll("listing")
            .h_full()
            .when(empty, |d| {
                d.child(label(
                    if listing.is_null() && s.error.is_empty() {
                        "Opening folder…"
                    } else if !s.field("filter").is_empty() {
                        "No matching files or folders"
                    } else {
                        "No items"
                    },
                    14.,
                    SOFT,
                ))
            })
            .children(rows.into_iter().enumerate().map(|(i, e)| {
                let name = text(&e["name"]);
                let dir = e["kind"] == "dir";
                let selected = s.picks.chosen.contains(name);
                let title =
                    if let Some(model) = e["model"].as_str() { format!("{model} · {name}") } else { name.to_owned() };
                let line = row()
                    .flex_none()
                    .rounded_md()
                    .when(selected, |d| d.bg(rgb(HOVER)))
                    .when(s.picks.cursor == Some(i), |d| d.border_1().border_color(rgb(SOFT)))
                    .child(
                        control(
                            if dir {
                                "folder"
                            } else if selected {
                                "check"
                            } else {
                                "file"
                            },
                            title,
                        )
                        .flex_1()
                        .min_w_0(),
                    )
                    .when(!dir && e["size"].is_number(), |d| {
                        d.child(label(attachments::size(number(&e["size"])), 12., SOFT))
                    });
                if !dir && !s.accepts_file(e) {
                    return line.opacity(0.45).into_any_element();
                }
                line.debug_selector(move || format!("entry-{i}"))
                    .id(("entry", i))
                    .cursor_pointer()
                    .on_click(cx.listener(move |ui, ev: &ClickEvent, w, cx| {
                        let m = ev.modifiers();
                        ui.s.pick_row(i, m.shift, m.platform || m.control, ev.click_count() > 1);
                        ui.sync(w, cx);
                    }))
                    .into_any_element()
            }));
        let count = s.picks.chosen.len();
        let ready = path == s.field("path")
            && !path.is_empty()
            && !s.picks.checking
            && if attach { count > 0 } else { listing["writable"] == true };
        let hint = if attach {
            let size: f64 = list(&listing["entries"])
                .iter()
                .filter(|e| s.picks.chosen.contains(text(&e["name"])))
                .map(|e| number(&e["size"]))
                .sum();
            if count == 0 && pack {
                "Pick a .basalt file".into()
            } else if count == 0 {
                "Pick files".into()
            } else {
                format!("{count} selected · {}", attachments::size(size))
            }
        } else if listing["writable"] == false {
            "Read only".into()
        } else if let Some(free) = listing["free_bytes"].as_f64() {
            format!("{} free", bytes(free))
        } else {
            String::new()
        };
        let title = if pack {
            "Add model"
        } else if attach {
            "Attach"
        } else {
            "Use this folder"
        };
        let form = col()
            .gap(px(10.))
            .child(
                row()
                    .gap(px(8.))
                    .when(!parent.is_empty(), |d| {
                        d.child(action(cx, "up-dir", control("up", ""), move |s| s.browse(parent.clone())))
                    })
                    .child(div().flex_1().min_w_0().child(self.field("path")))
                    .child(button(cx, "Go", |s| s.browse(s.field("path").to_owned())))
                    .child(div().w(px(156.)).flex_none().child(self.field("filter"))),
            )
            .when(!list(&listing["crumbs"]).is_empty(), |d| {
                d.child(row().id("crumbs").w_full().overflow_x_scroll().children(
                    list(&listing["crumbs"]).iter().enumerate().map(|(i, v)| {
                        let path = text(&v["path"]).to_owned();
                        action(
                            cx,
                            ("crumb", i),
                            control(if i == 0 { "folder" } else { "chev" }, text(&v["name"]).to_owned()).flex_none(),
                            move |s| s.browse(path.clone()),
                        )
                    }),
                ))
            })
            .child(
                row().w_full().min_h(px(110.)).h(px(320.)).items_start().gap(px(12.)).child(shortcuts).child(entries),
            )
            .child(
                row()
                    .justify_between()
                    .child(label(hint, 13., SOFT))
                    .when(ready, |d| d.child(button(cx, title, State::confirm_picker)))
                    .when(!ready, |d| d.child(label(title, 14., SOFT))),
            );
        (
            if pack {
                format!("Add a model file on {}", s.name())
            } else if attach {
                "Pick files to attach".into()
            } else if server {
                format!("Models folder on {}", s.name())
            } else {
                "Pick a folder to work in".into()
            },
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
                    .when(s.panel == Panel::Salty && !s.salty.turns.is_empty(), |d| {
                        d.child(action(cx, "new-salty", control("plus", "New chat"), State::reset_salty))
                    })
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

use super::{shell::*, *};
impl Desktop {
    pub fn picker_view(&self, mode: &str, window: &Window, cx: &Cx) -> Div {
        let s = &self.s;
        let listing = s.displayed_listing();
        let places = s.data("places");
        let pack = mode == "server-pack";
        let attach = mode == "attach" || pack;
        let server = mode == "server-folder";
        let narrow = window.viewport_size().width <= px(640.);
        let opening = s.picks.opening.is_some();
        let slow = s.picks.opening.is_some_and(|t| t.elapsed().as_millis() >= 200);
        let path = text(&listing["path"]).to_owned();
        let mut shortcuts = col()
            .id("places")
            .overflow_y_scroll()
            .h_full()
            .w(px(190.))
            .pl(px(14.))
            .pr(px(10.))
            .pt(px(4.))
            .pb(px(12.))
            .gap(px(2.))
            .flex_none();
        for (key, title, i) in
            [("home", "Home", "home"), ("models", "Models folder", "cube"), ("downloads", "Downloads", "dl")]
        {
            if let Some(path) = places[key].as_str() {
                let path = path.to_owned();
                shortcuts = shortcuts.child(action(
                    cx,
                    key,
                    control(i, title).h(px(34.)).flex_none().when(listing["path"] == path, |d| d.bg(rgb(0x1e1f23))),
                    move |s| s.browse(path.clone()),
                ));
            }
        }
        if !list(&places["disks"]).is_empty() {
            shortcuts = shortcuts.child(label("Disks", 12., MUTED).mt(px(12.)).ml(px(8.)).mb(px(4.)));
        }
        for (i, disk) in list(&places["disks"]).iter().enumerate() {
            let Some(mount) = disk["mount"].as_str().filter(|m| !m.is_empty()) else { continue };
            let path = mount.to_owned();
            let name = disk["label"].as_str().unwrap_or(mount).to_owned();
            shortcuts = shortcuts.child(action(
                cx,
                ("disk", i),
                row()
                    .h(px(34.))
                    .gap(px(9.))
                    .px(px(8.))
                    .rounded(px(8.))
                    .hover(|d| d.bg(rgb(CARD)))
                    .child(icon("disk"))
                    .child(label(name, 14., SOFT).min_w_0().flex_1().truncate())
                    .when_some(disk["free_bytes"].as_f64(), |d, n| {
                        d.child(label(format!("{} free", bytes(n)), 12., MUTED).flex_none())
                    })
                    .when(listing["path"] == path, |d| d.bg(rgb(0x1e1f23)))
                    .flex_none()
                    .debug_selector(move || format!("disk-{i}")),
                move |s| s.browse(path.clone()),
            ));
        }
        if (server || pack)
            && places["home"].as_str().is_some_and(|p| p.starts_with('/'))
            && !list(&places["disks"]).iter().any(|d| d["mount"] == "/")
        {
            shortcuts = shortcuts.child(action(cx, "root-folder", control("disk", "System"), |s| s.browse("/".into())));
        }
        let parent = text(&listing["parent"]).to_owned();
        let rows = if slow || !s.error.is_empty() { vec![] } else { s.filtered_entries(listing) };
        let empty = rows.is_empty();
        let entries = col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .id(SharedString::from(format!("listing-{path}")))
            .overflow_y_scroll()
            .pl(px(6.))
            .pr(px(14.))
            .gap(px(2.))
            .h_full()
            .when(empty, |d| {
                d.child(
                    label(
                        if !s.error.is_empty() {
                            s.error.clone()
                        } else if slow || listing.is_null() {
                            "Opening folder…".into()
                        } else if !s.field("filter").is_empty() {
                            "No matching files or folders".into()
                        } else {
                            "No items".into()
                        },
                        14.,
                        if s.error.is_empty() { MUTED } else { RED },
                    )
                    .when(slow, |d| d.debug_selector(|| "picker-slow".into()))
                    .mt(px(40.))
                    .px(px(12.))
                    .text_center(),
                )
            })
            .children(rows.into_iter().enumerate().map(|(i, e)| {
                let name = text(&e["name"]);
                let dir = e["kind"] == "dir";
                let selected = s.picks.chosen.contains(name);
                let title =
                    if let Some(model) = e["model"].as_str() { format!("{model} · {name}") } else { name.to_owned() };
                let line = row()
                    .flex_none()
                    .h(px(36.))
                    .rounded(px(8.))
                    .pr(px(12.))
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
                    .when(!dir && e["size"].is_number(), |d| d.child(label(bytes(number(&e["size"])), 12., SOFT)));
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
        let ready = !slow
            && s.error.is_empty()
            && (opening || path == s.field("path"))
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
        let heading = match mode {
            "server-pack" => "Add a model file",
            "server-folder" => "Models folder",
            "attach" => "Pick files to attach",
            _ => "Pick a folder to work in",
        };
        let location = if pack || server {
            "On server"
        } else if cfg!(target_os = "macos") {
            "On this Mac"
        } else {
            "On this PC"
        };
        let cancel = |s: &mut State| {
            s.modal = None;
            s.error.clear()
        };
        let header = row()
            .flex_none()
            .h(px(60.))
            .px(px(20.))
            .pt(px(12.))
            .gap(px(14.))
            .child(label(heading, 16., FG).font_family("BasaltSemibold"))
            .child(label(location, 13., MUTED))
            .child(div().flex_1())
            .child(icon_button(cx, "close-modal", "x", "Close", cancel));
        let crumbs = list(&listing["crumbs"]);
        let root = if server || pack { "server" } else { places["name"].as_str().unwrap_or("this computer") };
        let bar = row()
            .flex_none()
            .h(px(52.))
            .px(px(20.))
            .pb(px(4.))
            .gap(px(6.))
            .when(parent.is_empty(), |d| d.child(row().size(px(32.)).justify_center().opacity(0.45).child(icon("up"))))
            .when(!parent.is_empty(), |d| {
                d.child(icon_button(cx, "up-dir", "up", "Up one folder", move |s| s.browse(parent.clone())))
            })
            .when(s.picks.editing_path || listing.is_null(), |d| {
                d.child(div().flex_1().min_w_0().child(self.field("path").py(px(4.))))
                    .child(button(cx, "Go", |s| s.browse(s.field("path").to_owned())))
            })
            .when(!s.picks.editing_path && !listing.is_null(), |d| {
                d.child(row().id("crumbs").flex_1().min_w_0().overflow_x_scroll().children(
                    crumbs.iter().enumerate().filter(|(i, _)| *i == 0 || *i + 3 >= crumbs.len()).map(|(i, v)| {
                        let dest = text(&v["path"]).to_owned();
                        let name = if i == 0 && (dest == "/" || text(&v["name"]).is_empty()) {
                            root
                        } else {
                            text(&v["name"])
                        };
                        row()
                            .flex_none()
                            .when(i > 0, |d| {
                                d.child(label(
                                    if i > 1 && i + 3 == crumbs.len() { "/ … /" } else { "/" },
                                    14.,
                                    0x45464a,
                                ))
                            })
                            .child(action(
                                cx,
                                ("crumb", i),
                                label(name.to_owned(), 14., if i + 1 == crumbs.len() { FG } else { SOFT })
                                    .truncate()
                                    .max_w(px(180.))
                                    .px(px(6.))
                                    .py(px(4.))
                                    .rounded_md()
                                    .hover(|d| d.bg(rgb(HOVER))),
                                move |s| s.browse(dest.clone()),
                            ))
                    }),
                ))
            })
            .child(
                row()
                    .flex_none()
                    .h(px(32.))
                    .w(px(if narrow { 140. } else { 200. }))
                    .gap(px(8.))
                    .px(px(10.))
                    .bg(rgb(0x1e1f23))
                    .rounded(px(8.))
                    .child(icon("search").size(px(14.)))
                    .child(div().min_w_0().flex_1().child(self.inputs["filter"].clone())),
            );
        let footer = row()
            .rounded_b(px(14.))
            .debug_selector(|| "picker-footer".into())
            .flex_none()
            .h(px(64.))
            .px(px(20.))
            .gap(px(12.))
            .bg(rgb(CARD))
            .child(action(
                cx,
                "edit-path",
                row()
                    .flex_1()
                    .min_w_0()
                    .gap(px(10.))
                    .child(
                        label(if attach && count == 0 { hint.clone() } else { path }, 13., SOFT)
                            .when(!attach || count > 0, |d| d.font_family("Geist Mono"))
                            .min_w_0()
                            .truncate(),
                    )
                    .when(!attach || count > 0, |d| d.child(label(hint, 13., MUTED).flex_none())),
                |s| {
                    s.picks.editing_path = true;
                    s.focus = Some("path")
                },
            ))
            .child(button(cx, "Cancel", cancel).h(px(36.)).px(px(18.)))
            .when(ready, |d| d.child(primary_button(cx, title, State::confirm_picker).h(px(36.))))
            .when(!ready, |d| {
                d.child(
                    row()
                        .h(px(36.))
                        .px(px(19.))
                        .rounded(px(8.))
                        .bg(rgb(0x2a2b30))
                        .child(label(title, 15., MUTED).font_family("BasaltMedium")),
                )
            });
        row().absolute().inset_0().occlude().justify_center().bg(rgba(0x000000a6)).child(
            col()
                .debug_selector(|| "file-picker".into())
                .w(px(760.))
                .max_w(relative(0.92))
                .h(px(560.))
                .max_h(relative(0.86))
                .flex_none()
                .rounded(px(14.))
                .overflow_hidden()
                .shadow_xl()
                .bg(rgb(SIDE))
                .child(header)
                .child(bar)
                .child(
                    row()
                        .w_full()
                        .flex_1()
                        .min_h_0()
                        .items_start()
                        .when(!narrow, |d| d.child(shortcuts))
                        .child(entries),
                )
                .child(footer),
        )
    }
}

use super::{shell::*, *};
use basalt_desktop::changes::{diff_key, paths};

impl Desktop {
    fn changed_file(&self, side: &str, f: &V, cx: &Cx) -> Div {
        let path = text(&f["path"]).to_owned();
        let key = diff_key(side, &path);
        let open = self.s.diff_open(side, &path);
        let staged = side == "staged";
        let mut line = row().child(action(
            cx,
            SharedString::from(key.clone()),
            control(if open { "down" } else { "chev" }, path.clone()).flex_1().min_w_0(),
            {
                let side = side.to_owned();
                move |s| s.toggle_diff(&side, &path)
            },
        ));
        if let Some(added) = f["added"].as_u64() {
            line = line.child(label(format!("+{added} "), 12., GREEN)).child(label(
                format!("−{}", f["removed"].as_u64().unwrap_or_default()),
                12.,
                RED,
            ))
        } else {
            line = line.child(label(text(&f["code"]).to_owned(), 12., SOFT));
        }
        if matches!(side, "staged" | "unstaged") {
            if !staged {
                let path = text(&f["path"]).to_owned();
                line = line.child(action(
                    cx,
                    SharedString::from(format!("discard/{key}")),
                    control("undo", ""),
                    move |s| s.ask_discard(Some(&path)),
                ));
            }
            let op = if staged { "unstage" } else { "stage" };
            let body = json!({"paths":paths(std::slice::from_ref(f),staged)});
            line = line.child(action(
                cx,
                SharedString::from(format!("{op}/{key}")),
                control(if staged { "min" } else { "plus" }, ""),
                move |s| s.git(op, body.clone()),
            ));
        }
        col().flex_none().child(line).when(open, |d| {
            let v = self.s.data(&key);
            if v.is_null() {
                d.child(label("Loading diff…", 13., SOFT))
            } else if let Some(error) = v["error"].as_str() {
                d.child(label(error.to_owned(), 13., RED))
            } else if text(&v["diff"]).is_empty() {
                d.child(label("No text changes", 13., SOFT))
            } else {
                d.child(code_block(text(&v["diff"])))
            }
        })
    }
    pub fn changes(&self, cx: &Cx) -> Div {
        let s = &self.s;
        let g = s.data("git");
        if s.chat.folder.is_null() {
            return col().p(px(12.)).child(label("Pick the chat’s folder first", 14., SOFT));
        }
        if g.is_null() {
            return col().p(px(12.)).child(label(
                s.data("git-error").as_str().unwrap_or("Reading changes…").to_owned(),
                14.,
                SOFT,
            ));
        }
        let history = s.project.changes.history;
        let top = row()
            .px(px(10.))
            .justify_between()
            .child(action(
                cx,
                "branch-menu",
                control("branch", text(&g["branch"]).to_owned()).min_w_0().flex_1(),
                State::branches,
            ))
            .child(action(cx, "git-refresh", control("redo", ""), State::refresh_panel))
            .child(action(cx, "git-menu", control("dots", ""), State::git_menu))
            .child(action(
                cx,
                "git-view",
                control(if history { "back" } else { "clock" }, if history { "Changes" } else { "History" }),
                State::toggle_history,
            ));
        let mut body = scroll(if history { "git-history" } else { "git-panel" }).px(px(12.)).gap(px(8.));
        if history {
            let h = s.data("history");
            for (i, c) in list(&h["commits"]).iter().enumerate() {
                let hash = text(&c["hash"]).to_owned();
                let open = s.field("hash") == hash;
                body = body.child(action(
                    cx,
                    ("revision", i),
                    col()
                        .flex_none()
                        .rounded_md()
                        .p(px(6.))
                        .hover(|d| d.bg(rgb(HOVER)))
                        .child(label(text(&c["subject"]).to_owned(), 14., FG))
                        .child(label(format!("{} · {}", text(&c["short"]), text(&c["author"])), 12., SOFT)),
                    move |s| s.revision(&hash),
                ));
                if open {
                    let from = text(&c["hash"]).to_owned();
                    let copy = from.clone();
                    body = body.child(
                        row()
                            .flex_wrap()
                            .child(control("copy", "").id(("copy-hash", i)).cursor_pointer().on_click(
                                move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy.clone())),
                            ))
                            .child(action(cx, ("branch-from", i), control("branch", "New branch"), move |s| {
                                s.new_branch(Some(&from))
                            }))
                            .when(i == 0 && (c["unpushed"] == true || g["remote"] == false), |d| {
                                d.child(button(cx, "Undo commit", State::ask_undo))
                            }),
                    );
                    body = body.children(
                        list(&s.data("revision")["files"]).iter().map(|f| self.changed_file(s.field("hash"), f, cx)),
                    );
                }
            }
            if s.project.changes.loading {
                body = body.child(label("Loading history…", 13., SOFT));
            } else if h["more"] == true {
                body = body.child(button(cx, "Load more", |s| s.load_history(true)));
            } else if list(&h["commits"]).is_empty() {
                body = body.child(label("No commits yet", 14., SOFT));
            }
        } else {
            for (side, title, op, all) in
                [("staged", "Staged", "unstage", "Unstage all"), ("unstaged", "Changes", "stage", "Stage all")]
            {
                let files = list(&g[side]);
                if files.is_empty() {
                    continue;
                }
                let payload = json!({"paths":paths(files,side=="staged")});
                body = body
                    .child(
                        row()
                            .justify_between()
                            .child(label(format!("{title}  {}", files.len()), 13., SOFT))
                            .when(side == "unstaged", |d| {
                                d.child(action(cx, "discard-all", control("undo", "Discard all"), |s| {
                                    s.ask_discard(None)
                                }))
                            })
                            .child(action(cx, all, control("", all), move |s| s.git(op, payload.clone()))),
                    )
                    .children(files.iter().map(|f| self.changed_file(side, f, cx)));
            }
            let all = list(&g["staged"]).is_empty();
            if all && list(&g["unstaged"]).is_empty() {
                body = body.child(label("No changes", 14., SOFT));
            } else {
                let title = if all { "Commit all" } else { "Commit" };
                if !s.project.changes.draft_error.is_empty() && s.field("commit").is_empty() {
                    body = body.child(label(s.project.changes.draft_error.clone(), 13., RED));
                }
                body = body.child(self.field("commit")).child(
                    row()
                        .when(!s.project.changes.busy && !s.field("commit").trim().is_empty(), |d| {
                            d.child(button(cx, title, move |s| {
                                let message = s.field("commit").trim();
                                if !message.is_empty() {
                                    s.git("commit", json!({"message":message,"all":all}));
                                }
                            }))
                        })
                        .when(s.project.changes.busy || s.field("commit").trim().is_empty(), |d| {
                            d.child(label(title, 14., SOFT))
                        }),
                );
            }
        }
        col().flex_1().min_h_0().child(top).child(body)
    }
}

impl Desktop {
    pub fn git_dialog(&self, mode: &str, cx: &Cx) -> (String, Div) {
        use basalt_desktop::git_actions::enabled;
        let s = &self.s;
        let g = s.data("git");
        let detail = &s.data("git-target")["detail"];
        let mut body = col().gap(px(10.)).min_h_0();
        match mode {
            "branches" => {
                let branches = s.data("branches");
                if branches.is_null() {
                    body = body.child(label("Reading branches…", 14., SOFT));
                } else {
                    body = body.child(scroll("local-branches").flex_initial().max_h(px(350.)).children(
                        list(&branches["local"]).iter().enumerate().map(|(i, b)| {
                            let name = text(&b["name"]).to_owned();
                            let mut item = control(if b["current"] == true { "check" } else { "branch" }, name.clone())
                                .justify_between()
                                .flex_none();
                            if let Some(upstream) = b["upstream"].as_str() {
                                item = item.child(label(
                                    format!("{upstream} · {} ahead · {} behind", b["ahead"], b["behind"]),
                                    13.,
                                    SOFT,
                                ));
                            }
                            action(cx, ("branch", i), item, move |s| s.switch_branch(&name))
                        }),
                    ));
                }
                return (
                    "Branches".into(),
                    body.child(action(cx, "new-branch", control("plus", "New branch"), |s| s.new_branch(None))),
                );
            }
            "git-menu" => {
                for (op, title, icon, key) in [
                    ("fetch", "Fetch", "cloud", ""),
                    ("pull", "Pull", "pull", "behind"),
                    ("push", "Push", "up", "ahead"),
                    ("stash", "Stash changes", "archive", ""),
                ] {
                    let title = if number(&g[key]) > 0. { format!("{title} · {}", g[key]) } else { title.into() };
                    let item = control(icon, title);
                    body = if enabled(g, op) {
                        body.child(action(cx, op, item, move |s| s.git_action(op)))
                    } else {
                        body.child(item.opacity(0.4))
                    };
                }
                return ("Git actions".into(), body);
            }
            "new-branch" => {
                let start = detail.as_str().unwrap_or_else(|| text(&g["branch"]));
                return (
                    "New branch".into(),
                    body.child(label(format!("It starts from {start} and becomes the current branch."), 14., SOFT))
                        .child(self.field("branch-name"))
                        .child(
                            row()
                                .justify_end()
                                .gap(px(10.))
                                .child(button(cx, "Cancel", |s| s.modal = None))
                                .child(button(cx, "Create", State::create_branch)),
                        ),
                );
            }
            _ => {}
        }
        let (title, message, yes) = match mode {
            "switch-branch" => (
                format!("Switch to {}?", text(detail)),
                "Your uncommitted changes come along to this branch.".to_owned(),
                "Switch",
            ),
            "undo-commit" => (
                "Undo this commit?".into(),
                format!("“{}” comes off {}. Its changes stay staged.", text(&detail["subject"]), text(&g["branch"])),
                "Undo commit",
            ),
            _ => {
                let files = list(detail);
                let fresh = files.iter().filter(|f| f["code"] == "U").count();
                let deleting = files.len() == 1 && fresh == 1;
                let title = if files.len() == 1 {
                    format!("{} {}?", if deleting { "Delete" } else { "Discard changes to" }, text(&files[0]["path"]))
                } else {
                    format!("Discard {} changes?", files.len())
                };
                let message = if deleting {
                    "Git does not track this file. Discarding it deletes it. This cannot be undone.".into()
                } else if fresh > 0 {
                    format!(
                        "Untracked files to delete: {fresh}. Other files return to their staged or committed versions. This cannot be undone."
                    )
                } else {
                    "Changes return to their staged or committed versions. This cannot be undone.".into()
                };
                (title, message, if deleting { "Delete" } else { "Discard" })
            }
        };
        (
            title,
            body.child(label(message, 14., FG)).child(
                row().justify_end().gap(px(10.)).child(button(cx, "Cancel", |s| s.modal = None)).child(button(
                    cx,
                    yes,
                    State::confirm_git,
                )),
            ),
        )
    }
}

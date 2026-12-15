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
            .child(control("branch", text(&g["branch"]).to_owned()).min_w_0().flex_1())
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
                            .child(action(cx, all, control("", all), move |s| s.git(op, payload.clone()))),
                    )
                    .children(files.iter().map(|f| self.changed_file(side, f, cx)));
            }
            let all = list(&g["staged"]).is_empty();
            if all && list(&g["unstaged"]).is_empty() {
                body = body.child(label("No changes", 14., SOFT));
            } else {
                let title = if all { "Commit all" } else { "Commit" };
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

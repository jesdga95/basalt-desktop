use super::*;

// Keep runs in UTF-8 byte offsets so shaping, selection and IME use the same indices.
pub(crate) fn highlight(value: &str, base: TextRun) -> Vec<TextRun> {
    tally("highlights", 1);
    let mut runs = Vec::new();
    let mut i = 0;
    let b = value.as_bytes();
    while i < b.len() {
        let start = i;
        let color = if b[i] == b'"' {
            i += 1;
            while i < b.len() {
                let ch = b[i];
                i += 1;
                if ch == b'"' || ch == b'\n' {
                    break;
                }
                if ch == b'\\' && i < b.len() {
                    i += 1;
                }
            }
            if value[i..].trim_start().starts_with(':') { INK } else { 0xd8b99a }
        } else if b[i..].starts_with(b"//") {
            i += value[i..].find('\n').unwrap_or(b.len() - i);
            DIM
        } else {
            let numeric = b[i].is_ascii_digit() || b[i] == b'-';
            i += 1;
            if numeric {
                while i < b.len() && (b[i].is_ascii_digit() || matches!(b[i], b'.' | b'-' | b'+' | b'e' | b'E')) {
                    i += 1;
                }
                0x94beeb
            } else {
                while i < b.len()
                    && !b[i].is_ascii_digit()
                    && b[i] != b'-'
                    && b[i] != b'"'
                    && !b[i..].starts_with(b"//")
                {
                    i += 1;
                }
                SOFT
            }
        };
        runs.push(TextRun { len: i - start, color: rgb(color).into(), ..base.clone() });
    }
    runs
}
fn ask(s: &mut State, reason: &str) {
    let draft = s.field("settings-draft").to_owned();
    s.fields.insert("config", draft.clone());
    s.cache.insert("checked-text".into(), json!(draft));
    s.cache.insert("check".into(), json!({"problems":[{"message":reason}]}));
    s.ask_config();
}
fn config_bar(s: &State, cx: &Cx) -> Div {
    let draft = s.field("settings-draft");
    let dirty = draft != text(&s.config["text"]);
    let check = s.data("settings-check");
    let pending = s.data("settings-checking") == true;
    let mut reason = String::new();
    let mut checks = row().flex_1().min_w_0().flex_wrap().gap_x(px(18.)).gap_y(px(4.)).measure("settings-checks", cx);
    let mut add = |title: &'static str, error: Option<(&str, usize)>, waiting: bool| {
        let mut item = row().gap(px(8.)).flex_none();
        if let Some((msg, line)) = error {
            let value = if line > 0 { format!("{msg}, line {line}") } else { msg.into() };
            if reason.is_empty() {
                reason = value.clone();
            }
            item =
                item.child(steps::status_hexagon(RED)).child(label(value, 13., INK).line_height(px(20.15)).truncate());
            checks = std::mem::replace(&mut checks, div()).child(item.id(title).cursor_pointer().on_click(
                cx.listener(move |ui, _, w, cx| {
                    let input = &ui.inputs["settings-draft"];
                    input.read(cx).focus_handle(cx).focus(w, cx);
                    input.update(cx, |i, cx| i.jump_to_line(line, cx));
                }),
            ));
        } else {
            let mark = if waiting {
                steps::pulsing_hexagon(0xd9a35a, 10., 11.)
            } else {
                steps::status_hexagon(GREEN).into_any_element()
            };
            let title = if waiting { title.trim_end_matches(" OK") } else { title };
            checks = std::mem::replace(&mut checks, div())
                .child(item.child(mark).child(label(title, 13., SOFT).line_height(px(20.15))));
        }
    };
    let syntax = check["syntax"].as_str().map(|m| (m, check["line"].as_u64().unwrap_or_default() as usize));
    add("Syntax OK", syntax, false);
    if syntax.is_none() {
        for (name, files) in [("Model files OK", true), ("Schema OK", false)] {
            if !files && s.config["schema"] != true {
                continue;
            }
            let bad = list(&check["problems"]).iter().find(|p| {
                !matches!(text(&p["at"]), "" | "/") && text(&p["message"]).contains("does not exist") == files
            });
            let problem = bad
                .map(|p| {
                    let key = text(&p["at"]).rsplit('/').next().unwrap_or_default();
                    let line = draft.lines().position(|l| l.contains(&format!("\"{key}\""))).map_or(0, |i| i + 1);
                    (text(&p["message"]), line)
                })
                .or_else(|| check["error"].as_str().filter(|_| files).map(|e| (e, 0)));
            add(name, problem, pending);
        }
    }
    if !reason.is_empty() {
        checks =
            checks.child(action(cx, "settings-ask-error", label("Ask Salty", 13., SOFT), move |s| ask(s, &reason)));
    }
    let title = if s.data("config-busy") == true {
        "Saving"
    } else if s.server["state"] == "running" {
        "Save and restart"
    } else {
        "Save"
    };
    row()
        .mt(px(10.))
        .min_h(px(36.))
        .gap(px(8.))
        .measure("settings-bar", cx)
        .child(checks)
        .when(dirty, |d| {
            d.child(action(
                cx,
                "settings-discard",
                quiet_button("Discard").measure("settings-discard", cx),
                State::discard_settings_draft,
            ))
        })
        .when_else(
            s.can_save_settings(),
            |d| {
                d.child(action(
                    cx,
                    "settings-save",
                    row().child(dialog_accept(title)).measure("settings-save", cx),
                    State::save_settings_draft,
                ))
            },
            |d| {
                d.child(
                    row()
                        .child(page_button(title, DIM).bg(rgb(SELECTED)).border_color(rgb(SELECTED)))
                        .measure("settings-save", cx),
                )
            },
        )
}
impl Desktop {
    pub(crate) fn settings_edited(&mut self, w: &mut Window, cx: &mut Cx) {
        let rev = self.s.settings_revision();
        cx.spawn_in(w, async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(150)).await;
            let valid = this.update_in(cx, |ui, w, cx| {
                if !ui.s.shows_config() || ui.s.data("settings-revision") != rev {
                    return false;
                }
                let valid = ui.s.settings_syntax_ok();
                ui.sync(w, cx);
                valid
            });
            if !matches!(valid, Ok(true)) {
                return;
            }
            cx.background_executor().timer(std::time::Duration::from_millis(650)).await;
            let _ = this.update_in(cx, |ui, w, cx| {
                if ui.s.data("settings-revision") == rev && ui.s.shows_config() {
                    ui.s.check_settings_revision(rev);
                    ui.sync(w, cx)
                }
            });
        })
        .detach();
    }
    fn code_editor(&self, window: &Window, cx: &Cx) -> Div {
        let input = self.inputs["settings-draft"].clone();
        let count = self.s.field("settings-draft").split('\n').count();
        let width = 24. + count.to_string().len() as f32 * 7.5;
        let cap = (f32::from(window.viewport_size().height) * 0.5).clamp(51., 396.);
        let height = (28. + count as f32 * 23.).min(cap);
        let error = self.s.data("settings-check")["line"].as_u64().unwrap_or_default() as usize;
        let gutter = canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                let offset = input.read(cx).scroll_y();
                for i in (offset / px(23.)) as usize..count {
                    let y = bounds.top() + px(23.) * i - offset;
                    if y >= bounds.bottom() {
                        break;
                    }
                    let number: SharedString = (i + 1).to_string().into();
                    let mut run = window.text_style().to_run(number.len());
                    run.font = font("Geist Mono");
                    run.color = rgb(if i + 1 == error { RED } else { DIM }).into();
                    let n = window.text_system().shape_line(number, px(13.5), &[run], None);
                    let _ = n.paint(
                        point(bounds.right() - px(10.) - n.width, y),
                        px(23.),
                        TextAlign::Left,
                        None,
                        window,
                        cx,
                    );
                }
            },
        )
        .size_full();
        div()
            .w_full()
            .h(px(height))
            .flex_none()
            .rounded(px(10.))
            .bg(rgb(0x101113))
            .border_1()
            .border_color(rgb(0x27282c))
            .measure("settings-code", cx)
            .child(
                div()
                    .min_w_0()
                    .h(px(height))
                    .ml(px(width))
                    .pl(px(6.))
                    .pr(px(16.))
                    .py(px(14.))
                    .measure("settings-editor", cx)
                    .child(self.inputs["settings-draft"].clone()),
            )
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .h(px(height))
                    .w(px(width))
                    .py(px(14.))
                    .measure("settings-gutter", cx)
                    .child(div().size_full().overflow_hidden().child(gutter)),
            )
    }
    pub(crate) fn settings_editor(&self, window: &Window, cx: &Cx) -> Div {
        let s = &self.s;
        let path = text(&s.config["path"]).to_owned();
        let viewing = s.data("settings-viewing") == true;
        let icon = |name| sidebar::icon_control(name, 36., 28., 15., HOVER);
        let file = row()
            .w_full()
            .gap(px(10.))
            .mb(px(8.))
            .measure("settings-file", cx)
            .child(shell::icon("file").size(px(16.)).text_color(rgb(SOFT)))
            .child(version("basalt_config.json").measure("settings-file-path", cx))
            .child(
                icon("copy")
                    .measure("settings-copy", cx)
                    .id("settings-copy")
                    .cursor_pointer()
                    .tooltip({
                        let hint = SharedString::from(format!("Copy path · {path}"));
                        move |_, cx| cx.new(|_| Tip(hint.clone())).into()
                    })
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        ui.copy_text(path.clone(), "Copied the path.", cx);
                    })),
            )
            .when(!viewing, |d| {
                d.child(div().flex_1()).child(
                    action(
                        cx,
                        "settings-salty",
                        row()
                            .gap(px(8.))
                            .px(px(10.))
                            .h(px(32.))
                            .rounded(px(7.))
                            .text_color(rgb(SOFT))
                            .text_size(px(13.))
                            .hover(|d| d.bg(rgb(HOVER)).text_color(rgb(FG)))
                            .child(shell::icon("hex").size(px(17.)))
                            .child("Ask Salty")
                            .measure("settings-salty", cx),
                        |s| ask(s, ""),
                    )
                    .tooltip(|_, cx| cx.new(|_| Tip("Ask Salty about this file".into())).into()),
                )
            });
        let mut content = col().flex_none().measure("settings-config", cx).child(file);
        if viewing {
            let save = s.data("saved");
            let diff = text(&save["diff"]);
            let height = (f32::from(window.viewport_size().height) - 300.).max(184.);
            content = content
                .child(
                    scroll("settings-diff")
                        .flex_initial()
                        .min_h(px(184.))
                        .max_h(px(height))
                        .bg(rgb(0x101113))
                        .border_1()
                        .border_color(rgb(0x27282c))
                        .rounded(px(10.))
                        .py(px(14.))
                        .when(diff.is_empty(), |d| d.child(label("Same as the running file", 13., SOFT)))
                        .children(diff_rows(diff).map(|l| diff_line(l).font_family("Geist Mono"))),
                )
                .child(
                    row()
                        .gap(px(8.))
                        .mt(px(10.))
                        .child(label(format!("Save {} against the running file", text(&save["id"])), 13., DIM).flex_1())
                        .child(action(cx, "settings-unview", quiet_button("Back to the editor"), |s| {
                            s.cache.remove("settings-viewing");
                        }))
                        .when(!diff.is_empty(), |d| {
                            d.child(action(
                                cx,
                                "settings-rollback",
                                dialog_accept("Roll back to this save"),
                                State::ask_rollback,
                            ))
                        }),
                );
        } else {
            content = content.child(self.code_editor(window, cx)).child(config_bar(s, cx));
        }
        let mut history = list(s.data("/m/v1/config/history")).iter().collect::<Vec<_>>();
        history.sort_by_key(|v| std::cmp::Reverse(v["time"].as_i64().unwrap_or_default()));
        content.child(self.cache_section(cx)).child(heading("Earlier saves").measure("settings-history", cx)).child(
            rows()
                .when(history.is_empty(), |d| {
                    d.child(
                        empty("No earlier saves yet. The running file is kept here before every save.")
                            .measure("settings-no-history", cx),
                    )
                })
                .children(history.into_iter().take(12).enumerate().map(|(i, v)| {
                    let id = text(&v["id"]).to_owned();
                    let mut title = date(&v["time"]);
                    title[..1].make_ascii_uppercase();
                    line(title, file_size(number(&v["size"])))
                        .when(viewing && s.data("saved")["id"] == id, |d| d.bg(rgb(SELECTED)))
                        .child(action(
                            cx,
                            ("saved", i),
                            row().child(face("View changes")).when(i == 0, |d| d.measure("settings-version", cx)),
                            move |s| s.view_save(&id),
                        ))
                })),
        )
    }
}

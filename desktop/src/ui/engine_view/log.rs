use super::*;

fn severity(text: &str) -> Option<u32> {
    if ["error", "failed", "traceback"].iter().any(|k| text.contains(k)) {
        Some(RED)
    } else if text.contains("warn") {
        Some(WARN)
    } else {
        None
    }
}
fn filtered(s: &State) -> Vec<(&V, Option<u32>)> {
    let search = s.field("log-search").trim().to_lowercase();
    let mode = text(s.data("log-filter"));
    let source = s
        .data("log-paused")
        .as_array()
        .map(|v| v.iter().collect::<Vec<_>>())
        .unwrap_or_else(|| s.logs.iter().rev().take(400).rev().collect());
    source
        .into_iter()
        .filter_map(|l| {
            let line = text(&l["text"]).to_lowercase();
            let level = severity(&line);
            let show = match mode {
                "Manager" => l["source"] == "manager",
                "Engine" => l["source"] != "manager",
                "Warnings" => level == Some(WARN),
                "Errors" => level == Some(RED),
                _ => true,
            };
            (show && line.contains(&search)).then_some((l, level))
        })
        .collect()
}
impl Desktop {
    pub(super) fn log_view(&self, width: f32, window: &Window, cx: &Cx) -> Div {
        let s = &self.s;
        let paused = s.data("log-paused").is_array();
        let entries = filtered(s);
        let total = s.data("log-paused").as_array().map_or_else(|| s.logs.len().min(400), Vec::len);
        let search = row()
            .min_w(px(140.))
            .flex_1()
            .gap(px(8.))
            .h(px(36.))
            .rounded(px(8.))
            .bg(rgb(0x151618))
            .border_1()
            .border_color(rgb(0x292a2d))
            .px(px(12.))
            .child(icon("search").size(px(16.)).text_color(rgb(SOFT)))
            .child(div().flex_1().min_w_0().child(self.inputs["log-search"].clone()));
        let pause = action(
            cx,
            "log-pause",
            pages::tool(if paused { "Resume" } else { "Pause" }, Some(if paused { "play" } else { "pause" }))
                .h(px(32.))
                .px(px(9.)),
            move |s| {
                if paused {
                    s.cache.remove("log-paused");
                } else {
                    s.cache.insert("log-paused".into(), json!(s.logs.iter().rev().take(400).rev().collect::<Vec<_>>()));
                }
            },
        );
        let copy = pages::tool("Copy", Some("copy")).h(px(32.)).px(px(9.)).id("log-copy").cursor_pointer().on_click(
            cx.listener(|ui, _, w, cx| {
                let text = filtered(&ui.s).iter().map(|(v, _)| text(&v["text"])).collect::<Vec<_>>().join("\n");
                if !text.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    ui.s.notice = "Copied.".into();
                    ui.sync(w, cx)
                }
            }),
        );
        let toolbar = row()
            .gap(px(10.))
            .flex_wrap()
            .child(search)
            .child(pages::selection(s, cx, "log-filter", &["All", "Engine", "Manager", "Warnings", "Errors"]))
            .child(pause)
            .child(copy);
        let height =
            (f32::from(window.viewport_size().height) - if width < 640. { 475. } else { 388. }).clamp(170., 700.);
        let count = entries.len();
        let logs = scroll("engine-log")
            .track_scroll(&self.engine_log)
            .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
            .overflow_x_scroll()
            .flex_none()
            .flex_basis(auto())
            .h(px(height))
            .font_family("Geist Mono")
            .measure("engine-log", cx)
            .when(count == 0, |d| {
                d.child(settings_view::empty(if total == 0 { "No log lines yet." } else { "No matching lines." }))
            })
            .children(entries.into_iter().map(|(l, level)| {
                let source = text(&l["source"]);
                let source = match source {
                    "manager" => "Manager",
                    "engine" => "Engine",
                    _ => source,
                };
                row()
                    .flex_none()
                    .gap(px(16.))
                    .h(px(24.))
                    .child(label(source.to_owned(), 12.5, DIM).w(px(74.)).flex_none().truncate())
                    .child(
                        label(text(&l["text"]).to_owned(), 12.5, level.unwrap_or(0xc9ccd1))
                            .whitespace_nowrap()
                            .flex_none(),
                    )
            }));
        let foot = row()
            .justify_between()
            .border_t_1()
            .border_color(rgb(0x26272a))
            .pt(px(14.))
            .child(label(format!("{count} of {total} lines"), 13., SOFT))
            .child(
                label("Jump to latest", 13., SOFT)
                    .hover(|d| d.text_color(rgb(FG)))
                    .id("log-tail")
                    .cursor_pointer()
                    .on_click(cx.listener(|ui, _, w, cx| {
                        ui.s.cache.remove("log-paused");
                        ui.engine_log.scroll_to_bottom();
                        ui.sync(w, cx)
                    })),
            );
        col().gap(px(16.)).child(toolbar).child(logs).child(foot)
    }
}

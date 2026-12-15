use super::{shell::*, *};

pub(super) fn line_card() -> Div {
    row().w_full().gap(px(20.)).min_h(px(71.4)).px(px(18.)).py(px(14.)).bg(rgb(CARD)).rounded(px(10.)).flex_none()
}

pub(super) fn line_name(name: impl Into<SharedString>) -> Div {
    label(name, 15., 0xe9eaec).line_height(px(23.25)).font_family("BasaltMedium").truncate()
}

pub(crate) fn line(name: impl Into<SharedString>, detail: impl Into<SharedString>) -> Div {
    line_card().child(
        col()
            .flex_1()
            .min_w_0()
            .child(line_name(name))
            .child(label(detail, 13., SOFT).line_height(px(20.15)).truncate()),
    )
}
impl Desktop {
    pub fn server_page(&self, window: &Window, cx: &Cx) -> Div {
        let s = &self.s;
        let width = (workspace_width(s, window) - 56.).clamp(1., 844.);
        let (id, body) = match s.page {
            Page::Models => ("models-page", self.models(width, cx)),
            Page::Engine => ("engine-page", self.engine(width, window, cx)),
            Page::Settings => ("settings-page", self.settings(width, window, cx)),
            _ => unreachable!(),
        };
        col().flex_1().h_full().min_w_0().child(
            scroll(id)
                .when(s.page == Page::Settings, |d| d.track_scroll(&self.settings_scroll))
                .items_center()
                .px(px(28.))
                .pt(px(14.))
                .pb(px(32.))
                .child(body.w_full().max_w(px(844.)).flex_none()),
        )
    }
    pub fn server_dialog(&self, mode: &str, cx: &Cx) -> (String, Div) {
        let s = &self.s;
        match mode {
            "engine-keep" | "remove-setting" => self.preference_dialog(mode, cx),
            "cache-limit" | "clear-cache" => self.cache_dialog(mode, cx),
            "cancel-pack" => {
                let file = text(&s.data("cancel-pack")["file"]);
                (
                    "Cancel the download?".into(),
                    section()
                        .child(label(
                            format!(
                                "The partial download of {file} will be deleted. Any installed copy stays in place."
                            ),
                            15.,
                            FG,
                        ))
                        .child(
                            row()
                                .justify_end()
                                .gap(px(12.))
                                .child(button(cx, "Keep it", |s| {
                                    s.modal = None;
                                    s.cache.remove("cancel-pack");
                                }))
                                .child(button(cx, "Cancel the download", State::cancel_pack)),
                        ),
                )
            }
            "engine-confirm" => {
                let (title, detail, yes) = match text(&s.data("engine-confirm")["op"]) {
                    "sleep" => (
                        "Put the model to sleep?",
                        "Its VRAM is freed. It wakes on the next question, which takes a little longer.",
                        "Sleep",
                    ),
                    "unload" => {
                        ("Unload the model?", "It leaves the GPU. Chats wait until a model is loaded again.", "Unload")
                    }
                    _ => (
                        "Stop the engine?",
                        "Replies in progress end, and the model leaves the GPU until you start it again.",
                        "Stop",
                    ),
                };
                (
                    title.into(),
                    section().child(label(detail, 14., SOFT)).child(
                        row().justify_end().gap(px(12.)).child(button(cx, "Cancel", |s| s.modal = None)).child(button(
                            cx,
                            yes,
                            State::confirm_engine,
                        )),
                    ),
                )
            }
            "rollback" => (
                "Roll back the config?".into(),
                section()
                    .child(label(
                        "This restores the selected save and keeps the current file in Earlier saves.",
                        14.,
                        FG,
                    ))
                    .when(s.server["state"] == "running", |d| {
                        d.child(label("Restart the engine to use the restored settings.", 14., SOFT))
                    })
                    .child(
                        row().justify_end().gap(px(10.)).child(button(cx, "Cancel", |s| s.modal = None)).child(button(
                            cx,
                            "Roll back",
                            State::rollback,
                        )),
                    ),
            ),
            "config" | "config-review" => {
                ("basalt_config.json".into(), self.config_dialog(mode == "config-review", cx))
            }
            _ => unreachable!(),
        }
    }
}

use super::{shell::*, *};
use chrono::{Local, TimeZone};
pub(crate) fn line(name: impl Into<SharedString>, detail: impl Into<SharedString>) -> Div {
    row()
        .w_full()
        .gap(px(12.))
        .py(px(12.))
        .border_b_1()
        .border_color(rgb(0x26272c))
        .child(col().flex_1().min_w_0().child(label(name, 15., FG)).child(label(detail, 13., SOFT).truncate()))
}
impl Desktop {
    pub fn server_page(&self, cx: &Cx) -> Div {
        let s = &self.s;
        let (id, body) = match s.page {
            Page::Models => ("models-page", self.models(cx)),
            Page::Engine => ("engine-page", self.engine(cx)),
            Page::Settings => ("settings-page", self.settings(cx)),
            _ => unreachable!(),
        };
        col()
            .flex_1()
            .h_full()
            .min_w_0()
            .child(scroll(id).items_center().px(px(28.)).py(px(22.)).child(body.w_full().max_w(px(900.)).flex_none()))
    }
    fn models(&self, cx: &Cx) -> Div {
        let s = &self.s;
        let query = s.field("search").to_lowercase();
        let mut body = section().child(
            row()
                .gap(px(12.))
                .child(head("Models"))
                .child(div().flex_1())
                .child(div().w(px(210.)).child(self.field("search")))
                .child(button(cx, "Add a model file", |s| s.picker("server-pack"))),
        );
        for (i, (id, v)) in s.transfers.active.iter().enumerate() {
            let target = id.clone();
            let cancel = id.clone();
            let busy = s.transfers.pausing.contains(id);
            body = body.child(
                line(id.clone(), if busy { "Pausing…".into() } else { basalt_desktop::downloads::progress(v) })
                    .when(!busy && v["state"] == "running", |d| {
                        d.child(action(cx, ("pause", i), control("pause", "Pause"), move |s| s.pause_pack(&target)))
                    })
                    .when(!busy, |d| {
                        d.child(action(cx, ("cancel-active", i), control("x", "Cancel"), move |s| {
                            s.ask_cancel_pack(&cancel)
                        }))
                    }),
            );
        }
        for (i, v) in list(&s.models["paused"]).iter().enumerate() {
            let file = text(&v["file"]);
            if !s.paused(file) {
                continue;
            }
            let target = file.to_owned();
            let cancel = file.to_owned();
            let model =
                s.pack_model(file).filter(|m| m["repo"].is_string() && !s.transfers.starting.contains(text(&m["id"])));
            body = body.child(
                line(file.to_owned(), format!("Paused · {} here", bytes(number(&v["done"]))))
                    .when_some(model, |d, m| {
                        let id = text(&m["id"]).to_owned();
                        d.child(action(cx, ("resume", i), control("play", "Resume"), move |s| {
                            s.get_pack(id.clone(), Some(target.clone()))
                        }))
                    })
                    .child(action(cx, ("cancel-partial", i), control("x", "Cancel"), move |s| {
                        s.ask_cancel_pack(&cancel)
                    })),
            );
        }
        for (i, p) in list(&s.models["local"]).iter().enumerate() {
            let name = p["name"].as_str().unwrap_or_else(|| text(&p["file"]));
            if !name.to_lowercase().contains(&query) {
                continue;
            }
            let mut pack = p.clone();
            let id = text(&p["model"]);
            if !id.is_empty()
                && let Some(setup) = list(&s.setup.choices["setups"]).iter().find(|v| v["model"] == id)
            {
                pack["entry"] = setup["entry"].clone();
            }
            let show = !id.is_empty() && s.local_pack(id).is_some_and(|first| first["path"] == p["path"]);
            body = body.child(
                line(name.to_owned(), format!("{} · {}", bytes(number(&p["size"])), text(&p["dir"])))
                    .when(show, |d| {
                        let model = id.to_owned();
                        d.child(self.fit_cell(id, cx)).child(action(
                            cx,
                            ("model-settings", i),
                            control("gear", "Settings"),
                            move |s| s.open_model(&model),
                        ))
                    })
                    .child(action(cx, ("use", i), control("use", "Use"), move |s| {
                        s.go(Page::Settings);
                        s.add_pack(&pack)
                    })),
            );
        }

        let mut models = list(&s.models["catalog"]["models"])
            .iter()
            .filter(|m| s.local_pack(text(&m["id"])).is_none() && text(&m["name"]).to_lowercase().contains(&query))
            .collect::<Vec<_>>();
        let speed = |m: &V| s.model_speed(text(&m["id"]));
        let no_fit = |m: &V| s.plans.answers.get(text(&m["id"])).is_some_and(|a| a["memory"]["verdict"] == "no");
        models.sort_by(|a, b| no_fit(a).cmp(&no_fit(b)).then_with(|| speed(b).total_cmp(&speed(a))));
        body.children(models.into_iter().enumerate().map(|(i, m)| {
            let id = text(&m["id"]).to_owned();
            let rate = speed(m);
            let busy = s.transfers.starting.contains(&id);
            let transfer = s
                .transfers
                .active
                .keys()
                .map(String::as_str)
                .chain(list(&s.models["paused"]).iter().map(|p| text(&p["file"])))
                .any(|file| s.pack_model(file).is_some_and(|p| p["id"] == id));
            let detail = basalt_desktop::recommendation::inputs(&m["input"]);
            line(
                text(&m["name"]).to_owned(),
                format!("{detail} · {} context", basalt_desktop::fit::context(number(&m["maxContext"]))),
            )
            .when(m["repo"].is_string(), |d| d.child(self.fit_cell(&id, cx)))
            .when(rate > 0., |d| d.child(label(format!("up to {rate} tok/s"), 14., SOFT)))
            .when(busy, |d| d.child(label("Starting…", 14., SOFT)))
            .when(!m["repo"].is_string(), |d| d.child(label("Not published", 14., SOFT)))
            .when(!transfer && !busy && m["repo"].is_string(), |d| {
                d.child(action(cx, ("get", i), control("dl", "Get"), move |s| s.get_pack(id.clone(), None)))
            })
        }))
    }
    fn settings(&self, cx: &Cx) -> Div {
        let s = &self.s;
        let settings = s.data("/m/v1/settings");
        let storage = s.data("/m/v1/storage");
        section()
            .child(head("Server"))
            .child(line(s.name().to_owned(), if s.connected { "Connected" } else { "Disconnected" }).child(button(
                cx,
                "Add a server",
                State::add_server,
            )))
            .child(head("Models"))
            .children(list(&settings["model_dirs"]).iter().map(|v| {
                line(text(&v["path"]).to_owned(), if v["writable"] == true { "Downloads" } else { "Read only" })
            }))
            .child(row().child(button(cx, "Add a folder", |s| s.picker("server-folder"))))
            .child(head("Configuration"))
            .child(line("basalt_config.json", text(&s.config["path"]).to_owned()).child(button(
                cx,
                "Edit config",
                |s| s.edit_config(text(&s.config["text"]).to_owned()),
            )))
            .child(head("Earlier saves"))
            .when(list(s.data("/m/v1/config/history")).is_empty(), |d| {
                d.child(label("No earlier saves yet. The running file is kept here before every save.", 14., SOFT))
            })
            .children(list(s.data("/m/v1/config/history")).iter().take(12).enumerate().map(|(i, v)| {
                let id = text(&v["id"]).to_owned();
                let date = v["time"]
                    .as_i64()
                    .and_then(|t| Local.timestamp_opt(t, 0).single())
                    .map(|d| d.format("%b %e, %Y at %H:%M:%S").to_string())
                    .unwrap_or_else(|| id.clone());
                line(date, bytes(number(&v["size"]))).child(action(
                    cx,
                    ("saved", i),
                    control("clock", "View"),
                    move |s| s.view_save(&id),
                ))
            }))
            .child(head("Storage"))
            .children(list(&storage["drives"]).iter().map(|v| {
                line(
                    text(&v["mount"]).to_owned(),
                    format!(
                        "{} free of {}",
                        bytes(number(&v["free_mib"]) * 1048576.),
                        bytes(number(&v["total_mib"]) * 1048576.)
                    ),
                )
            }))
            .child(head("Devices"))
            .children(list(s.data("/m/v1/devices")).iter().map(|v| line(text(&v["name"]).to_owned(), "Paired")))
    }
    pub fn server_dialog(&self, mode: &str, cx: &Cx) -> (String, Div) {
        let s = &self.s;
        match mode {
            "model-fit" => self.fit_dialog(),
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
            "switch" => {
                let tag = text(s.data("switch-tag"));
                let copy = s.data("fit-version")["kind"] == "unreadable";
                (
                    format!("Switch to Basalt {tag}?"),
                    section().child(label(s.switch_info(), 14., SOFT)).child(
                        row().justify_end().gap(px(12.)).child(button(cx, "Cancel", |s| s.modal = None)).child(button(
                            cx,
                            if copy { "Keep a copy and switch" } else { "Switch" },
                            State::confirm_switch,
                        )),
                    ),
                )
            }
            "saved" => {
                let diff = text(&s.data("saved")["diff"]);
                (
                    "Saved configuration".into(),
                    section()
                        .child(scroll("saved").max_h(px(400.)).flex_initial().child(code_block(if diff.is_empty() {
                            "Same as the current config."
                        } else {
                            diff
                        })))
                        .child(
                            row()
                                .justify_end()
                                .gap(px(10.))
                                .child(button(cx, "Back", |s| s.modal = None))
                                .when(!diff.is_empty(), |d| {
                                    d.child(button(cx, "Roll back to this save", State::ask_rollback))
                                }),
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
                        row()
                            .justify_end()
                            .gap(px(10.))
                            .child(button(cx, "Cancel", |s| s.modal = Some("saved".into())))
                            .child(button(cx, "Roll back", State::rollback)),
                    ),
            ),
            "config" => {
                let check = s.data("check");
                let current = text(s.data("checked-text")) == s.field("config") && !check.is_null();
                (
                    "basalt_config.json".into(),
                    section()
                        .child(self.field("config"))
                        .when(current, |d| {
                            d.child(
                                scroll("problems")
                                    .flex_initial()
                                    .max_h(px(180.))
                                    .children(list(&check["problems"]).iter().map(|v| {
                                        label(format!("{}  {}", text(&v["at"]), text(&v["message"])), 14., RED)
                                    }))
                                    .child(code_block(text(&check["diff"]))),
                            )
                        })
                        .child(row().gap(px(10.)).child(button(cx, "Check", State::check_config)).when(
                            current && check["valid"] == true,
                            |d| {
                                d.child(button(
                                    cx,
                                    if s.server["state"] == "running" { "Save and restart" } else { "Save" },
                                    State::save_config,
                                ))
                            },
                        )),
                )
            }
            _ => unreachable!(),
        }
    }
}

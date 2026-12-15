use super::{shell::*, *};
fn line(name: impl Into<SharedString>, detail: impl Into<SharedString>) -> Div {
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
                    .when(show, |d| d.child(self.fit_cell(id, cx)))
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
    fn engine(&self, cx: &Cx) -> Div {
        let s = &self.s;
        let status = text(&s.server["state"]);
        let running = status == "running";
        let active = text(&s.engine["active"]);
        let mut body = section()
            .child(
                row()
                    .gap(px(16.))
                    .child(head(format!("Basalt {active}")))
                    .child(label(status.to_owned(), 14., if running { GREEN } else { SOFT }))
                    .child(div().flex_1())
                    .child(button(cx, if running { "Stop" } else { "Start" }, move |s| {
                        s.server_op(if running { "stop" } else { "start" })
                    })),
            )
            .when(!s.model().is_empty(), |d| {
                d.child(line(s.model().to_owned(), "Loaded").child(button(cx, "Unload", |s| s.server_op("unload"))))
            })
            .when(!s.configured(), |d| d.child(row().child(button(cx, "Open Models", |s| s.go(Page::Models)))))
            .child(head("Hardware"));
        for gpu in list(&s.hardware["gpus"]) {
            body = body.child(line(
                text(&gpu["name"]).to_owned(),
                format!(
                    "{} of {} · {}% GPU",
                    bytes(number(&gpu["used_mib"]) * 1048576.),
                    bytes(number(&gpu["vram_mib"]) * 1048576.),
                    number(&gpu["util_pct"])
                ),
            ));
        }
        body = body.child(head("Versions"));
        let installed = list(&s.engine["installed"]);
        let releases = list(s.data("/m/v1/engine/releases"));
        for (i, v) in installed
            .iter()
            .chain(releases.iter().filter(|v| v["pick"].is_object() && !installed.iter().any(|p| p["tag"] == v["tag"])))
            .enumerate()
        {
            let tag = text(&v["tag"]).to_owned();
            body = body.child(
                line(
                    tag.clone(),
                    if v["pick"].is_object() { bytes(number(&v["pick"]["size"])) } else { "Installed".to_owned() },
                )
                .when(tag == active, |d| d.child(label("Active", 14., GREEN)))
                .when(tag != active, |d| {
                    d.child(action(cx, ("switch", i), control("redo", "Switch"), move |s| s.switch_version(&tag)))
                }),
            );
        }
        body.child(head("Logs")).child(code_block(&s.logs.iter().cloned().collect::<Vec<_>>().join("\n")))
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
            .children(list(s.data("/m/v1/config/history")).iter().enumerate().map(|(i, v)| {
                let id = text(&v["id"]).to_owned();
                action(cx, ("saved", i), control("clock", id.clone()), move |s| {
                    s.get(&format!("/m/v1/config/history/{}", encode(&id)), |s, v| {
                        s.cache.insert("saved".into(), v);
                        s.modal = Some("saved".into())
                    })
                })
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
            "switch" => {
                let tag = text(s.data("switch-tag")).to_owned();
                let fit = s.data("fit-version");
                let copy = fit["kind"] == "unreadable";
                let keys = list(&fit["keys"]).iter().map(text).collect::<Vec<_>>().join(", ");
                (
                    format!("Switch to Basalt {tag}?"),
                    section()
                        .child(label(
                            if copy {
                                format!("This version cannot read {keys}. Keep a separate copy without those settings?")
                            } else {
                                "The engine will restart if it is running.".into()
                            },
                            14.,
                            SOFT,
                        ))
                        .child(row().child(button(
                            cx,
                            if copy { "Keep a copy and switch" } else { "Switch" },
                            move |s| {
                                s.modal = None;
                                s.post(
                                    "/m/v1/engine/switch",
                                    json!({"tag":tag,"config":if copy{"copy"}else{"ask"}}),
                                    |s, _| s.refresh_engine(),
                                )
                            },
                        ))),
                )
            }
            "saved" => (
                "Saved configuration".into(),
                col().child(
                    scroll("saved").max_h(px(400.)).flex_initial().child(code_block(text(&s.data("saved")["diff"]))),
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
                        .child(
                            row()
                                .gap(px(10.))
                                .child(button(cx, "Check", State::check_config))
                                .when(current && check["valid"] == true, |d| {
                                    d.child(button(cx, "Save", State::save_config))
                                }),
                        ),
                )
            }
            _ => unreachable!(),
        }
    }
}

use super::{pages::line, shell::*, *};
use basalt_desktop::preferences::Removal;
use chrono::{Local, TimeZone};

fn date(v: &V) -> String {
    v.as_i64()
        .and_then(|t| Local.timestamp_opt(t, 0).single())
        .map(|d| d.format("%b %e, %Y at %H:%M").to_string())
        .unwrap_or_else(|| "Unknown".into())
}
impl Desktop {
    pub fn settings(&self, cx: &Cx) -> Div {
        let s = &self.s;
        let settings = s.data("/m/v1/settings");

        let path = list(&settings["model_dirs"])
            .iter()
            .find(|d| d["writable"] == true)
            .and_then(|d| d["path"].as_str())
            .unwrap_or("");
        let config = text(&s.config["text"]);
        col()
            .child(page_heading("Settings", format!("For {}.", s.name())))
            .child(
                line("Models folder", format!("Where {} keeps and downloads its models", s.name()))
                    .child(label(path.to_owned(), 13., SOFT).font_family("Geist Mono").max_w(px(240.)).truncate())
                    .child(button(cx, "Change", |s| s.picker("server-folder")).h(px(38.)).px(px(18.))),
            )
            .child(
                line("Engine version", "Updates install when nothing is running")
                    .mt(px(6.))
                    .child(label(s.engine["active"].as_str().unwrap_or("None").to_owned(), 14., FG))
                    .child(
                        button(cx, "Check", |s| {
                            s.cache.insert("show-versions".into(), json!(true));
                            s.go(Page::Engine)
                        })
                        .h(px(38.))
                        .px(px(18.)),
                    ),
            )
            .child(label("Config file", 14., SOFT).mt(px(26.)).mb(px(4.)))
            .child(
                row()
                    .gap(px(12.))
                    .mb(px(6.))
                    .child(label("basalt_config.json", 14., FG))
                    .child(
                        label(text(&s.config["path"]).to_owned(), 13., MUTED)
                            .font_family("Geist Mono")
                            .min_w_0()
                            .truncate(),
                    )
                    .child(div().flex_1())
                    .child(button(cx, "Edit config", |s| {
                        if s.cache.remove("salty-config").is_some() {
                            s.modal = Some("config".into());
                            s.focus = Some("config")
                        } else {
                            s.edit_config(text(&s.config["text"]).to_owned())
                        }
                    })),
            )
            .child(
                scroll("config-preview")
                    .flex_initial()
                    .max_h(px(300.))
                    .min_h(px(110.))
                    .py(px(12.))
                    .px(px(14.))
                    .rounded(px(10.))
                    .bg(rgb(CARD))
                    .font_family("Geist Mono")
                    .children(config.lines().enumerate().map(|(i, l)| {
                        row()
                            .flex_none()
                            .gap(px(14.))
                            .child(label((i + 1).to_string(), 13., MUTED).w(px(22.)))
                            .child(label(l.to_owned(), 13., FG).truncate())
                    })),
            )
            .child(label("Earlier saves", 14., SOFT).mt(px(26.)).mb(px(14.)))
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
            .child(self.cache_section(cx).mt(px(26.)))
            .child(self.model_files(cx))
            .child(self.server_details(cx))
            .child(self.share_section(cx))
            .child(head("Versions"))
            .child(line("App", env!("CARGO_PKG_VERSION")))
            .when_some(settings["engine_keep"].as_u64(), |d, n| {
                d.child(line("Engine versions kept", format!("{n} besides the current one")).child(button(
                    cx,
                    "Edit",
                    State::edit_keep,
                )))
            })
    }
    fn model_files(&self, cx: &Cx) -> Div {
        let s = &self.s;
        let packs = list(&s.models["local"]);
        section()
            .child(head("Model files"))
            .when(packs.is_empty() && s.models["local"].is_array(), |d| {
                d.child(label("No model files in the models folders.", 14., SOFT))
            })
            .children(packs.iter().enumerate().map(|(i, p)| {
                let file = text(&p["file"]);
                let used = text(&s.config["text"]).contains(file);
                let detail = format!(
                    "{} · {}{}",
                    bytes(number(&p["size"])),
                    text(&p["dir"]),
                    if used { " · in the config" } else { "" }
                );
                let item = line(file.to_owned(), detail);
                if p["writable"] != true {
                    return item.child(label("Read-only", 14., SOFT));
                }
                let target = Removal::Pack(p.clone());
                item.child(action(cx, ("remove-pack", i), control("", "Delete"), move |s| {
                    s.ask_removal(target.clone())
                }))
            }))
    }
    fn server_details(&self, cx: &Cx) -> Div {
        let s = &self.s;
        let settings = s.data("/m/v1/settings");
        let machine = s.data("/m/v1/machine");
        let devices = s.data("/m/v1/devices");
        let mut body = section().child(head("Drives and hardware"));
        for disk in list(&s.data("/m/v1/storage")["drives"]) {
            let mut detail = format!(
                "{} free of {}",
                bytes(number(&disk["free_mib"]) * 1048576.),
                bytes(number(&disk["total_mib"]) * 1048576.)
            );
            let holds = list(&disk["holds"]).iter().map(text).collect::<Vec<_>>().join(", ");
            if !holds.is_empty() {
                detail.push_str(&format!(" · holds {holds}"))
            }
            body = body.child(line(text(&disk["mount"]).to_owned(), detail));
        }
        if s.hardware.is_object() {
            body = body.child(engine_view::hardware(s))
        }
        body = body.child(head("Servers"));
        for (i, m) in list(&s.machines).iter().enumerate() {
            let address = match text(&m["kind"]) {
                "local" => "This PC".into(),
                "ssh" => format!("Over SSH, {}", text(&m["sshTarget"])),
                _ => format!("{}:{}", text(&m["host"]), m["port"]),
            };
            let fingerprint = text(&m["fingerprint"]).chars().take(16).collect::<String>();
            let detail = if fingerprint.is_empty() { address } else { format!("{address} · key {fingerprint}") };
            let server = m.clone();
            let target = Removal::Server(m.clone());
            let mut item = line(text(&m["name"]).to_owned(), detail);
            if m["id"] == s.machine["id"] {
                item = item.child(label("Current", 14., SOFT))
            } else {
                item = item
                    .child(action(cx, ("select-server", i), control("", "Switch"), move |s| s.select(server.clone())))
            }
            body = body.child(
                item.child(action(cx, ("forget", i), control("", "Forget"), move |s| s.ask_removal(target.clone()))),
            )
        }
        body = body.child(row().child(button(cx, "Add a server", State::add_server))).child(head("This server"));
        if settings.is_object() {
            let scope = if settings["lan"] == true {
                "on this machine and the private network"
            } else {
                "on this machine only"
            };
            let mut detail = format!("127.0.0.1:{}, reached only through the Manager", settings["engine_port"]);
            let wrapper = list(&settings["engine_wrapper"]).iter().map(text).collect::<Vec<_>>().join(" ");
            if !wrapper.is_empty() {
                detail.push_str(&format!(", wrapped in {wrapper}"))
            }
            body = body
                .child(line("Manager", format!("Port {}, {scope}", settings["port"])))
                .child(line("Engine", detail));
        }
        if machine.is_object() {
            let os = machine["os_name"].as_str().filter(|s| !s.is_empty()).unwrap_or_else(|| text(&machine["os"]));
            body = body
                .child(line("System", format!("{os} · {}", text(&machine["arch"]))))
                .child(line(
                    "Driver",
                    format!(
                        "{} · CUDA {}",
                        machine["driver"].as_str().unwrap_or("Missing"),
                        machine["cuda"].as_str().unwrap_or("missing")
                    ),
                ))
                .children(list(&machine["problems"]).iter().map(|v| label(text(v).to_owned(), 14., RED)));
        }
        body.child(head("Paired devices"))
            .when(devices.is_array() && list(devices).is_empty(), |d| {
                d.child(label("No other device can reach this server.", 14., SOFT))
            })
            .children(list(devices).iter().enumerate().map(|(i, d)| {
                let target = Removal::Device(d.clone());
                line(
                    text(&d["name"]).to_owned(),
                    format!("Paired {} · seen {}", date(&d["created"]), date(&d["last_seen"])),
                )
                .child(action(cx, ("revoke", i), control("", "Revoke"), move |s| s.ask_removal(target.clone())))
            }))
    }
    pub fn preference_dialog(&self, mode: &str, cx: &Cx) -> (String, Div) {
        if mode == "engine-keep" {
            return (
                "Engine versions kept".into(),
                section()
                    .child(label("Keep 0 to 50 versions besides the current one.", 14., SOFT))
                    .child(self.field("engine-keep"))
                    .child(
                        row().justify_end().gap(px(10.)).child(button(cx, "Cancel", |s| s.modal = None)).child(button(
                            cx,
                            "Save",
                            State::save_keep,
                        )),
                    ),
            );
        }
        let (title, detail, yes) = match self.s.removal.as_ref() {
            Some(Removal::Pack(p)) => {
                let file = text(&p["file"]);
                let warn = if text(&self.s.config["text"]).contains(file) {
                    " The config uses it, so that entry will not load."
                } else {
                    ""
                };
                (
                    format!("Delete {file}?"),
                    format!("This removes {} from {}.{warn}", bytes(number(&p["size"])), text(&p["dir"])),
                    "Delete",
                )
            }
            Some(Removal::Device(d)) => (
                format!("Revoke {}?", text(&d["name"])),
                "It can no longer reach this server. It needs a new pairing code to come back.".into(),
                "Revoke",
            ),
            Some(Removal::Server(m)) => (
                format!("Forget {}?", text(&m["name"])),
                "This app stops reaching it. Pairing again needs a new code.".into(),
                "Forget",
            ),
            None => return ("Selection changed".into(), section()),
        };
        (
            title,
            section().child(label(detail, 14., FG)).child(
                row()
                    .justify_end()
                    .gap(px(10.))
                    .child(button(cx, "Cancel", |s| {
                        s.modal = None;
                        s.removal = None
                    }))
                    .child(button(cx, yes, State::confirm_removal)),
            ),
        )
    }
}

impl Desktop {
    fn cache_section(&self, cx: &Cx) -> Div {
        use basalt_desktop::cache_settings::{LIMITS, summary, usage};
        let s = &self.s;
        let mut d = section().child(label("Conversation cache", 14., SOFT));
        match s.cache_config() {
            Ok(cfg) => {
                for (key, title) in LIMITS {
                    d = d.child(
                        line(title, summary(&cfg, key))
                            .child(action(cx, key, control("", "Edit"), move |s| s.edit_limit(key))),
                    )
                }
            }
            Err(e) => d = d.child(label(e, 14., SOFT)),
        }
        let running = s.server["state"] == "running";
        let dirs = list(&s.data("/m/v1/storage")["conversations"]);
        d.child(
            line("In use", if running { usage(&s.frame) } else { "RAM usage appears while the engine runs.".into() })
                .child(label(format!("{} on disk", bytes(s.cache_size().max(0.))), 14., SOFT)),
        )
        .children(dirs.iter().map(|v| line(text(&v["path"]).to_owned(), bytes(number(&v["bytes"])))))
        .when(running || dirs.iter().any(|v| number(&v["files"]) > 0.), |d| {
            d.child(row().child(button(cx, "Clear the conversation cache", State::ask_clear_cache)))
        })
    }
    pub fn cache_dialog(&self, mode: &str, cx: &Cx) -> (String, Div) {
        let s = &self.s;
        let mut d = section();
        let (title, yes, act): (&str, &'static str, fn(&mut State)) = if mode == "cache-limit" {
            let title = basalt_desktop::cache_settings::LIMITS
                .iter()
                .find(|(k, _)| s.data("cache-key") == *k)
                .map_or("Cache limit", |(_, t)| *t);
            d = d
                .child(label(
                    "Enter MiB or 0 to turn it off. Review and save the config to apply the change.",
                    14.,
                    SOFT,
                ))
                .child(self.field("cache-limit"));
            (title, "Review config", State::review_limit)
        } else {
            let effect = if s.server["state"] == "running" { " and restarts the engine" } else { "" };
            d = d.child(label(
                format!(
                    "This removes {} of cached conversations{effect}. Chats are kept. Their next answer starts cold.",
                    bytes(s.cache_size().max(0.))
                ),
                14.,
                FG,
            ));
            ("Clear the conversation cache?", "Clear", State::confirm_clear_cache)
        };
        (
            title.into(),
            d.child(
                row()
                    .justify_end()
                    .gap(px(10.))
                    .child(button(cx, "Cancel", |s| s.modal = None))
                    .child(button(cx, yes, act)),
            ),
        )
    }
}

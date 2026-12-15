use super::{pages::line, panels::file_size, shell::*, *};
use basalt_desktop::preferences::Removal;
use chrono::{Local, TimeZone};

#[path = "settings_editor.rs"]
mod editor;
#[path = "settings_numbers.rs"]
mod numbers;
pub(super) use editor::highlight;
pub(super) use numbers::is_number;

const INK: u32 = 0xe9eaec;
const DIM: u32 = 0x74777e;
const SELECTED: u32 = 0x1e1f23;
fn date(v: &V) -> String {
    let Some(d) = v.as_i64().and_then(|t| Local.timestamp_opt(t, 0).single()) else { return "Unknown".into() };
    let today = Local::now().date_naive();
    let day = if d.date_naive() == today {
        "today".into()
    } else if Some(d.date_naive()) == today.pred_opt() {
        "yesterday".into()
    } else {
        d.format("%b %-d").to_string()
    };
    format!("{day} {}", d.format("%H:%M"))
}
fn cut(s: &str, max: usize) -> String {
    let n = s.chars().count();
    if n <= max {
        return s.into();
    }
    let left = ((max - 3) * 2).div_ceil(5);
    format!(
        "{}...{}",
        s.chars().take(left).collect::<String>(),
        s.chars().skip(n - (max - 3 - left)).collect::<String>()
    )
}
pub(super) fn heading(t: &'static str) -> Div {
    label(t, 14., SOFT).line_height(px(21.695)).mt(px(26.)).mb(px(4.)).flex_none()
}
pub(super) fn empty(t: impl Into<SharedString>) -> Div {
    label(t, 14., DIM).line_height(px(21.695)).py(px(12.)).flex_none()
}
pub(super) fn rows() -> Div {
    col().w_full().gap(px(6.)).flex_none()
}
pub(super) fn face(t: &'static str) -> Div {
    page_button(t, INK).hover(|d| d.border_color(rgb(0x404146)).text_color(rgb(0xffffff)))
}
fn version(t: impl Into<SharedString>) -> Div {
    label(t, 14., INK).font_family("BasaltMedium").line_height(px(21.695)).flex_none()
}
fn code_path(path: &str, max: usize, id: &'static str, cx: &Cx) -> Stateful<Div> {
    let full: SharedString = path.to_owned().into();
    let size = if max == 48 { 13. } else { 12.5 };
    label(cut(path, max), size, if max == 48 { SOFT } else { DIM })
        .line_height(px(size * 1.55))
        .font_family("Geist Mono")
        .when(max == 48, |d| d.max_w(px(380.)))
        .min_w_0()
        .truncate()
        .measure(id, cx)
        .id(id)
        .tooltip(move |_, cx| cx.new(|_| Tip(full.clone())).into())
}
impl Desktop {
    pub(super) fn sync_settings_clock(&mut self, w: &mut Window, cx: &mut Cx) {
        if self.s.page != Page::Settings {
            self.settings_clock = None;
            self.settings_scroll.set_offset(Point::default());
            return;
        }
        if self.host.is_none() || self.settings_clock.is_some() {
            return;
        }
        self.settings_clock = Some(cx.spawn_in(w, async move |this, cx| {
            loop {
                Timer::after(std::time::Duration::from_secs(2)).await;
                if this
                    .update_in(cx, |ui, w, cx| {
                        ui.s.refresh_settings_storage();
                        ui.sync(w, cx);
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
    }
    pub fn settings(&self, _width: f32, window: &Window, cx: &Cx) -> Div {
        let s = &self.s;
        let settings = s.data("/m/v1/settings");
        let path = list(&settings["model_dirs"])
            .iter()
            .find(|d| d["writable"] == true)
            .and_then(|d| d["path"].as_str())
            .unwrap_or("");
        let tag = s.engine["active"].as_str().filter(|v| !v.is_empty()).unwrap_or("None");
        col()
            .child(page_heading("Settings", format!("For {}.", s.name()), cx))
            .child(
                rows()
                    .child(
                        line("Models folder", format!("Where {} keeps and downloads its models", s.name()))
                            .measure("settings-folder", cx)
                            .child(code_path(path, 48, "settings-path", cx))
                            .child(action(
                                cx,
                                "settings-change",
                                row().child(face("Change")).measure("settings-change", cx),
                                |s| s.picker("server-folder"),
                            )),
                    )
                    .child(
                        line("Engine version", "Updates install when nothing is running")
                            .measure("settings-engine", cx)
                            .child(version(tag.to_owned()))
                            .child(action(
                                cx,
                                "settings-check",
                                row().child(face("Check")).measure("settings-check", cx),
                                |s| {
                                    s.cache.insert("show-versions".into(), json!(true));
                                    s.go(Page::Engine)
                                },
                            )),
                    ),
            )
            .child(self.settings_editor(window, cx))
            .child(self.cache_section(cx))
            .child(self.model_files(cx))
            .child(self.server_details(cx))
            .child(self.share_section(cx))
            .child(heading("Versions"))
            .child(
                rows().child(line("App", "Basalt for this computer").child(version(env!("CARGO_PKG_VERSION")))).child(
                    line("Engine versions kept", "Besides the current one, so switching back needs no download")
                        .child(self.setting_number("settings-keep", 64., cx)),
                ),
            )
            .child(support(cx))
    }
    fn model_files(&self, cx: &Cx) -> Div {
        let s = &self.s;
        let mut files = list(&s.models["local"]).iter().collect::<Vec<_>>();
        files.sort_by_key(|v| std::cmp::Reverse(v["size"].as_u64().unwrap_or_default()));
        col().flex_none().child(heading("Model files").measure("settings-files", cx)).child(
            rows().when(files.is_empty(), |d| d.child(empty("No model files in the models folders."))).children(
                files.into_iter().enumerate().map(|(i, p)| {
                    let name = text(&p["file"]);
                    let used = if text(&s.config["text"]).contains(name) { " · in the config" } else { "" };
                    let detail = format!("{} · {}{used}", file_size(number(&p["size"])), cut(text(&p["dir"]), 60));
                    let target = Removal::Pack(p.clone());
                    let path: SharedString = text(&p["path"]).to_owned().into();
                    line(name.to_owned(), detail)
                        .id(("pack", i))
                        .tooltip(move |_, cx| cx.new(|_| Tip(path.clone())).into())
                        .when_else(
                            p["writable"] == true,
                            |d| {
                                d.child(action(cx, ("remove-pack", i), face("Delete"), move |s| {
                                    s.ask_removal(target.clone())
                                }))
                            },
                            |d| d.child(label("Read-only", 13., DIM)),
                        )
                }),
            ),
        )
    }
    fn server_details(&self, cx: &Cx) -> Div {
        let s = &self.s;
        let mut body = col()
            .flex_none()
            .child(hardware(s.data("/m/v1/storage"), cx))
            .child(heading("Servers").measure("settings-servers", cx));
        let mut servers = rows();
        for (i, m) in list(&s.machines).iter().enumerate() {
            let address = match text(&m["kind"]) {
                "local" => "This PC".into(),
                "ssh" => format!("Over SSH, {}", text(&m["sshTarget"])),
                _ => format!("{}:{}", text(&m["host"]), m["port"]),
            };
            let fingerprint = text(&m["fingerprint"]).chars().take(16).collect::<Vec<_>>();
            let key = fingerprint
                .as_chunks::<4>()
                .0
                .iter()
                .map(|v| v.iter().collect::<String>())
                .collect::<Vec<_>>()
                .join(" ");
            let server = m.clone();
            let target = Removal::Server(m.clone());
            let current = m["id"] == s.machine["id"];
            let item = row()
                .w_full()
                .gap(px(20.))
                .px(px(18.))
                .py(px(14.))
                .rounded(px(10.))
                .bg(rgb(if current { SELECTED } else { CARD }))
                .child(
                    col()
                        .flex_1()
                        .min_w_0()
                        .child(
                            label(text(&m["name"]).to_owned(), 15., INK)
                                .font_family("BasaltMedium")
                                .line_height(px(23.25))
                                .truncate(),
                        )
                        .child(
                            label(format!("{address} · key {key}"), 13., SOFT)
                                .font_family("Geist Mono")
                                .line_height(px(20.15))
                                .truncate(),
                        ),
                )
                .when_else(
                    current,
                    |d| d.child(label("Current", 13., SOFT)),
                    |d| d.child(action(cx, ("select-server", i), face("Switch"), move |s| s.select(server.clone()))),
                )
                .child(action(cx, ("forget", i), quiet_button("Forget"), move |s| s.ask_removal(target.clone())));
            servers = servers.child(item)
        }
        body = body
            .child(servers.measure("settings-server-list", cx))
            .child(row().mt(px(22.)).child(action(
                cx,
                "settings-add",
                row().child(face("Add a server")),
                State::add_server,
            )))
            .child(heading("This server"))
            .child(facts(s).measure("settings-facts", cx));
        let devices = list(s.data("/m/v1/devices"));
        body.child(heading("Paired devices").measure("settings-devices", cx))
            .child(
                rows()
                    .when(devices.is_empty(), |d| d.child(empty(format!("No other device can reach {}.", s.name()))))
                    .children(devices.iter().enumerate().map(|(i, d)| {
                        let target = Removal::Device(d.clone());
                        line(
                            text(&d["name"]).to_owned(),
                            format!("Paired {} · seen {}", date(&d["created"]), date(&d["last_seen"])),
                        )
                        .child(action(cx, ("revoke", i), face("Revoke"), move |s| s.ask_removal(target.clone())))
                    })),
            )
            .child(empty("A revoked device needs a new pairing code to come back."))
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
fn hardware(storage: &V, cx: &Cx) -> Div {
    let hw = &storage["hardware"];
    if !hw.is_object() && list(&storage["drives"]).is_empty() {
        return div();
    }
    let size = |v: &V| file_size(number(v) * 1048576.);
    let mut entries = rows();
    for gpu in list(&hw["gpus"]) {
        let name = text(&gpu["name"]);
        let name = name.strip_prefix("NVIDIA GeForce ").or_else(|| name.strip_prefix("NVIDIA ")).unwrap_or(name);
        let mut detail = format!("{} of {}", size(&gpu["used_mib"]), size(&gpu["vram_mib"]));
        for (k, suffix) in [("util_pct", "% busy"), ("temp_c", " °C")] {
            if !gpu[k].is_null() {
                detail.push_str(&format!(" · {}{suffix}", gpu[k]));
            }
        }
        entries = entries.child(line(format!("GPU {} · {name}", gpu["index"]), detail));
    }
    if hw.is_object() {
        let used = (number(&hw["ram_mib"]) - number(&hw["ram_free_mib"])) * 1048576.;
        entries = entries
            .child(line("RAM", format!("{} used of {}", file_size(used), size(&hw["ram_mib"]))))
            .child(line("CPU", format!("{} · {} threads · {}% busy", text(&hw["cpu"]), hw["cores"], hw["cpu_pct"])));
    }
    for drive in list(&storage["drives"]) {
        let mut detail = format!("{} free of {}", size(&drive["free_mib"]), size(&drive["total_mib"]));
        let holds = list(&drive["holds"]).iter().map(text).collect::<Vec<_>>().join(", ");
        if !holds.is_empty() {
            detail.push_str(&format!(" · holds {holds}"));
        }
        entries = entries.child(
            col()
                .flex_none()
                .bg(rgb(CARD))
                .rounded(px(10.))
                .px(px(18.))
                .py(px(14.))
                .child(
                    label(text(&drive["mount"]).to_owned(), 13., INK)
                        .line_height(px(20.15))
                        .font_family("Geist Mono")
                        .truncate(),
                )
                .child(label(detail, 13., SOFT).line_height(px(20.15)).truncate()),
        );
    }
    col()
        .flex_none()
        .child(heading("Drives and hardware").measure("settings-hardware", cx))
        .child(entries.measure("settings-hardware-rows", cx))
}
fn facts(s: &State) -> Div {
    let settings = s.data("/m/v1/settings");
    let m = s.data("/m/v1/machine");
    let mut body = rows().py(px(6.));
    let fact = |key: &'static str, value: String| {
        let title: SharedString = value.clone().into();
        row()
            .py(px(10.))
            .rounded(px(8.))
            .bg(rgb(CARD))
            .id(key)
            .tooltip(move |_, cx| cx.new(|_| Tip(title.clone())).into())
            .child(label(key, 14., SOFT).line_height(px(21.695)).pl(px(18.)).w(relative(0.34)))
            .child(
                label(value, 14., INK).line_height(px(21.695)).px(px(18.)).text_right().flex_1().min_w_0().truncate(),
            )
    };
    if settings.is_object() {
        let scope =
            if settings["lan"] == true { "on this machine and the private network" } else { "on this machine only" };
        let mut engine = format!("127.0.0.1:{}, reached only through the Manager", settings["engine_port"]);
        let wrapper = list(&settings["engine_wrapper"]).iter().map(text).collect::<Vec<_>>().join(" ");
        if !wrapper.is_empty() {
            engine.push_str(&format!(", wrapped in {wrapper}"));
        }
        body = body.child(fact("Manager", format!("Port {}, {scope}", settings["port"]))).child(fact("Engine", engine));
    }
    if m.is_object() {
        let os = m["os_name"].as_str().filter(|s| !s.is_empty()).unwrap_or_else(|| text(&m["os"]));
        body = body
            .child(fact("CPU", format!("{} · {} threads", text(&m["cpu"]), m["cores"])))
            .child(fact("System", format!("{os} · {}", text(&m["arch"]))))
            .child(fact(
                "Driver",
                format!(
                    "{} · CUDA {}",
                    m["driver"].as_str().filter(|s| !s.is_empty()).unwrap_or("Missing"),
                    m["cuda"].as_str().filter(|s| !s.is_empty()).unwrap_or("missing")
                ),
            ))
            .children(list(&m["problems"]).iter().map(|v| label(text(v).to_owned(), 14., RED)));
    }
    body
}
fn support(cx: &Cx) -> Div {
    let choices = [
        ("GitHub Sponsors", "monthly or one-time", "https://github.com/sponsors/jesdga95", "support-github"),
        ("Ko-fi", "monthly or one-time", "https://ko-fi.com/jesdga", "support-kofi"),
        ("PayPal", "one-time", "https://paypal.me/jesdga", "support-paypal"),
    ];
    let links = row().gap(px(10.)).children(choices.into_iter().map(|(title, note, url, symbol)| {
        col()
            .flex_1()
            .px(px(14.))
            .py(px(12.))
            .gap(px(2.))
            .bg(rgb(SELECTED))
            .rounded(px(8.))
            .group(symbol)
            .hover(|d| d.bg(rgb(HOVER)))
            .id(symbol)
            .cursor_pointer()
            .child(
                icon(symbol)
                    .size(px(18.))
                    .mb(px(8.))
                    .text_color(rgb(0x5f6268))
                    .group_hover(symbol, |d| d.text_color(rgb(ACCENT))),
            )
            .child(version(title))
            .child(label(note, 12., DIM).line_height(px(18.6)))
            .on_click(move |_, _, cx| cx.open_url(url))
    }));
    let alternative = row()
        .flex_wrap()
        .gap(px(3.))
        .child(label("No money needed to help: a", 13., DIM).line_height(px(20.15)))
        .child(
            label("community benchmark run", 13., SOFT)
                .underline()
                .id("community")
                .cursor_pointer()
                .hover(|d| d.text_color(rgb(INK)))
                .on_click(|_, _, cx| cx.open_url("https://github.com/jesdga95/basalt/blob/main/docs/community.md")),
        )
        .child(label("from your hardware helps too.", 13., DIM));
    let about = "Basalt is free. Sponsorship pays for the tokens behind its development and for time on more hardware to test on.";
    col().flex_none().child(heading("Support Basalt")).child(
        col()
            .measure("settings-support", cx)
            .p(px(18.))
            .gap(px(16.))
            .bg(rgb(CARD))
            .rounded(px(10.))
            .mb(px(8.))
            .child(label(about, 14., SOFT))
            .child(links)
            .child(alternative),
    )
}

#[cfg(test)]
#[path = "settings_tests.rs"]
mod tests;

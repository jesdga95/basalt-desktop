use super::{pages::line, panels::file_size, shell::*, *};
use basalt_desktop::preferences::Removal;
use chrono::{Local, TimeZone};

mod diagnostics;
mod editor;
mod numbers;
pub(super) use diagnostics::copy_button as copy_report;
pub(super) use numbers::is_number;

const INK: u32 = 0xe9eaec;
const DIM: u32 = 0x84878e;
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
    pages::section_title(t).mt(px(30.)).mb(px(10.))
}
pub(super) fn empty(t: impl Into<SharedString>) -> Div {
    label(t, 14., DIM).line_height(px(21.695)).py(px(12.)).flex_none()
}
pub(super) fn rows() -> Div {
    col().w_full().flex_none()
}
pub(super) fn face(t: &'static str) -> Div {
    pages::tool(t, None).h(px(32.)).text_size(px(13.)).px(px(11.)).border_color(rgb(0x24252a))
}
fn version(t: impl Into<SharedString>) -> Div {
    label(t, 14., INK).font_family("BasaltMedium").line_height(px(21.695)).flex_none()
}
/// "Windows · x86_64": the system's own name, then the architecture.
fn platform() -> String {
    let os = match std::env::consts::OS {
        "windows" => "Windows",
        "macos" => "macOS",
        "linux" => "Linux",
        other => other,
    };
    format!("{os} · {}", std::env::consts::ARCH)
}
impl Desktop {
    pub(super) fn sync_settings_clock(&mut self, w: &mut Window, cx: &mut Cx) {
        if !self.s.shows_config() {
            self.settings_scroll.set_offset(Point::default());
        }
        if !self.s.shows_storage() {
            self.settings_clock = None;
            return;
        }
        if self.host.is_none() || self.settings_clock.is_some() {
            return;
        }
        self.settings_clock = Some(cx.spawn_in(w, async move |this, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_secs(2)).await;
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
    pub fn settings(&self, width: f32, cx: &Cx) -> Div {
        match self.s.tab() {
            ServerTab::Api => self.share_section(cx),
            ServerTab::Diagnostics => diagnostics::page(&self.s, width, cx),
            ServerTab::About => col()
                .gap(px(30.))
                .child(self.version_card(cx))
                .child(self.zoom_card(cx))
                .child(support(cx))
                .child(self.uninstall_entry(cx)),
            _ => self.server_details(width, cx),
        }
    }
    /// The running version, the update state with its one action, and the Auto-download switch.
    fn version_card(&self, cx: &Cx) -> Div {
        let s = &self.s;
        let v = &s.update;
        let next = text(&v["version"]);
        let status = text(&v["state"]);
        let (word, color, detail) = match status {
            "current" => ("Up to date".into(), GREEN, "Newest version".into()),
            "checking" => ("Checking".into(), INK, "Looking for a newer version".into()),
            "downloading" => {
                let percent = v["percent"].as_u64().unwrap_or_default();
                (format!("Downloading {next}"), INK, format!("{percent}% · installs when you quit"))
            }
            "ready" => (format!("{next} is ready"), INK, "Installs when you quit".into()),
            "restarting" => ("Restarting".into(), INK, String::new()),
            "error" => ("Check failed".into(), RED, text(&v["message"]).to_owned()),
            "unpackaged" => ("Updates off".into(), INK, "Available in the packaged app".into()),
            _ => (String::new(), INK, String::new()),
        };
        let state = col()
            .items_end()
            .min_w_0()
            .child(
                row()
                    .gap(px(8.))
                    .when(s.update_waiting(), |d| d.child(steps::small_spinner()))
                    .when(!word.is_empty(), |d| d.child(pages::line_name(word).text_color(rgb(color)))),
            )
            .when(!detail.is_empty(), |d| d.child(pages::line_detail(detail)));
        let button = match status {
            "ready" => Some(action(
                cx,
                "update-restart",
                compact_button("Restart to update", true).measure("update-restart", cx),
                State::restart_updated,
            )),
            "" | "current" => Some(action(
                cx,
                "update-check",
                face("Check for updates").measure("update-check", cx),
                State::check_updates,
            )),
            "error" => {
                Some(action(cx, "update-check", face("Try again").measure("update-check", cx), State::check_updates))
            }
            _ => None,
        };
        let head = row()
            .gap(px(16.))
            .p(px(20.))
            .child(img(self.logo.clone()).size(px(44.)).flex_none())
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .child(label("Basalt Desktop", 13., SOFT).line_height(px(20.15)))
                    .child(
                        label(env!("CARGO_PKG_VERSION"), 22., INK).font_family("BasaltSemibold").line_height(px(28.)),
                    )
                    .child(label(platform(), 13., DIM).line_height(px(20.15))),
            )
            .child(state)
            .when_some(button, Div::child);
        pages::card()
            .measure("version-card", cx)
            .child(head)
            .when(status == "downloading", |d| {
                let fraction = v["percent"].as_f64().unwrap_or_default() / 100.;
                d.child(div().px(px(20.)).pb(px(18.)).child(pages::meter(fraction, ACCENT)))
            })
            .when(status != "unpackaged", |d| {
                d.child(action(
                    cx,
                    "update-auto",
                    pages::card_foot()
                        .measure("update-auto", cx)
                        .child(pages::line_text("Auto-download", "Get new versions in the background"))
                        .child(toggle_switch(!s.manual_updates, false)),
                    State::toggle_updates,
                ))
            })
            .child(self.buddy_setting(cx))
    }
    fn zoom_card(&self, cx: &Cx) -> Div {
        let key = if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" };
        let step = |id: &'static str, title: &'static str, f: fn(&mut State)| {
            action(cx, id, face(title).w(px(32.)).px(px(0.)).justify_center().measure(id, cx), f)
        };
        pages::card().child(
            row()
                .gap(px(8.))
                .px(px(20.))
                .py(px(12.))
                .child(pages::line_text(
                    "Zoom",
                    format!("{key} with + or - on any page, {key} with 0 for the normal size"),
                ))
                .child(step("zoom-out", "-", State::zoom_out))
                .child(label(format!("{}%", self.s.shown_zoom().0), 14., INK).w(px(48.)).text_center().flex_none())
                .child(step("zoom-in", "+", State::zoom_in)),
        )
    }
    pub(super) fn storage_page(&self, cx: &Cx) -> Div {
        let s = &self.s;
        let path = models_folder(s);
        let mut body = col().flex_none().px(px(20.)).pt(px(18.)).pb(px(4.));
        let storage = s.data("/m/v1/storage");
        let disk = model_disk(s);
        if let (Some(free), Some(total)) = (disk["free_mib"].as_f64(), disk["total_mib"].as_f64())
            && total > 0.
        {
            let bytes = |n: f64| n * 1048576.;
            let used = bytes(total - free).max(0.);
            let amount = |files: &V, key: &str| {
                list(files)
                    .iter()
                    .filter(|p| drive_for(storage, text(&p["path"])) == Some(disk))
                    .map(|p| number(&p[key]))
                    .sum::<f64>()
            };
            let models = amount(&s.models["local"], "size").min(used);
            let cache = amount(&storage["conversations"], "bytes").min(used - models);
            let parts = [
                ("Models", models, ACCENT),
                ("Cache", cache, 0x92b1d7),
                ("Other", used - models - cache, 0x696c75),
                ("Free", bytes(free), 0x2d3036),
            ];
            body = body
                .child(
                    row()
                        .justify_between()
                        .child(
                            label(format!("{} free", file_size(bytes(free))), 22., INK).font_family("BasaltSemibold"),
                        )
                        .child(label(format!("of {}", file_size(bytes(total))), 13., SOFT)),
                )
                .child(
                    row().h(px(9.)).rounded(px(3.)).overflow_hidden().my(px(14.)).children(
                        parts.map(|(_, n, c)| div().h_full().bg(rgb(c)).w(relative((n / bytes(total)) as f32))),
                    ),
                )
                .child(row().gap(px(16.)).flex_wrap().mb(px(16.)).children(
                    parts.into_iter().filter(|(_, n, _)| *n > 0.).map(|(name, n, c)| {
                        row().gap(px(5.)).child(div().size(px(8.)).rounded(px(2.)).bg(rgb(c))).child(label(
                            format!("{name} {}", file_size(n)),
                            13.,
                            SOFT,
                        ))
                    }),
                ));
        }
        let folder = pages::card_foot()
            .measure("settings-folder", cx)
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .child(pages::line_name("Models folder"))
                    .child(label(path.to_owned(), 13., SOFT).line_height(px(20.15)).truncate()),
            )
            .child(action(cx, "settings-change", face("Change").measure("settings-change", cx), |s| {
                s.picker("server-folder")
            }));
        col()
            .flex_none()
            .child(pages::card().child(body).child(folder))
            .child(self.model_files(cx))
            .child(drives(s.data("/m/v1/storage"), cx))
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
                    let title = list(&s.models["catalog"]["models"])
                        .iter()
                        .find(|m| m["id"] == p["model"])
                        .and_then(|m| m["name"].as_str())
                        .or_else(|| p["name"].as_str())
                        .unwrap_or(name);
                    let detail = if title == name {
                        format!("{}{used}", cut(text(&p["dir"]), 60))
                    } else {
                        format!("{name}{used}")
                    };
                    let target = Removal::Pack(p.clone());
                    let path: SharedString = text(&p["path"]).to_owned().into();
                    line(title.to_owned(), detail)
                        .child(label(file_size(number(&p["size"])), 14., SOFT))
                        .id(("pack", i))
                        .tooltip(move |_, cx| cx.new(|_| Tip(path.clone())).into())
                        .when_else(
                            p["writable"] == true,
                            |d| {
                                d.child(action(
                                    cx,
                                    ("remove-pack", i),
                                    sidebar::icon_control("trash", 32., 32., 16., HOVER),
                                    move |s| s.ask_removal(target.clone()),
                                ))
                            },
                            |d| d.child(label("Read-only", 13., DIM)),
                        )
                }),
            ),
        )
    }
    fn server_details(&self, width: f32, cx: &Cx) -> Div {
        let s = &self.s;
        let body = col().min_w_0().child(pages::section_title("Servers").mb(px(10.)).measure("settings-servers", cx));
        let mut servers = rows();
        for (i, m) in list(&s.machines).iter().enumerate() {
            let address = match text(&m["kind"]) {
                "local" => "This PC".into(),
                "ssh" => format!("SSH · {}", text(&m["sshTarget"])),
                _ => format!("{}:{}", text(&m["host"]), m["port"]),
            };
            let server = m.clone();
            let target = Removal::Server(m.clone());
            let current = m["id"] == s.machine["id"];
            let item = row()
                .w_full()
                .gap(px(10.))
                .py(px(14.))
                .border_b_1()
                .border_color(rgba(0xffffff10))
                .child(
                    icon(if m["kind"] == "local" { "laptop" } else { "server" })
                        .size(px(16.))
                        .text_color(rgb(SOFT))
                        .flex_none(),
                )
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
                        .child(label(address, 13., SOFT).line_height(px(20.15)).truncate()),
                )
                .when_else(
                    current,
                    |d| d.child(steps::status_hexagon(GREEN)).child(label("Current", 13., GREEN)),
                    |d| d.child(action(cx, ("select-server", i), face("Switch"), move |s| s.select(server.clone()))),
                )
                .child(action(cx, ("forget", i), face("Forget"), move |s| s.ask_removal(target.clone())));
            servers = servers.child(item)
        }
        let body = body.child(servers.measure("settings-server-list", cx));
        let devices = list(s.data("/m/v1/devices"));
        let left = body
            .child(heading("Paired devices").measure("settings-devices", cx))
            .child(
                rows()
                    .when(devices.is_empty(), |d| d.child(empty(format!("No other device can reach {}.", s.name()))))
                    .children(devices.iter().enumerate().map(|(i, d)| {
                        let target = Removal::Device(d.clone());
                        line(
                            text(&d["name"]).to_owned(),
                            format!("Paired {} · seen {}", date(&d["created"]), date(&d["last_seen"])),
                        )
                        // Revoking this app's own pairing would only lock it out. Forget ends it.
                        .child(if d["id"] == s.machine["device"] {
                            label("This app", 13., SOFT).into_any_element()
                        } else {
                            action(cx, ("revoke", i), face("Revoke"), move |s| s.ask_removal(target.clone()))
                                .debug_selector(move || format!("revoke-{i}"))
                                .into_any_element()
                        })
                    })),
            )
            .child(empty("A revoked device needs a new pairing code to come back."));
        let right = col()
            .min_w_0()
            .child(pages::section_title("Connection details").mb(px(10.)))
            .child(pages::card().px(px(20.)).pt(px(16.)).pb(px(12.)).child(facts(s).measure("settings-facts", cx)))
            .child(row().mt(px(12.)).child(pages::tab_link(
                cx,
                "settings-hardware",
                "View hardware",
                ServerTab::Hardware,
            )))
            .child(heading("Client access"))
            .child(
                line(
                    "API sharing",
                    match s.sharing()["share_api"].as_bool() {
                        Some(true) => "Private network",
                        Some(false) => "This computer only",
                        None => "Checking…",
                    },
                )
                .child(pages::tab_link(cx, "manage-api", "Manage", ServerTab::Api)),
            );
        if width >= 755. {
            div().flex().gap(px(48.)).child(left.flex_1()).child(right.w(relative(0.42)))
        } else {
            col().gap(px(30.)).child(left).child(right)
        }
    }
    pub(super) fn preference_dialog(&self, mode: &str, cx: &Cx) -> Div {
        if mode == "engine-keep" {
            return DialogPrompt::new(
                "Engine versions kept",
                "Keep 0 to 50 versions besides the current one.",
                "Save",
                State::save_keep,
            )
            .child(self.field("engine-keep"))
            .saving(self.s.data("settings-busy") == true)
            .show(&self.s, cx);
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
            None => {
                return self.detail_dialog(
                    ("Selection changed".into(), dialog_summary("Refresh Settings and try again.")),
                    cx,
                );
            }
        };
        DialogPrompt::new(title, detail, yes, State::confirm_removal).destructive().show(&self.s, cx)
    }

    pub(super) fn cache_dialog(&self, mode: &str) -> DialogPrompt {
        let s = &self.s;
        if mode == "cache-limit" {
            let title = basalt_desktop::cache_settings::LIMITS
                .iter()
                .find(|(k, _)| s.data("cache-key") == *k)
                .map_or("Cache limit", |(_, t)| *t);
            DialogPrompt::new(
                title,
                "Enter MiB or 0 to turn it off. Review and save the config to apply the change.",
                "Review config",
                State::review_limit,
            )
            .child(self.field("cache-limit"))
        } else {
            let effect = if s.server["state"] == "running" { " and restarts the engine" } else { "" };
            DialogPrompt::new(
                "Clear the conversation cache?",
                format!(
                    "This clears {} from the managed cache{effect}. Chats and custom cache folders are kept.",
                    bytes(s.cache_size().max(0.))
                ),
                "Clear",
                State::confirm_clear_cache,
            )
            .destructive()
        }
    }
}
fn models_folder(s: &State) -> &str {
    let settings = s.data("/m/v1/settings");
    list(&settings["model_dirs"]).iter().find(|d| d["writable"] == true).and_then(|d| d["path"].as_str()).unwrap_or("")
}
fn drive_for<'a>(storage: &'a V, path: &str) -> Option<&'a V> {
    let drives_list = list(&storage["drives"]);

    drives_list
        .iter()
        .filter(|d| {
            let root = text(&d["mount"]);
            !root.is_empty()
                && (path == root
                    || path
                        .strip_prefix(root)
                        .is_some_and(|tail| root.ends_with(['/', '\\']) || tail.starts_with(['/', '\\'])))
        })
        .max_by_key(|d| text(&d["mount"]).len())
}
pub(super) fn model_disk(s: &State) -> &V {
    drive_for(s.data("/m/v1/storage"), models_folder(s)).unwrap_or(&s.hardware["disk"])
}
fn drives(storage: &V, cx: &Cx) -> Div {
    if list(&storage["drives"]).is_empty() {
        return div();
    }
    let size = |v: &V| file_size(number(v) * 1048576.);
    let mut entries = rows();
    for (i, drive) in list(&storage["drives"]).iter().enumerate() {
        let mut detail = format!("{} free of {}", size(&drive["free_mib"]), size(&drive["total_mib"]));
        let holds = list(&drive["holds"]).iter().map(text).collect::<Vec<_>>().join(", ");
        if !holds.is_empty() {
            detail.push_str(&format!(" · holds {holds}"));
        }
        let mount = text(&drive["mount"]).to_owned();
        let tip = SharedString::from(format!("{mount} · {detail}"));
        entries = entries.child(
            col()
                .w_full()
                .min_w_0()
                .flex_none()
                .border_b_1()
                .border_color(rgba(0xffffff10))
                .py(px(14.))
                .child(row().w_full().measure(format!("drive-name-{i}"), cx).child(ellipsized(
                    mount,
                    "Geist Mono",
                    13.,
                    INK,
                )))
                .child(
                    label(detail, 13., SOFT)
                        .w_full()
                        .whitespace_normal()
                        .line_height(px(20.15))
                        .measure(format!("drive-detail-{i}"), cx),
                )
                .id(("drive", i))
                .tooltip(move |_, cx| cx.new(|_| Tip(tip.clone())).into()),
        );
    }
    col()
        .flex_none()
        .child(heading("Drives").measure("settings-hardware", cx))
        .child(entries.measure("settings-hardware-rows", cx))
}
/// A name and its value at the two ends of a line. The whole value is in the tooltip.
fn fact(key: &'static str, value: String) -> Stateful<Div> {
    let tip = SharedString::from(value.clone());
    row()
        .py(px(6.))
        .gap(px(10.))
        .id(key)
        .tooltip(move |_, cx| cx.new(|_| Tip(tip.clone())).into())
        .child(label(key, 14., SOFT).flex_none())
        .child(label(value, 14., INK).flex_1().min_w_0().text_right().truncate())
}
fn facts(s: &State) -> Div {
    let settings = s.data("/m/v1/settings");
    let m = s.data("/m/v1/machine");
    let machine = &s.machine;
    let os = m["os_name"].as_str().filter(|v| !v.is_empty()).unwrap_or_else(|| text(&m["os"]));
    let system = [os, text(&m["arch"])].into_iter().filter(|v| !v.is_empty()).collect::<Vec<_>>().join(" · ");
    let mut body = rows().child(
        row()
            .gap(px(12.))
            .pb(px(12.))
            .mb(px(6.))
            .border_b_1()
            .border_color(rgba(0xffffff10))
            .child(icon("server").size(px(22.)).text_color(rgb(SOFT)))
            .child(
                col().min_w_0().child(pages::line_name(s.name().to_owned())).child(label(system, 13., SOFT).truncate()),
            ),
    );
    body = body.child(fact(
        "Transport",
        match text(&machine["kind"]) {
            "local" => "Local",
            "ssh" => "SSH tunnel",
            _ => "Network",
        }
        .into(),
    ));
    if settings.is_object() {
        body = body
            .child(fact("Manager port", settings["port"].to_string()))
            .child(fact("Network", if settings["lan"] == true { "Private network" } else { "Local only" }.into()));
    }
    let fingerprint = text(&machine["fingerprint"]);
    if !fingerprint.is_empty() {
        let key = fingerprint
            .chars()
            .take(16)
            .collect::<Vec<_>>()
            .chunks(4)
            .map(|c| c.iter().collect::<String>())
            .collect::<Vec<_>>()
            .join(" ");
        body = body.child(fact("Key", key));
    }
    body.children(list(&m["problems"]).iter().map(|v| label(text(v).to_owned(), 14., RED)))
}
fn support(cx: &Cx) -> Div {
    let choices = [
        ("GitHub Sponsors", "Monthly or one-time", "https://github.com/sponsors/jesdga95", "support-github"),
        ("Ko-fi", "Monthly or one-time", "https://ko-fi.com/jesdga", "support-kofi"),
        ("PayPal", "One-time", "https://paypal.me/jesdga", "support-paypal"),
    ];
    let links = row().gap(px(10.)).children(choices.into_iter().map(|(title, note, url, symbol)| {
        col()
            .flex_1()
            .px(px(14.))
            .py(px(12.))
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
                    .text_color(rgb(0x6c6f76))
                    .group_hover(symbol, |d| d.text_color(rgb(ACCENT))),
            )
            .child(pages::line_name(title))
            .child(pages::line_detail(note).text_color(rgb(DIM)))
            .on_click(move |_, _, cx| cx.open_url(url))
    }));
    let alternative = row()
        .flex_wrap()
        .gap(px(3.))
        .child(label("No money needed to help: a", 13., DIM).line_height(px(20.15)))
        .child(
            label("community benchmark run", 13., SOFT)
                .line_height(px(20.15))
                .underline()
                .id("community")
                .cursor_pointer()
                .hover(|d| d.text_color(rgb(INK)))
                .on_click(|_, _, cx| cx.open_url("https://github.com/jesdga95/basalt/blob/main/docs/community.md")),
        )
        .child(label("from your hardware helps too.", 13., DIM).line_height(px(20.15)));
    let about = "Basalt is free and open source. If you like it, you can leave a tip. It helps with tokens and hardware to test on.";
    col().flex_none().child(pages::section_title("Support Basalt").mb(px(10.))).child(
        col()
            .measure("settings-support", cx)
            .gap(px(16.))
            .child(label(about, 13., SOFT).line_height(px(20.15)))
            .child(links)
            .child(alternative),
    )
}

#[cfg(test)]
mod tests;

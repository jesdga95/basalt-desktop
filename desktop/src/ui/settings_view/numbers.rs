use super::*;
use basalt_desktop::cache_settings::LIMITS;
const KEYS: [&str; 4] = ["settings-keep", "settings-port", LIMITS[0].0, LIMITS[1].0];

pub(crate) fn is_number(key: &str) -> bool {
    KEYS.contains(&key)
}

fn folder_groups(dirs: &[V]) -> String {
    let mut groups = Vec::<(&str, usize)>::new();
    for dir in dirs {
        let path = text(&dir["path"]);
        let root = path
            .rsplit_once(['/', '\\'])
            .filter(|(_, name)| *name == "conversations")
            .and_then(|(parent, _)| parent.rsplit_once(['/', '\\']))
            .map_or(path, |(root, _)| root);
        if let Some((_, count)) = groups.iter_mut().find(|(k, _)| *k == root) {
            *count += 1;
        } else {
            groups.push((root, 1));
        }
    }
    groups
        .into_iter()
        .map(|(p, n)| {
            let mut value = cut(p, 50);
            if n > 1 {
                value.push_str(&format!(" (one folder for each of {n} models)"));
            }
            value
        })
        .collect::<Vec<_>>()
        .join("; ")
}

impl Desktop {
    pub(crate) fn sync_setting_numbers(&mut self) {
        for key in KEYS {
            if !self.s.shows_number(key)
                || self.s.data(&format!("typing-{key}")) == true
                || (key == "settings-keep" && self.s.data("settings-busy") == true)
                || (key == "settings-port" && self.s.share_saving() == Some("share_port"))
            {
                continue;
            }
            let value = self.s.setting_value(key).to_string();
            self.s.fields.insert(key, value);
        }
    }
    pub(crate) fn setting_number(&self, key: &'static str, width: f32, cx: &Cx) -> Div {
        let error = text(self.s.data(&format!("error-{key}")));
        col()
            .flex_none()
            .items_end()
            .gap(px(2.))
            .child(
                number_field(self.inputs[key].clone(), width, SELECTED)
                    .measure(key, cx)
                    .when(!error.is_empty(), |d| d.border_1().border_color(rgb(RED))),
            )
            .when(!error.is_empty(), |d| d.child(label(error.to_owned(), 13., RED)))
    }
    pub(crate) fn cache_section(&self, cx: &Cx) -> Div {
        let s = &self.s;
        let running = s.server["state"] == "running";
        let dirs = list(&s.data("/m/v1/storage")["conversations"]);
        let any = dirs.iter().any(|d| number(&d["files"]) > 0.);
        let storage = if any { format!("{} on disk", file_size(s.cache_size())) } else { "Nothing on disk".into() };
        let conv = &s.frame["conversation"];
        let usage = if !running {
            "Shows while the engine runs; it empties when the engine stops".into()
        } else if let Some(n) = conv["parked"].as_u64() {
            let mut value = format!(
                "{} in use, {n} conversation{} parked",
                file_size(number(&conv["bytes"])),
                if n == 1 { "" } else { "s" }
            );
            for (key, label) in [("evictions", "evicted"), ("refused", "refused for want of RAM")] {
                if let Some(v) = conv[key].as_u64().filter(|n| *n > 0) {
                    value.push_str(&format!(", {v} {label}"));
                }
            }
            value
        } else {
            "Nothing parked yet".into()
        };
        let mut body = rows().child(
            line("Disk usage", "Clearing the cache keeps your chats.").child(label(storage, 14., SOFT)).when(
                any || running,
                |d| {
                    d.child(action(
                        cx,
                        "settings-clear",
                        face("Clear").measure("settings-clear", cx),
                        State::ask_clear_cache,
                    ))
                },
            ),
        );
        let cfg = s.draft_cache().unwrap_or_default();
        for (i, (key, title)) in LIMITS.into_iter().enumerate() {
            let mut hint = if i == 0 {
                "Keep recent conversations in memory. Set to 0 to turn off."
            } else {
                "Keep conversations on disk. Set to 0 to turn off."
            }
            .to_owned();
            if s.cache_config().is_ok_and(|saved| number(&saved["engine"][key]) != number(&cfg["engine"][key])) {
                hint = "Save the config above to apply this change.".into();
            }
            let overrides = list(&cfg["models"])
                .iter()
                .filter(|m| !m[key].is_null())
                .map(|m| {
                    let n = number(&m[key]);
                    let value = if n > 0. { format!("{n} MiB ({})", file_size(n * 1048576.)) } else { "off".into() };
                    format!(
                        "{} sets {value}, which wins for it",
                        m["alias"].as_str().unwrap_or_else(|| text(&m["model"]))
                    )
                })
                .collect::<Vec<_>>()
                .join("; ");
            if !overrides.is_empty() {
                hint = overrides;
            }
            body = body.child(
                line(title, hint)
                    .when(i == 0, |d| d.measure("settings-ram", cx))
                    .child(self.setting_number(key, 76., cx))
                    .child(label("MiB", 13., SOFT)),
            );
        }
        body = body.child(line("In use", usage).when(dirs.is_empty(), |d| d.border_b_0()));
        if !dirs.is_empty() {
            let paths: SharedString = dirs.iter().map(|v| text(&v["path"])).collect::<Vec<_>>().join("\n").into();
            body = body.child(
                line("Folders", folder_groups(dirs))
                    .border_b_0()
                    .id("settings-folders")
                    .tooltip(move |_, cx| cx.new(|_| Tip(paths.clone())).into()),
            );
        }
        col()
            .flex_none()
            .child(heading("Conversation cache").measure("settings-cache", cx))
            .child(pages::card().px(px(20.)).child(body))
    }
}

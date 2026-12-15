//! Settings: this machine and its cards, the Manager's settings, storage and caches, and the config file
//! editor with its check, history and rollback. The config is the file the engine reads; Salty's suggested
//! changes land here as a diff to review, which is the same flow the chat offers.

use gpui::prelude::*;
use gpui::{div, px, Context, IntoElement, ParentElement, Styled, Window};
use serde_json::{json, Value};

use crate::app::{BasaltApp, Pending};
use crate::theme;
use crate::views::{btn, fmt_bytes, heading, kv_row, note, quiet_btn, short_json};

fn section(text: &str) -> impl IntoElement {
    div().text_size(px(16.0)).pt(px(10.0)).child(text.to_string())
}

fn hardware_rows(hw: &Value) -> Vec<(&'static str, String)> {
    let mut rows = Vec::new();
    if let Some(gpus) = hw["gpus"].as_array() {
        for (i, g) in gpus.iter().enumerate() {
            let name = g["name"].as_str().unwrap_or("GPU");
            let vram = g["vram_mib"].as_u64().unwrap_or(0);
            let used = g["used_mib"].as_u64().unwrap_or(0);
            let util = g["util"].as_f64().unwrap_or(0.0);
            rows.push((
                Box::leak(format!("GPU {i}").into_boxed_str()) as &'static str,
                format!("{name} · {} of {} MiB · {util:.0}%", used, vram),
            ));
        }
    }
    if hw.get("cpu_load").is_some() {
        rows.push(("CPU", format!("{:.0}% load", hw["cpu_load"].as_f64().unwrap_or(0.0))));
    }
    if hw.get("ram_used_mib").is_some() {
        rows.push((
            "RAM",
            format!(
                "{} of {} MiB used",
                hw["ram_used_mib"].as_u64().unwrap_or(0),
                hw["ram_total_mib"].as_u64().unwrap_or(0)
            ),
        ));
    }
    rows
}

pub fn render(app: &mut BasaltApp, _window: &mut Window, cx: &mut Context<BasaltApp>) -> impl IntoElement {
    let mut col = crate::views::page_scroll("page-settings").child(heading("Settings"));

    // Machine and hardware.
    if let Some(machine) = app.page_data.get("machine").cloned() {
        col = col.child(section("Machine"));
        for key in ["os", "arch", "cpu", "cores", "ram_mib", "driver", "cuda"] {
            if machine.get(key).is_some_and(|v| !v.is_null()) {
                col = col.child(kv_row(key, &machine[key]));
            }
        }
        if let Some(gpus) = machine["gpus"].as_array() {
            for (i, g) in gpus.iter().enumerate() {
                let name = g["name"].as_str().unwrap_or("GPU");
                let vram = g["vram_mib"].as_u64().unwrap_or(0);
                let used = g["used_mib"].as_u64().unwrap_or(0);
                col = col.child(kv_row(&format!("GPU {i}"), &json!(format!("{name} · {used} of {vram} MiB"))));
            }
        }
        if let Some(blockers) = machine["blockers"].as_array() {
            for b in blockers {
                if let Some(text) = b.as_str() {
                    col = col.child(div().text_color(theme::DEL).text_size(px(13.0)).child(text.to_string()));
                }
            }
        }
    }
    if let Some(hw) = app.page_data.get("hardware").cloned() {
        col = col.child(section("Live hardware"));
        for (label, value) in hardware_rows(&hw) {
            col = col.child(
                div()
                    .flex()
                    .gap_3()
                    .py(px(3.0))
                    .child(
                        div()
                            .w(px(180.0))
                            .flex_none()
                            .text_color(theme::FG3)
                            .text_size(px(13.0))
                            .child(label.to_string()),
                    )
                    .child(div().flex_1().min_w(px(0.0)).text_size(px(13.0)).child(value)),
            );
        }
        if let Some(problems) = hw["problems"].as_array() {
            for p in problems {
                col = col.child(div().text_color(theme::WARN).text_size(px(13.0)).child(short_json(p)));
            }
        }
    }

    // Manager settings: models folder (read-only extras) and engine versions kept.
    if let Some(settings) = app.page_data.get("settings").cloned() {
        col = col.child(section("Manager"));
        for (label, key) in [("Models folder", "model_dir"), ("Engine versions kept", "engine_keep")] {
            if settings.get(key).is_some_and(|v| !v.is_null()) {
                col = col.child(kv_row(label, &settings[key]));
            }
        }
        col = col.child(note("Change these in the Manager's settings file or with Salty; the models folder and version count are set per machine."));
    }

    // Storage and caches.
    if let Some(storage) = app.page_data.get("storage").cloned() {
        col = col.child(section("Storage"));
        if let Some(convs) = storage["conversations"].as_array() {
            for c in convs {
                let path = c["path"].as_str().unwrap_or_default();
                let bytes = c["bytes"].as_u64().unwrap_or(0);
                let files = c["files"].as_u64().unwrap_or(0);
                col = col.child(kv_row(&format!("Conversations · {files} files"), &json!(fmt_bytes(bytes))));
                let _ = path;
            }
        }
        if let Some(drives) = storage["drives"].as_array() {
            for d in drives {
                let mount = d["mount"].as_str().unwrap_or_default();
                let total = d["total_mib"].as_u64().unwrap_or(0);
                let free = d["free_mib"].as_u64().unwrap_or(0);
                col = col.child(kv_row(
                    mount,
                    &json!(format!("{} free of {}", fmt_bytes(free * 1024 * 1024), fmt_bytes(total * 1024 * 1024))),
                ));
            }
        }
        col = col.child(div().flex().gap_2().child(quiet_btn("clear-convs", "Clear conversation cache").on_click(
            cx.listener(|this, _ev, _w, _cx| {
                this.manager_request(Pending::Manager("storage".into()), "POST", "/m/v1/storage/clear", None);
                this.toast("Clearing the conversation cache (the engine must be stopped).", true);
            }),
        )));
    }

    // Config file.
    col = col.child(section("Configuration"));
    if let Some(config) = app.page_data.get("config").cloned() {
        if let Some(path) = config["path"].as_str() {
            col = col.child(
                div().text_size(px(13.0)).text_color(theme::FG3).font_family(theme::MONO).child(path.to_string()),
            );
        }
        if let Some(problems) = config["problems"].as_array() {
            for p in problems {
                col = col.child(div().text_color(theme::DEL).text_size(px(13.0)).child(short_json(p)));
            }
        }
        if config["valid"].as_bool() == Some(false) {
            col = col
                .child(div().text_color(theme::DEL).text_size(px(13.0)).child("The current file does not validate."));
        }
    }
    col = col.child(div().rounded_lg().bg(theme::CARD).px(px(12.0)).py(px(10.0)).child(app.config_editor.clone()));
    let mut cfg_actions = div().flex().flex_wrap().gap_2();
    cfg_actions = cfg_actions.child(btn("config-check", "Check").on_click(cx.listener(|this, _ev, _w, cx| {
        let text = this.config_editor.read(cx).content().to_string();
        this.manager_request(
            Pending::Manager("configcheck".into()),
            "POST",
            "/m/v1/config/check",
            Some(json!({"text": text})),
        );
    })));
    cfg_actions = cfg_actions.child(btn("config-save", "Save").on_click(cx.listener(|this, _ev, _w, cx| {
        let text = this.config_editor.read(cx).content().to_string();
        this.manager_request(Pending::Manager("config".into()), "PUT", "/m/v1/config", Some(json!({"text": text})));
        this.toast("Saved. Starting the engine picks the new config up.", true);
    })));
    col = col.child(cfg_actions);
    if let Some(check) = app.page_data.get("configcheck").cloned() {
        if check["valid"].as_bool() == Some(false) {
            col = col.child(div().text_color(theme::DEL).text_size(px(13.0)).child("This text does not validate."));
            if let Some(problems) = check["problems"].as_array() {
                for p in problems {
                    col = col.child(div().text_color(theme::FG2).text_size(px(13.0)).child(short_json(p)));
                }
            }
        } else if check["valid"].as_bool() == Some(true) {
            col = col.child(div().text_color(theme::ADD).text_size(px(13.0)).child("This text is valid."));
        }
        if let Some(diff) = check["diff"].as_str() {
            if !diff.trim().is_empty() {
                col = col.child(crate::views::diff_view(diff));
            }
        }
    }

    // History and rollback.
    col = col.child(section("Earlier saves"));
    let confirm_key = "rollback".to_string();
    let _ = confirm_key;
    col = col.child(quiet_btn("config-history", "Read history").on_click(cx.listener(|this, _ev, _w, _cx| {
        this.manager_request(Pending::Manager("history".into()), "GET", "/m/v1/config/history", None);
    })));
    if let Some(hist) = app.page_data.get("history").cloned() {
        let rows = hist.as_array().cloned().unwrap_or_default();
        if rows.is_empty() {
            col = col.child(note("No earlier saves yet."));
        }
        for h in &rows {
            let id = h["id"].as_str().unwrap_or_default().to_string();
            let when = h["time"].as_f64().unwrap_or(0.0);
            let size = h["size"].as_u64().unwrap_or(0);
            let key = format!("rollback:{id}");
            let confirming = app.confirm.as_deref() == Some(key.as_str());
            let id2 = id.clone();
            col = col.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded_lg()
                    .bg(theme::CARD)
                    .px(px(12.0))
                    .py(px(9.0))
                    .child(div().flex_1().child(format!("{} · {}", crate::views::fmt_ms(when), fmt_bytes(size))))
                    .child(quiet_btn("rollback", if confirming { "Roll back really" } else { "Roll back" }).on_click(
                        cx.listener(move |this, _ev, _w, cx| {
                            if this.confirm.as_deref() == Some(key.as_str()) {
                                this.confirm = None;
                                this.manager_request(
                                    Pending::Manager("config".into()),
                                    "POST",
                                    "/m/v1/config/rollback",
                                    Some(json!({"id": id2})),
                                );
                                this.toast("Rolled back; the current file stays in history.", true);
                            } else {
                                this.confirm = Some(key.clone());
                                cx.notify();
                            }
                        }),
                    )),
            );
        }
    }
    col
}

//! Engine: the server's state and controls, speeds, the doctor's checks, recent log lines, and the engine
//! versions to switch between (a switch checks the config first and rolls back by itself if the new version
//! does not report healthy). Doctor, versions and the log match the Electron page; live request telemetry
//! (slots, tiers, benchmarks) is not ported yet.

use gpui::prelude::*;
use gpui::{div, px, Context, InteractiveElement, IntoElement, ParentElement, Styled, Window};
use serde_json::json;

use crate::app::{BasaltApp, Pending};
use crate::theme;
use crate::views::{btn, heading, kv_row, note, quiet_btn};

pub fn section_title(text: &str) -> impl IntoElement {
    div().text_size(px(16.0)).pt(px(10.0)).child(text.to_string())
}

pub fn render(app: &mut BasaltApp, _window: &mut Window, cx: &mut Context<BasaltApp>) -> impl IntoElement {
    let mut col = crate::views::page_scroll("page-engine").child(heading("Engine"));

    // Server state and controls.
    let server = app.page_data.get("server").cloned();
    col = col.child(section_title("Server"));
    match &server {
        Some(s) => {
            let state = s["state"].as_str().unwrap_or("stopped");
            col = col.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().size(px(9.0)).rounded_full().bg(if state == "running" {
                        theme::ADD
                    } else if state == "starting" {
                        theme::WARN
                    } else {
                        theme::ICON
                    }))
                    .child(div().child(state.to_string())),
            );
            for (label, key) in
                [("Engine", "engine"), ("Port", "port"), ("PID", "pid"), ("Health", "health"), ("Error", "error")]
            {
                if s.get(key).is_some_and(|v| !v.is_null()) {
                    col = col.child(kv_row(label, &s[key]));
                }
            }
            let mut ops = div().flex().flex_wrap().gap_2();
            let loaded_now = app.loaded_model();
            let asleep_now = app.frame.as_ref().and_then(|f| f["models"].as_array()).is_some_and(|ms| {
                ms.iter().any(|m| m["id"].as_str() == Some(loaded_now.as_str()) && m["asleep"].as_bool() == Some(true))
            });
            if state == "running" || state == "starting" {
                ops = ops.child(btn("srv-stop", "Stop").on_click(cx.listener(|this, _ev, _w, _cx| {
                    this.manager_request(Pending::Manager("server".into()), "POST", "/m/v1/server/stop", None);
                })));
                if !loaded_now.is_empty() && asleep_now {
                    let model = loaded_now.clone();
                    ops = ops.child(quiet_btn("srv-wake", "Wake").on_click(cx.listener(move |this, _ev, _w, _cx| {
                        this.manager_request(
                            Pending::Manager("server".into()),
                            "POST",
                            "/m/v1/server/wake",
                            Some(json!({"model": model})),
                        );
                    })));
                } else if !loaded_now.is_empty() {
                    let model_sleep = loaded_now.clone();
                    ops =
                        ops.child(quiet_btn("srv-sleep", "Sleep").on_click(cx.listener(move |this, _ev, _w, _cx| {
                            this.manager_request(
                                Pending::Manager("server".into()),
                                "POST",
                                "/m/v1/server/sleep",
                                Some(json!({"model": model_sleep})),
                            );
                        })));
                    let model_unload = loaded_now.clone();
                    ops = ops.child(quiet_btn("srv-unload", "Unload").on_click(cx.listener(
                        move |this, _ev, _w, _cx| {
                            this.manager_request(
                                Pending::Manager("server".into()),
                                "POST",
                                "/m/v1/server/unload",
                                Some(json!({"model": model_unload})),
                            );
                        },
                    )));
                } else if state == "running" {
                    ops = ops.child(quiet_btn("srv-load", "Load the configured model").on_click(cx.listener(
                        |this, _ev, _w, _cx| {
                            this.manager_request(
                                Pending::Manager("server".into()),
                                "POST",
                                "/m/v1/server/load",
                                Some(json!({})),
                            );
                        },
                    )));
                }
            } else {
                ops = ops.child(btn("srv-start", "Start").on_click(cx.listener(|this, _ev, _w, _cx| {
                    this.manager_request(Pending::Manager("server".into()), "POST", "/m/v1/server/start", None);
                })));
            }
            col = col.child(ops);
        }
        None => {
            col = col.child(note("Reading the server…"));
        }
    }

    // Live telemetry from the engine's state frame.
    col = col.child(telemetry(app));

    // Speeds.
    if let Some(speeds) = app.page_data.get("speeds").cloned() {
        let rows = speeds["speeds"].as_array().cloned().or_else(|| speeds.as_array().cloned()).unwrap_or_default();
        if !rows.is_empty() {
            col = col.child(section_title("Speeds"));
            for r in &rows {
                let model = r["model"].as_str().unwrap_or_default();
                let quant = r["quant"].as_str().unwrap_or_default();
                let tps = r["tps"].as_f64().unwrap_or(0.0);
                let runs = r["runs"].as_u64().unwrap_or(0);
                col = col.child(
                    div()
                        .flex()
                        .gap_2()
                        .text_size(px(13.0))
                        .child(div().flex_1().child(format!("{model} {quant}")))
                        .child(div().text_color(theme::FG3).child(format!("{tps:.0} tok/s · {runs} runs"))),
                );
            }
        }
    }

    // Doctor.
    if let Some(doctor) = app.page_data.get("doctor").cloned() {
        col = col.child(section_title("Doctor"));
        if let Some(lines) = doctor["lines"].as_array() {
            for l in lines {
                let level = l["level"].as_str().unwrap_or("ok");
                let color = match level {
                    "ok" => theme::ADD,
                    "warn" => theme::WARN,
                    "error" | "fail" => theme::DEL,
                    _ => theme::FG3,
                };
                let what = l["what"].as_str().unwrap_or_default().to_string();
                let fix = l["fix"].as_str().unwrap_or_default().to_string();
                col = col.child(
                    div()
                        .flex()
                        .gap_2()
                        .items_start()
                        .child(div().size(px(8.0)).rounded_full().bg(color).mt(px(5.0)).flex_none())
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .flex()
                                .flex_col()
                                .child(div().text_size(px(14.0)).child(what))
                                .when(!fix.is_empty(), |d| {
                                    d.child(div().text_size(px(13.0)).text_color(theme::FG3).child(fix))
                                }),
                        ),
                );
            }
        }
    }

    // Versions.
    col = col.child(section_title("Versions"));
    let engine = app.page_data.get("engine").cloned();
    let releases = app.page_data.get("releases").cloned();
    let installed: Vec<String> = engine
        .as_ref()
        .and_then(|e| e["installed"].as_array())
        .map(|a| a.iter().filter_map(|i| i["tag"].as_str().map(str::to_string)).collect())
        .unwrap_or_default();
    let active = engine.as_ref().and_then(|e| e["active"].as_str()).unwrap_or_default().to_string();
    let previous = engine.as_ref().and_then(|e| e["previous"].as_str()).unwrap_or_default().to_string();
    let switching = engine.as_ref().and_then(|e| e["switching"].as_bool()).unwrap_or(false);
    let mut tags: Vec<String> = Vec::new();
    if let Some(rels) = releases.as_ref().and_then(|r| r.as_array()) {
        for r in rels {
            if let Some(tag) = r["tag"].as_str() {
                tags.push(tag.to_string());
            }
        }
    }
    for t in &installed {
        if !tags.contains(t) {
            tags.push(t.clone());
        }
    }
    if tags.is_empty() {
        col = col.child(note("Reading the installed engines…"));
    }
    for tag in &tags {
        let is_active = tag == &active;
        let is_prev = tag == &previous;
        let is_installed = installed.contains(tag);
        let tag_switch = tag.clone();
        let confirm_key = format!("switch:{tag}");
        let confirming = app.confirm.as_deref() == Some(confirm_key.as_str());
        let mut row = div()
            .flex()
            .items_center()
            .gap_2()
            .rounded_lg()
            .bg(if is_active { theme::CARD2 } else { theme::CARD })
            .px(px(14.0))
            .py(px(10.0))
            .child(div().flex_1().child(format!(
                "{tag}{}",
                if is_active {
                    " · active"
                } else if is_prev {
                    " · previous"
                } else if !is_installed {
                    " · not installed"
                } else {
                    ""
                }
            )));
        if !is_active && !switching {
            row = row.child(
                btn("switch-engine", if confirming { "Switch anyway" } else { "Switch" }).on_click(cx.listener(move |this, _ev, _w, cx| {
                    if this.confirm.as_deref() == Some(confirm_key.as_str()) {
                        this.confirm = None;
                        this.manager_request(Pending::Manager("engine".into()), "POST", "/m/v1/engine/switch", Some(json!({"tag": tag_switch})));
                        this.toast("Switching engines; it rolls back by itself if the new one is not healthy.", true);
                    } else {
                        this.confirm = Some(confirm_key.clone());
                        this.toast("A switch downloads if needed, checks the config, restarts the engine, and rolls back on failure. Press Switch again to confirm.", false);
                        cx.notify();
                    }
                })),
            );
        }
        if is_installed && !is_active {
            row = row.child(quiet_btn("install-engine", "Install").on_click(cx.listener({
                let tag2 = tag.clone();
                move |this, _ev, _w, _cx| {
                    this.manager_request(
                        Pending::Manager("engine".into()),
                        "POST",
                        "/m/v1/engine/install",
                        Some(json!({"tag": tag2})),
                    );
                }
            })));
        }
        col = col.child(row);
    }
    if !previous.is_empty() && previous != active {
        col = col.child(quiet_btn("switch-previous", format!("Switch back to {previous}")).on_click(cx.listener(
            |this, _ev, _w, _cx| {
                this.manager_request(Pending::Manager("engine".into()), "POST", "/m/v1/engine/previous", None);
            },
        )));
    }

    // Log tail.
    if let Some(logs) = app.page_data.get("logs").cloned() {
        col = col.child(section_title("Log"));
        let lines = logs["lines"].as_array().cloned().or_else(|| logs.as_array().cloned()).unwrap_or_default();
        let mut tail = String::new();
        for l in lines.iter().rev().take(40).rev() {
            let text = l["text"].as_str().unwrap_or_default();
            tail.push_str(text);
            tail.push('\n');
        }
        col = col.child(
            div()
                .id("engine-log")
                .max_h(px(320.0))
                .overflow_y_scroll()
                .rounded_lg()
                .bg(theme::TERM)
                .px(px(12.0))
                .py(px(10.0))
                .font_family(theme::MONO)
                .text_size(px(12.0))
                .text_color(theme::FG2)
                .whitespace_normal()
                .child(if tail.trim().is_empty() { "No log lines yet.".to_string() } else { tail }),
        );
    }
    col
}

fn pos(v: &serde_json::Value) -> bool {
    v.as_f64().is_some_and(|n| n > 0.0)
}

fn short_num(n: f64) -> String {
    if n >= 1000.0 {
        format!("{:.1}k", n / 1000.0)
    } else if n.fract() == 0.0 {
        format!("{}", n as i64)
    } else {
        format!("{n:.1}")
    }
}

fn fmt_int(n: f64) -> String {
    if n >= 1000.0 {
        let s = format!("{:.1}", n / 1000.0);
        format!("{}k", s.trim_end_matches(".0"))
    } else {
        format!("{}", n.round() as i64)
    }
}

fn gib(bytes: f64) -> String {
    format!("{:.1}", bytes / 1024f64.powi(3))
}

/// The last requests' speeds, oldest first, for the sparklines (series.ts `requestSeries`).
fn request_series(reqs: &[serde_json::Value]) -> (Vec<f64>, Vec<f64>) {
    let mut dec = Vec::new();
    let mut pre = Vec::new();
    for r in reqs.iter().take(20).rev() {
        if pos(&r["decode_tok_s"]) {
            dec.push(r["decode_tok_s"].as_f64().unwrap_or(0.0));
        }
        let prompt = r["prompt_tokens"].as_f64().unwrap_or(0.0);
        let reused = r["reused"].as_f64().unwrap_or(0.0);
        if pos(&r["prompt_ms"]) && prompt - reused > 0.0 {
            pre.push((prompt - reused) / (r["prompt_ms"].as_f64().unwrap_or(0.0) / 1000.0));
        }
    }
    (dec, pre)
}

fn spark_bars(values: &[f64]) -> impl IntoElement {
    let mut row = div().flex().flex_row().items_end().gap_1().h(px(24.0)).w_full();
    if values.len() < 2 {
        return row;
    }
    let hi = values.iter().copied().fold(0.0f64, f64::max);
    let lo = values.iter().copied().fold(f64::INFINITY, f64::min);
    if hi <= 0.0 {
        return row;
    }
    for v in values.iter().take(20) {
        let frac = if hi == lo { 0.5 } else { (v - lo) / (hi - lo) };
        let h = 3.0 + frac.clamp(0.0, 1.0) * 21.0;
        row = row.child(div().w(px(3.0)).h(px(h as f32)).bg(theme::ACCENT).rounded_sm().flex_none());
    }
    row
}

fn stat_card(label: &str, value: String, unit: &str, sub: String, foot: gpui::AnyElement) -> impl IntoElement {
    let mut col = div()
        .flex_1()
        .min_w(px(0.0))
        .rounded_lg()
        .bg(theme::CARD)
        .px(px(14.0))
        .py(px(12.0))
        .flex()
        .flex_col()
        .gap_1()
        .child(div().text_size(px(13.0)).text_color(theme::FG3).child(label.to_string()));
    if !value.is_empty() {
        col = col.child(
            div()
                .flex()
                .items_baseline()
                .gap_1()
                .child(div().text_size(px(26.0)).child(value))
                .child(div().text_size(px(13.0)).text_color(theme::FG3).child(unit.to_string())),
        );
    }
    if !sub.is_empty() {
        col = col.child(div().text_size(px(12.0)).text_color(theme::FG3).child(sub));
    }
    col.child(foot)
}

fn share_bar(share: f64) -> impl IntoElement {
    div()
        .w_full()
        .h(px(6.0))
        .rounded_full()
        .bg(theme::HOVER)
        .child(div().h_full().w(gpui::relative(share.clamp(0.0, 1.0) as f32)).rounded_full().bg(theme::ACCENT))
}

/// Where the experts sit (tiers.ts `tiers`): the share in VRAM and where the rest went.
fn tiers_of(f: &serde_json::Value) -> Option<(f64, Option<f64>, f64, Option<f64>)> {
    if f["experts_map"]["kind"].as_str() == Some("weights") {
        return None;
    }
    let eng = &f["engine"];
    let r = f["requests"].as_array().and_then(|a| a.first()).cloned().unwrap_or(serde_json::Value::Null);
    let spill = eng["spill"].as_bool().unwrap_or(false);
    let slots = eng["expert_slots"].as_f64().unwrap_or(0.0);
    let total = eng["expert_total"].as_f64().unwrap_or(0.0);
    let resident = !spill && slots > 0.0 && total > 0.0 && slots >= total;
    let peer = r["pcie_share"].as_f64().filter(|n| *n > 0.0);
    let hit = if resident { Some(1.0) } else { r["hit_rate"].as_f64().filter(|n| *n > 0.0) }?;
    let ssd = if spill { r["ssd_share"].as_f64().filter(|n| *n > 0.0).unwrap_or(0.0) } else { 0.0 };
    let vram = hit * (1.0 - peer.unwrap_or(0.0)) * 100.0;
    let cpu = ((1.0 - hit) * (1.0 - peer.unwrap_or(0.0)) - ssd).max(0.0) * 100.0;
    Some((vram, peer.map(|p| p * 100.0), cpu, if spill { Some(ssd * 100.0) } else { None }))
}

fn telemetry(app: &BasaltApp) -> impl IntoElement {
    let mut col = div().flex().flex_col().gap_3();
    let Some(f) = app.frame.clone() else {
        return col.child(note("The numbers appear when the engine is running."));
    };
    let live = f["live"].clone();
    let eng = f["engine"].clone();
    let best = f["best"].clone();
    let reqs: Vec<serde_json::Value> = f["requests"].as_array().cloned().unwrap_or_default();
    let r0 = reqs.first().cloned().unwrap_or(serde_json::Value::Null);
    let dec = if pos(&live["tok_s"]) {
        live["tok_s"].as_f64().unwrap_or(0.0)
    } else if pos(&r0["decode_tok_s"]) {
        r0["decode_tok_s"].as_f64().unwrap_or(0.0)
    } else {
        0.0
    };
    let dec_sub = [
        if pos(&live["tok_s"]) { "Writing now".to_string() } else { "Last reply".to_string() },
        if pos(&best["decode"]["tok_s"]) {
            format!("best {}", short_num(best["decode"]["tok_s"].as_f64().unwrap_or(0.0)))
        } else {
            String::new()
        },
    ]
    .into_iter()
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join(" · ");
    let real = reqs.iter().find(|x| {
        let pm = x["prompt_ms"].as_f64().unwrap_or(0.0);
        let pt = x["prompt_tokens"].as_f64().unwrap_or(0.0);
        let reused = x["reused"].as_f64().unwrap_or(0.0);
        pm > 0.0 && pt - reused >= 512.0
    });
    let pre = if pos(&live["prefill_tok_s_mean"]) && live["state"].as_str() == Some("reading") {
        live["prefill_tok_s_mean"].as_f64().unwrap_or(0.0)
    } else if let Some(real) = real {
        let pt = real["prompt_tokens"].as_f64().unwrap_or(0.0);
        let reused = real["reused"].as_f64().unwrap_or(0.0);
        (pt - reused) / (real["prompt_ms"].as_f64().unwrap_or(1.0) / 1000.0)
    } else {
        0.0
    };
    let pre_sub = if let Some(real) = real {
        format!("Last long prompt, {} tokens", fmt_int(real["prompt_tokens"].as_f64().unwrap_or(0.0)))
    } else if pos(&r0["prompt_tokens"]) {
        format!("Last prompt, {} tokens", fmt_int(r0["prompt_tokens"].as_f64().unwrap_or(0.0)))
    } else {
        String::new()
    };
    let (dec_series, pre_series) = request_series(&reqs);
    let t = tiers_of(&f);
    let weights_kind = f["experts_map"]["kind"].as_str() == Some("weights");
    let third: gpui::AnyElement = match (weights_kind, t) {
        (true, _) | (false, None) => {
            let gpu = if pos(&eng["gpu_weight_bytes"]) { eng["gpu_weight_bytes"].as_f64().unwrap_or(0.0) } else { 0.0 };
            let host =
                if pos(&eng["host_weight_bytes"]) { eng["host_weight_bytes"].as_f64().unwrap_or(0.0) } else { 0.0 };
            let sub = if host > 0.0 {
                format!("{} GiB in RAM", gib(host))
            } else if gpu > 0.0 {
                "None in RAM".into()
            } else {
                "Not reported yet".into()
            };
            stat_card(
                "Weights in VRAM",
                if gpu > 0.0 { gib(gpu) } else { String::new() },
                "GiB",
                sub,
                if gpu + host > 0.0 {
                    share_bar(gpu / (gpu + host)).into_any_element()
                } else {
                    div().into_any_element()
                },
            )
            .into_any_element()
        }
        (false, Some((vram, peer, cpu, ssd))) => {
            let rest = [
                peer.map(|p| format!("{p:.1}% on the second card")).unwrap_or_default(),
                if cpu > 0.0 { format!("{cpu:.1}% in RAM") } else { String::new() },
                ssd.map(|s| format!("{s:.1}% on disk")).unwrap_or_default(),
            ]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
            stat_card(
                "Experts in VRAM",
                format!("{vram:.1}"),
                "%",
                if rest.is_empty() { "None in RAM".into() } else { rest },
                share_bar(vram / 100.0).into_any_element(),
            )
            .into_any_element()
        }
    };
    col = col.child(
        div()
            .flex()
            .flex_row()
            .gap_3()
            .child(stat_card(
                "Writing",
                if dec > 0.0 { short_num(dec) } else { String::new() },
                "tok/s",
                if dec > 0.0 { dec_sub } else { "No reply yet".into() },
                spark_bars(&dec_series).into_any_element(),
            ))
            .child(stat_card(
                "Reading",
                if pre > 0.0 { short_num(pre) } else { String::new() },
                "tok/s",
                if pre > 0.0 { pre_sub } else { "No prompt yet".into() },
                spark_bars(&pre_series).into_any_element(),
            ))
            .child(third),
    );

    // Recent requests.
    col = col.child(section_title("Recent requests"));
    if reqs.is_empty() {
        col = col.child(note("No request yet. Send one from a chat."));
    } else {
        for r in reqs.iter().take(8) {
            let time = r["time"].as_f64().unwrap_or(0.0);
            let hhmm = if time > 0.0 {
                let secs = time % 86400.0;
                // the box's clock, as the dashboard shows it (local time is close enough for a row label)
                format!("{:02}:{:02}", (secs / 3600.0) as i64, ((secs % 3600.0) / 60.0) as i64)
            } else {
                String::new()
            };
            let kind = r["path"]
                .as_str()
                .unwrap_or_default()
                .trim_start_matches("/v1/")
                .replace("chat/completions", "Chat")
                .replace("completions", "Completion");
            let pin = r["prompt_tokens"].as_f64().unwrap_or(0.0);
            let pout = r["output_tokens"].as_f64().unwrap_or(0.0);
            let cells = [
                hhmm,
                kind,
                if pin > 0.0 { format!("{} in", fmt_int(pin)) } else { String::new() },
                if pout > 0.0 { format!("{} out", fmt_int(pout)) } else { String::new() },
                if pos(&r["decode_tok_s"]) {
                    format!("{} tok/s", r["decode_tok_s"].as_f64().unwrap_or(0.0).round() as i64)
                } else {
                    String::new()
                },
                {
                    let reused = r["reused"].as_f64().unwrap_or(0.0);
                    if pin > 0.0 && reused > 0.0 {
                        format!("{}% cached", (reused / pin * 100.0).round() as i64)
                    } else {
                        String::new()
                    }
                },
                {
                    let offered = r["drafts_offered"].as_f64().unwrap_or(0.0);
                    let accepted = r["drafts_accepted"].as_f64().unwrap_or(0.0);
                    if offered > 0.0 {
                        format!("{}% drafts kept", (accepted / offered * 100.0).round() as i64)
                    } else {
                        String::new()
                    }
                },
            ];
            let mut row = div().flex().gap_3().text_size(px(13.0)).text_color(theme::FG2).py(px(2.0));
            for c in cells.iter().filter(|c| !c.is_empty()) {
                row = row.child(div().child(c.clone()));
            }
            col = col.child(row);
        }
    }

    // Slots.
    let slots: Vec<serde_json::Value> = f["slots"].as_array().cloned().unwrap_or_default();
    if !slots.is_empty() {
        col = col.child(section_title("Slots"));
        for (i, x) in slots.iter().enumerate() {
            let n = x["id"].as_u64().map(|id| id + 1).unwrap_or(i as u64 + 1);
            let busy = x["is_processing"].as_bool() == Some(true) || (x["state"].as_str().is_some_and(|s| s != "idle"));
            let mut row = div()
                .flex()
                .items_baseline()
                .gap_2()
                .text_size(px(13.0))
                .py(px(2.0))
                .child(div().child(format!("Slot {n}")));
            if !busy {
                row = row.child(div().text_color(theme::FG3).child("· Idle"));
            } else {
                let doing = if x["state"].as_str() == Some("prefill") { "Reading" } else { "Writing" };
                let who = if app.chat.streaming { app.chat.title.clone() } else { String::new() };
                let tokens = x["ctx_used"]
                    .as_f64()
                    .filter(|v| *v > 0.0)
                    .map(|v| format!("{} tokens", fmt_int(v)))
                    .unwrap_or_default();
                let speed =
                    x["tok_s"].as_f64().filter(|v| *v > 0.0).map(|v| format!("{v:.0} tok/s")).unwrap_or_default();
                let mut parts = String::new();
                parts.push_str(doing);
                if !who.is_empty() {
                    parts.push_str(&format!(" · {who}"));
                }
                row = row.child(div().text_color(theme::FG2).child(parts)).child(
                    div()
                        .text_color(theme::FG3)
                        .child([tokens, speed].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")),
                );
            }
            col = col.child(row);
        }
    }
    col
}

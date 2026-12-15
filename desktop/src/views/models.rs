//! Models: every pack in the catalog against this machine, with the ones here first. Get downloads through
//! the Manager (hash-checked, resumable; progress rides the stream). Use writes the pack's config entry in
//! Settings for review. Each plannable row carries its fit: the engine's own plan of the start (verdict,
//! the split of the cards, the longest context per KV format), asked in the background when the page loads.
//! The loaded model has the benchmark: the dashboard's four fixtures against it, figures drawn as rows.

use gpui::prelude::*;
use gpui::{div, px, Context, InteractiveElement, IntoElement, ParentElement, Styled, Window};
use serde_json::{json, Value};

use crate::app::{BasaltApp, Page, Pending};
use crate::entry;
use crate::theme;
use crate::views::bench::BENCH_ORDER;
use crate::views::{btn, fmt_bytes, heading, note, quiet_btn};

const MEASURING: &str = "Measuring on your hardware";

fn gbs(bytes: f64) -> String {
    let g = bytes / 1024f64.powi(3);
    if g < 10.0 {
        format!("{g:.1} GB")
    } else {
        format!("{} GB", g.round() as i64)
    }
}

fn ctx_word(n: f64) -> String {
    if n >= 1048576.0 {
        format!("{:.1}M", ((n / 1048576.0) * 10.0).round() / 10.0)
    } else {
        format!("{}K", (n / 1024.0).round() as i64)
    }
}

fn short_card(name: &str) -> String {
    name.strip_prefix("NVIDIA ").unwrap_or(name).strip_prefix("GeForce ").unwrap_or(name).trim().to_string()
}

fn card_name(a: &Value, c: &Value) -> String {
    let visible = c["visible"].as_u64().unwrap_or(0);
    if let Some(cards) = a["cards"].as_array() {
        if let Some(p) = cards.iter().find(|x| x["visible"].as_u64() == Some(visible)).or(cards.get(visible as usize)) {
            if let Some(name) = p["name"].as_str() {
                if !name.is_empty() {
                    return short_card(name);
                }
            }
        }
    }
    format!("GPU {}", c["device"].as_u64().unwrap_or(visible))
}

/// (dot colour, row words, title) for a fit answer, as fit.ts `rowFit` reckons them.
fn row_fit(a: Option<&Value>) -> (gpui::Rgba, String, String) {
    let Some(a) = a else {
        return (theme::WARN, "Measuring…".into(), MEASURING.into());
    };
    if a.get("update").and_then(|u| u.as_str()).is_some_and(|u| !u.is_empty()) {
        return (
            theme::FG3,
            a["update"].as_str().unwrap_or_default().into(),
            a["update"].as_str().unwrap_or_default().into(),
        );
    }
    let Some(m) = a.get("memory").filter(|m| !m.is_null()) else {
        let detail = a["error"].as_str().filter(|s| !s.is_empty()).or_else(|| a["reason"].as_str()).unwrap_or_default();
        let title = if detail.is_empty() { "No fit preview".into() } else { format!("No fit preview: {detail}") };
        return (theme::FG3, "No fit preview".into(), title);
    };
    match m["verdict"].as_str() {
        Some("no") => (theme::DEL, "Doesn't fit".into(), "Doesn't fit".into()),
        Some("ram") => (
            theme::WARN,
            format!("Experts in RAM · {} context", ctx_word(m["context"].as_f64().unwrap_or(0.0))),
            "Fits, some experts in RAM".into(),
        ),
        _ => {
            let peers = m["cards"].as_array().cloned().unwrap_or_default().iter().any(|c| {
                c["role"].as_str() != Some("main")
                    && (c["experts"]["count"].as_f64().unwrap_or(0.0) > 0.0
                        || c["weights"].as_f64().unwrap_or(0.0) > 0.0)
            });
            let word = if peers {
                "Fits across the cards".to_string()
            } else if let Some(first) = m["cards"].as_array().and_then(|cs| cs.first()) {
                format!("Fits on the {}", card_name(a, first))
            } else {
                "Fits".into()
            };
            (theme::ADD, format!("Fits · {} context", ctx_word(m["context"].as_f64().unwrap_or(0.0))), word)
        }
    }
}

fn why_line(a: &Value) -> String {
    let Some(m) = a.get("memory").filter(|m| !m.is_null()) else { return String::new() };
    if m["verdict"].as_str() != Some("no") {
        return String::new();
    }
    let cards = m["cards"].as_array().cloned().unwrap_or_default();
    if cards.is_empty() {
        return "The model and its KV cache do not fit on these cards, however its layers are divided.".into();
    }
    let mut sorted = cards.clone();
    sorted.sort_by(|x, y| {
        let room = |c: &Value| {
            c["free"].as_f64().unwrap_or(0.0) - c["reserve"].as_f64().unwrap_or(0.0) - c["used"].as_f64().unwrap_or(0.0)
        };
        room(x).partial_cmp(&room(y)).unwrap_or(std::cmp::Ordering::Equal)
    });
    let c = if cards.iter().any(|x| x["role"].as_str() == Some("split")) { &sorted[0] } else { &cards[0] };
    let name = card_name(a, c);
    let room = c["free"].as_f64().unwrap_or(0.0) - c["reserve"].as_f64().unwrap_or(0.0);
    let beside = c["weights"].as_f64().unwrap_or(0.0)
        + c["workspace"].as_f64().unwrap_or(0.0)
        + c["runtime"].as_f64().unwrap_or(0.0)
        + c["vision"].as_f64().unwrap_or(0.0);
    if beside > room {
        return format!(
            "The model's weights take {}, more than the {name} has free ({}).",
            gbs(c["weights"].as_f64().unwrap_or(0.0)),
            gbs(room)
        );
    }
    if m["host"]["total"].as_f64().unwrap_or(0.0) > m["host"]["available"].as_f64().unwrap_or(0.0) {
        return format!(
            "The experts left in RAM need {}, more than the {} of RAM free.",
            gbs(m["host"]["total"].as_f64().unwrap_or(0.0)),
            gbs(m["host"]["available"].as_f64().unwrap_or(0.0))
        );
    }
    let asked = format!(
        "{} context with {} KV",
        ctx_word(m["context"].as_f64().unwrap_or(0.0)),
        m["kv"].as_str().unwrap_or_default()
    );
    if c["kv"]["full"].as_f64().unwrap_or(0.0) > room - beside {
        return format!(
            "{asked} needs {} of KV cache, more than the {name} has left.",
            gbs(c["kv"]["full"].as_f64().unwrap_or(0.0))
        );
    }
    format!("{asked} leaves the {name} too little room for the experts it must hold.")
}

const SEG_COLORS: [(&str, gpui::Rgba); 7] = [
    ("taken", theme::rgb(0x3a3c42)),
    ("weights", theme::rgb(0x8b8f99)),
    ("kv", theme::rgb(0x5b8def)),
    ("work", theme::rgb(0x55585f)),
    ("experts", theme::rgb(0xe07a3f)),
    ("reserve", theme::rgb(0x2b2d32)),
    ("ple", theme::rgb(0xa58bd6)),
];

fn seg_color(kind: &str) -> gpui::Rgba {
    SEG_COLORS.iter().find(|(k, _)| *k == kind).map(|(_, c)| *c).unwrap_or(theme::FG3)
}

fn card_segs(c: &Value, m: &Value) -> Vec<(&'static str, f64, String)> {
    let all = m["experts"]["total"].as_f64().unwrap_or(1.0).max(1.0);
    let main = m["cards"].as_array().and_then(|cs| cs.iter().find(|x| x["role"].as_str() == Some("main"))).cloned();
    let copies = c["role"].as_str() == Some("peer")
        && main.as_ref().is_some_and(|mn| mn["experts"]["count"].as_f64().unwrap_or(0.0) >= all);
    let taken = (c["total"].as_f64().unwrap_or(0.0) - c["free"].as_f64().unwrap_or(0.0)).max(0.0);
    let work = c["workspace"].as_f64().unwrap_or(0.0)
        + c["runtime"].as_f64().unwrap_or(0.0)
        + c["vision"].as_f64().unwrap_or(0.0);
    let mut segs: Vec<(&'static str, f64, String)> = vec![
        ("taken", taken, format!("In use {}", gbs(taken))),
        (
            "weights",
            c["weights"].as_f64().unwrap_or(0.0),
            format!("Model {}", gbs(c["weights"].as_f64().unwrap_or(0.0))),
        ),
        (
            "kv",
            c["kv"]["bytes"].as_f64().unwrap_or(0.0),
            format!("KV {}", gbs(c["kv"]["bytes"].as_f64().unwrap_or(0.0))),
        ),
        ("work", work, format!("Workspace {}", gbs(work))),
        (
            "experts",
            c["experts"]["bytes"].as_f64().unwrap_or(0.0),
            format!(
                "{} {}{}",
                if copies { "Expert copies" } else { "Experts" },
                if copies { gbs(c["experts"]["bytes"].as_f64().unwrap_or(0.0)) } else { String::new() },
                if copies {
                    String::new()
                } else {
                    format!("{}%", (c["experts"]["count"].as_f64().unwrap_or(0.0) / all * 100.0).round() as i64)
                }
            ),
        ),
        (
            "reserve",
            c["reserve"].as_f64().unwrap_or(0.0),
            format!("Kept free {}", gbs(c["reserve"].as_f64().unwrap_or(0.0))),
        ),
    ];
    segs.retain(|(kind, bytes, _)| *bytes > 0.0 && !(*kind == "work" && *bytes < 0.05 * 1024f64.powi(3)));
    segs
}

fn host_segs(m: &Value) -> Vec<(&'static str, f64, String)> {
    let h = &m["host"];
    let experts = h["experts"].as_f64().unwrap_or(0.0);
    let mut segs = vec![
        (
            "experts",
            h["expert_bytes"].as_f64().unwrap_or(0.0),
            format!(
                "{} {}",
                if experts > 0.0 { "Experts" } else { "Expert copy" },
                gbs(h["expert_bytes"].as_f64().unwrap_or(0.0))
            ),
        ),
        ("ple", h["ple"].as_f64().unwrap_or(0.0), format!("N-gram table {}", gbs(h["ple"].as_f64().unwrap_or(0.0)))),
        ("work", h["pinned"].as_f64().unwrap_or(0.0), format!("Buffers {}", gbs(h["pinned"].as_f64().unwrap_or(0.0)))),
    ];
    segs.retain(|(_, bytes, _)| *bytes > 0.0);
    segs
}

fn bar(segs: &[(&'static str, f64, String)], cap: f64) -> impl IntoElement {
    let mut row = div().flex().flex_row().w_full().h(px(10.0)).rounded_sm().overflow_hidden().bg(theme::TERM);
    for (kind, bytes, label) in segs {
        let pct = if cap > 0.0 { (bytes / cap * 100.0).clamp(0.0, 100.0) } else { 0.0 };
        row = row.child(
            div()
                .h_full()
                .w(gpui::relative(pct as f32 / 100.0))
                .bg(seg_color(kind))
                .child(div().text_size(px(0.0)).child(label.clone())),
        );
    }
    row
}

fn split_detail(a: &Value) -> impl IntoElement {
    let mut col = div().flex().flex_col().gap_2();
    let Some(m) = a.get("memory").filter(|m| !m.is_null()) else { return col };
    let cards = m["cards"].as_array().cloned().unwrap_or_default();
    let many = cards.len() > 2;
    if many {
        let mode = if cards.iter().any(|c| c["role"].as_str() == Some("split")) {
            format!("{} cards, the layers divided between them (split).", cards.len())
        } else {
            format!("{} cards, the main card and its peers.", cards.len())
        };
        col = col.child(div().text_size(px(13.0)).text_color(theme::FG3).child(mode));
    }
    for c in &cards {
        let name = card_name(a, c);
        let role = if many {
            String::new()
        } else if c["role"].as_str() == Some("peer") {
            ", beside the main card".to_string()
        } else {
            String::new()
        };
        let left = c["free"].as_f64().unwrap_or(0.0)
            - c["used"].as_f64().unwrap_or(0.0)
            - c["reserve"].as_f64().unwrap_or(0.0);
        let used = if left < 0.0 {
            format!("over by {}", gbs(-left))
        } else {
            format!("{} of {}", gbs(c["used"].as_f64().unwrap_or(0.0)), gbs(c["total"].as_f64().unwrap_or(0.0)))
        };
        let segs = card_segs(c, m);
        let mut card = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(div().flex_1().child(format!("{name}{role}")))
                    .child(div().text_size(px(13.0)).text_color(theme::FG3).child(used)),
            )
            .child(bar(&segs, c["total"].as_f64().unwrap_or(0.0).max(1.0)));
        if !many {
            for (_, _, label) in &segs {
                card = card.child(div().text_size(px(12.0)).text_color(theme::FG3).child(label.clone()));
            }
        }
        col = col.child(card);
    }
    let host = &m["host"];
    if host["total"].as_f64().unwrap_or(0.0) > 0.0 {
        let segs = host_segs(m);
        let mut ram = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().flex().gap_2().child(div().flex_1().child("System RAM".to_string())).child(
                div().text_size(px(13.0)).text_color(theme::FG3).child(format!(
                    "{} of {} free",
                    gbs(host["total"].as_f64().unwrap_or(0.0)),
                    gbs(host["available"].as_f64().unwrap_or(0.0))
                )),
            ))
            .child(bar(
                &segs,
                host["available"].as_f64().unwrap_or(0.0).max(host["total"].as_f64().unwrap_or(0.0)).max(1.0),
            ));
        if !many {
            for (_, _, label) in &segs {
                ram = ram.child(div().text_size(px(12.0)).text_color(theme::FG3).child(label.clone()));
            }
        }
        col = col.child(ram);
    }
    let freed: f64 = cards.iter().map(|c| c["reclaimed"].as_f64().unwrap_or(0.0)).sum();
    if freed > 0.0 {
        col = col.child(
            div()
                .text_size(px(13.0))
                .text_color(theme::FG3)
                .child(format!("Counts the {} the running model frees on restart.", gbs(freed))),
        );
    }
    col
}

fn kv_table(m: &Value) -> impl IntoElement {
    let mut col = div().flex().flex_col().gap_1();
    col = col.child(
        div()
            .flex()
            .gap_2()
            .text_size(px(12.0))
            .text_color(theme::FG3)
            .child(div().w(px(90.0)).child("KV cache"))
            .child(div().flex_1().child("Longest context"))
            .child(div().w(px(130.0)).child("All on the cards")),
    );
    if let Some(obj) = m["largest_context"].as_object() {
        let planned = m["kv"].as_str().unwrap_or_default();
        let mut keys: Vec<&String> = obj.keys().collect();
        keys.sort();
        for kv in keys {
            let l = &obj[kv];
            let on = kv == planned;
            let starts = l["starts"].as_f64().unwrap_or(0.0);
            let fits = l["fits"].as_f64().unwrap_or(0.0);
            col = col.child(
                div()
                    .flex()
                    .gap_2()
                    .text_size(px(13.0))
                    .when(on, |d| d.text_color(theme::FG).font_weight(gpui::FontWeight::SEMIBOLD))
                    .when(!on, |d| d.text_color(theme::FG2))
                    .child(div().w(px(90.0)).flex_none().child(kv.clone()))
                    .child(div().flex_1().child(if starts > 0.0 { ctx_word(starts) } else { "Does not start".into() }))
                    .child(div().w(px(130.0)).flex_none().child(if fits > 0.0 {
                        ctx_word(fits)
                    } else {
                        "None".into()
                    })),
            );
        }
    }
    col
}

fn downloads_of(app: &BasaltApp) -> Vec<Value> {
    let mut out = Vec::new();
    if let Some(tick) = app.page_data.get("__tick") {
        if tick.get("type").and_then(|t| t.as_str()) == Some("download") {
            out.push(tick.clone());
        }
    }
    out
}

const BENCH_LABELS: [(&str, &str); 4] =
    [("conv", "Conversation"), ("struct", "Structured JSON"), ("prose", "Prose"), ("prefill", "Prefill (16K)")];

fn bench_section(app: &mut BasaltApp, cx: &mut Context<BasaltApp>) -> impl IntoElement {
    let mut col = div().flex().flex_col().gap_2();
    if let Some(run) = &app.bench {
        let elapsed = run.started.elapsed().as_secs_f64();
        let mut card = div()
            .rounded_lg()
            .bg(theme::CARD)
            .px(px(14.0))
            .py(px(12.0))
            .flex()
            .flex_col()
            .gap_2()
            .child(div().child(format!("Benchmark · {}", run.model)))
            .child(div().text_size(px(13.0)).text_color(theme::FG3).child(format!(
                "{}{}{}",
                run.gpu,
                if run.gpu.is_empty() { String::new() } else { " · ".to_string() },
                run.build
            )));
        for (id, label) in BENCH_LABELS {
            let value = match run.rows.get(id) {
                Some(row) => {
                    let tps = row["tps"].as_f64().unwrap_or(0.0);
                    let suffix = match (row["acc"].as_f64(), row["len"].as_f64()) {
                        (Some(acc), Some(len)) => format!(" · {acc:.0}% drafts kept, {:.2} tok/pass", len),
                        _ => String::new(),
                    };
                    format!("{tps:.1} tok/s{suffix}")
                }
                None if run.current == id => format!("{elapsed:.1} s"),
                None => String::new(),
            };
            card = card.child(
                div()
                    .flex()
                    .gap_2()
                    .child(div().flex_1().text_color(theme::FG2).child(label.to_string()))
                    .child(div().child(value)),
            );
        }
        card = card.child(div().flex().gap_2().child(
            quiet_btn("bench-cancel", "Cancel").on_click(cx.listener(|this, _ev, _w, cx| this.cancel_bench(cx))),
        ));
        return col.child(card);
    }

    let loaded = app.loaded_model();
    let last = app.bench_last.clone();
    if !loaded.is_empty() {
        let confirming = app.confirm.as_deref() == Some("bench-run");
        col = col.child(
            div().flex().gap_2().items_center().child(
                btn("bench-run", if confirming { "Run it" } else { "Benchmark the loaded model" })
                    .on_click(cx.listener(|this, _ev, _w, cx| this.start_bench(cx))),
            ),
        );
    }
    if let Some(result) = &last {
        let model = result["model"].as_str().unwrap_or_default();
        let rig_line = [
            result["gpu"].as_str().unwrap_or_default(),
            result["cpu"].as_str().unwrap_or_default(),
            result["build"].as_str().unwrap_or_default(),
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
        let mut card = div()
            .rounded_lg()
            .bg(theme::CARD)
            .px(px(14.0))
            .py(px(12.0))
            .flex()
            .flex_col()
            .gap_1()
            .child(div().child(format!("Last benchmark · {model}")))
            .child(div().text_size(px(13.0)).text_color(theme::FG3).child(rig_line));
        if let Some(rows) = result["rows"].as_object() {
            for (id, label) in BENCH_LABELS {
                if let Some(row) = rows.get(id) {
                    let tps = row["tps"].as_f64().unwrap_or(0.0);
                    let suffix = match (row["acc"].as_f64(), row["len"].as_f64()) {
                        (Some(acc), Some(len)) => format!(" · {acc:.0}% drafts kept, {len:.2} tok/pass"),
                        _ => String::new(),
                    };
                    card = card.child(
                        div()
                            .flex()
                            .gap_2()
                            .text_size(px(13.0))
                            .child(div().flex_1().text_color(theme::FG2).child(label.to_string()))
                            .child(div().child(format!("{tps:.1} tok/s{suffix}"))),
                    );
                }
            }
        }
        col = col.child(card);
    }
    let _ = BENCH_ORDER;
    col
}

pub fn render(app: &mut BasaltApp, _window: &mut Window, cx: &mut Context<BasaltApp>) -> impl IntoElement {
    let mut col = crate::views::page_scroll("page-models").child(heading("Models"));
    let Some(data) = app.page_data.get("models").cloned() else {
        return col.child(note("Reading the models on this machine…"));
    };
    let locals: Vec<Value> = data["local"].as_array().cloned().unwrap_or_default();
    let catalog: Vec<Value> = data["catalog"]["models"].as_array().cloned().unwrap_or_default();
    let loaded = app.loaded_model();
    let downloads = downloads_of(app);
    let cfg_text = app.page_data.get("config").and_then(|c| c["text"].as_str()).map(str::to_string);

    if let Some(setups) = app.page_data.get("recommend").and_then(|r| r["setups"].as_array()).cloned() {
        if !setups.is_empty() {
            col = col.child(note("Recommended setup:"));
            let mut row = div().flex().flex_wrap().gap_2();
            for (i, s) in setups.iter().enumerate() {
                let title = s["title"].as_str().unwrap_or("Setup").to_string();
                row = row.child(btn("setup", title).on_click(cx.listener(move |this, _ev, _w, _cx| {
                    this.manager_request(
                        Pending::Manager("setup".into()),
                        "POST",
                        "/m/v1/setup",
                        Some(json!({"setup": i})),
                    );
                    this.toast("Setup started; progress shows here and on the Engine page.", true);
                })));
            }
            col = col.child(row);
        }
    }

    col = col.child(bench_section(app, cx));

    col = col.child(heading("On this machine"));
    if locals.is_empty() {
        col = col.child(note("No packs here yet. Get one from the catalog below."));
    }
    for l in &locals {
        let path = l["path"].as_str().unwrap_or_default().to_string();
        let name = l["name"].as_str().unwrap_or("").to_string();
        let model = l["model"].as_str().unwrap_or_default().to_string();
        let size = l["size"].as_u64().unwrap_or(0);
        let title = if !name.is_empty() {
            name.clone()
        } else if !model.is_empty() {
            model.clone()
        } else {
            path.rsplit('/').next().unwrap_or(&path).to_string()
        };
        let alias = entry::alias_of(&model);
        let is_loaded = !model.is_empty() && loaded.to_ascii_lowercase() == alias;
        let has_entry = cfg_text.as_deref().is_some_and(|t| entry::entry_for(t, &path).is_some());
        let fid = l["file"].as_str().unwrap_or_default().to_string();
        let path_use = path.clone();
        let alias_use = alias.clone();
        let model_use = model.clone();
        let id_remove = format!("del-model:{path}");
        let mut row = div()
            .flex()
            .items_center()
            .gap_2()
            .rounded_lg()
            .bg(if is_loaded { theme::CARD2 } else { theme::CARD })
            .px(px(14.0))
            .py(px(10.0))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .flex_col()
                    .child(div().child(format!("{}{}", title, if is_loaded { " · loaded" } else { "" })))
                    .child(div().text_size(px(13.0)).text_color(theme::FG3).child(format!(
                        "{} · {}",
                        fmt_bytes(size),
                        path
                    ))),
            );
        if !is_loaded {
            row = row.child(btn("use-model", if has_entry { "Use" } else { "Use this model" }).on_click(cx.listener(
                move |this, _ev, _w, cx| {
                    let entry = json!({"alias": alias_use, "model": path_use});
                    let current = this.config_editor.read(cx).content().to_string();
                    let base = if current.trim().is_empty() {
                        this.page_data.get("config").and_then(|c| c["text"].as_str()).unwrap_or("").to_string()
                    } else {
                        current
                    };
                    match entry::apply_entry(&base, &entry) {
                        Ok(text) => {
                            this.config_editor.update(cx, |e, cx| e.set_content(&text, cx));
                            this.toast(
                                format!("Entry for {} added to the config; review and Save in Settings.", model_use),
                                true,
                            );
                        }
                        Err(e) => this.toast(e, false),
                    }
                    this.go(Page::Settings, cx);
                },
            )));
        }
        row = row.child(quiet_btn("del-model", "Delete").on_click(cx.listener(move |this, _ev, _w, cx| {
            if this.confirm.as_deref() == Some(id_remove.as_str()) {
                this.confirm = None;
                this.manager_request(
                    Pending::Manager("models".into()),
                    "DELETE",
                    "/m/v1/models/file",
                    Some(json!({"file": fid})),
                );
                this.toast("Deleting the pack.", true);
            } else {
                this.confirm = Some(id_remove.clone());
                this.toast("Press Delete again to remove the pack from this machine.", false);
                cx.notify();
            }
        })));
        col = col.child(row);
    }

    for d in &downloads {
        let file = d["file"].as_str().unwrap_or_default().to_string();
        let state = d["state"].as_str().unwrap_or_default().to_string();
        let done = d["done"].as_u64().unwrap_or(0);
        let total = d["total"].as_u64().unwrap_or(0);
        let pct = done.checked_mul(100).and_then(|n| n.checked_div(total)).map(|p| format!("{p}%")).unwrap_or_default();
        col = col.child(
            div()
                .rounded_lg()
                .bg(theme::CARD)
                .px(px(14.0))
                .py(px(10.0))
                .text_size(px(13.0))
                .text_color(theme::FG2)
                .child(format!("{file}: {state} {pct}")),
        );
    }

    col = col.child(div().flex().items_center().gap_2().child(heading("Catalog")).child(
        quiet_btn("replan", "Measure again").on_click(cx.listener(|this, _ev, _w, cx| {
            this.fit_asked.clear();
            this.plan_models(cx);
            cx.notify();
        })),
    ));
    for m in &catalog {
        let id = m["id"].as_str().unwrap_or_default().to_string();
        let name = m["name"].as_str().unwrap_or(&id).to_string();
        let here = locals.iter().any(|l| l["model"].as_str() == Some(id.as_str()));
        let repo = m["repo"].as_str().unwrap_or_default().to_string();
        let max_ctx = m["maxContext"].as_u64().unwrap_or(0);
        let input = m["input"]
            .as_array()
            .map(|a| a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(", "))
            .unwrap_or_default();
        let plannable = !repo.is_empty() || here;
        let fit = app.fits.get(&id).cloned();
        let (dot, fit_text, _title) =
            if plannable { row_fit(fit.as_ref()) } else { (theme::FG3, String::new(), String::new()) };
        let open = app.fit_open.as_deref() == Some(id.as_str());
        let id_get = id.clone();
        let repo_get = repo.clone();
        let id_toggle = id.clone();
        let mut row = div().flex().flex_col().gap_2().rounded_lg().bg(theme::CARD).px(px(14.0)).py(px(10.0));
        let mut head = div().flex().items_center().gap_2().child(
            div().flex_1().min_w(px(0.0)).flex().flex_col().child(div().child(name.clone())).child(
                div().text_size(px(13.0)).text_color(theme::FG3).child(format!(
                    "{}{}{}",
                    if input.is_empty() { String::new() } else { format!("{input} · ") },
                    if max_ctx > 0 { format!("{max_ctx} context · ") } else { String::new() },
                    if here { "downloaded" } else { "not downloaded" }
                )),
            ),
        );
        if plannable {
            head = head.child(
                div()
                    .id(gpui::SharedString::from(format!("fit-{id}")))
                    .flex()
                    .items_center()
                    .gap_1()
                    .flex_none()
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded_md()
                    .cursor_pointer()
                    .hover(|d| d.bg(theme::CARD2))
                    .on_click(cx.listener(move |this, _ev, _w, cx| {
                        this.fit_open = if this.fit_open.as_deref() == Some(id_toggle.as_str()) {
                            None
                        } else {
                            Some(id_toggle.clone())
                        };
                        cx.notify();
                    }))
                    .child(div().size(px(8.0)).rounded_full().bg(dot).flex_none())
                    .child(div().text_size(px(13.0)).text_color(theme::FG2).child(fit_text.clone())),
            );
        }
        if !here && !repo.is_empty() {
            head = head.child(btn("get-model", "Get").on_click(cx.listener(move |this, _ev, _w, cx| {
                this.manager_request(
                    Pending::Manager("modelfiles".into()),
                    "GET",
                    &format!("/m/v1/models/catalog/{}/files", urlencoding_path(&id_get)),
                    None,
                );
                this.page_data.insert("pending-download-repo".into(), json!({"repo": repo_get, "id": id_get}));
                this.toast("Asking the catalog which pack file to get.", true);
                let _ = cx;
            })));
        }
        row = row.child(head);
        if open {
            if let Some(a) = &fit {
                if let Some(mem) = a.get("memory").filter(|m| !m.is_null()) {
                    let why = why_line(a);
                    let how = {
                        let own = a["entry"].as_object().is_some_and(|e| !e.is_empty());
                        let kv_word = if mem["kv"].as_str().is_some_and(|k| !k.is_empty()) {
                            format!("{} KV", mem["kv"].as_str().unwrap_or_default())
                        } else {
                            String::new()
                        };
                        let ctx_part = if own || a["setup"].as_bool() == Some(true) {
                            format!("{} context", ctx_word(mem["context"].as_f64().unwrap_or(0.0)))
                        } else {
                            format!(
                                "{} with {} KV",
                                ctx_word(mem["context"].as_f64().unwrap_or(0.0)),
                                mem["kv"].as_str().unwrap_or_default()
                            )
                        };
                        let from_part = if a["from"].as_str() == Some("stub") {
                            "planned from the pack's header before it is downloaded"
                        } else {
                            ""
                        };
                        [
                            if own {
                                "its entry in the config".to_string()
                            } else if a["setup"].as_bool() == Some(true) {
                                "the recommended setup".to_string()
                            } else {
                                String::new()
                            },
                            kv_word,
                            ctx_part,
                            from_part.to_string(),
                        ]
                        .into_iter()
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join(", ")
                    };
                    let (_dot, word, _t) = row_fit(Some(a));
                    let mut detail = div().flex().flex_col().gap_2().pt(px(6.0)).child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().size(px(9.0)).rounded_full().bg(_dot).flex_none())
                            .child(div().child(word)),
                    );
                    if !why.is_empty() {
                        detail = detail.child(div().text_size(px(13.0)).text_color(theme::DEL).child(why));
                    }
                    detail = detail.child(split_detail(a));
                    detail = detail.child(kv_table(mem));
                    detail = detail.child(div().text_size(px(13.0)).text_color(theme::FG3).child(format!("The engine's own plan of this start ({how}): the placement it does at load, with nothing allocated.")));
                    row = row.child(detail);
                } else {
                    let err = a["error"].as_str().unwrap_or_default().to_string();
                    let upd = a["update"].as_str().unwrap_or_default().to_string();
                    let text = if !upd.is_empty() {
                        upd
                    } else if !err.is_empty() {
                        format!("No fit preview: {err}")
                    } else {
                        "No fit preview for this start.".to_string()
                    };
                    row = row.child(div().pt(px(6.0)).text_size(px(13.0)).text_color(theme::FG3).child(text));
                }
            } else {
                row = row.child(div().pt(px(6.0)).text_color(theme::FG3).child(MEASURING.to_string()));
            }
        }
        col = col.child(row);
    }

    col = col.child(heading("Add a pack from a file"));
    col = col.child(note(
        "A .basalt pack already on this machine gets a config entry under a name you pick; the file stays where it is.",
    ));
    col = col.child(div().rounded_md().bg(theme::CARD).px(px(10.0)).py(px(7.0)).child(app.model_file.clone()));
    col =
        col.child(div().flex().gap_2().child(btn("add-pack", "Add it").on_click(cx.listener(|this, _ev, _w, cx| {
            let path = this.model_file.read(cx).content().trim().to_string();
            if path.is_empty() {
                this.toast("Type the pack's path on the machine.", false);
                return;
            }
            let name = path.rsplit('/').next().unwrap_or(&path).trim_end_matches(".basalt").to_string();
            let alias = entry::alias_of(&name);
            let base = this.page_data.get("config").and_then(|c| c["text"].as_str()).unwrap_or("").to_string();
            match entry::add_pack(&base, &path, &alias) {
                Ok(text) => {
                    this.config_editor.update(cx, |e, cx| e.set_content(&text, cx));
                    this.toast(format!("Added as {alias} in Settings; review and Save there."), true);
                    this.go(Page::Settings, cx);
                }
                Err(e) => this.toast(e, false),
            }
        }))));
    col
}

fn urlencoding_path(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod fit_tests {
    use super::*;

    fn fit_answer(verdict: &str) -> Value {
        json!({
            "memory": {
                "verdict": verdict,
                "context": 262144,
                "kv": "q8_0",
                "cards": [{
                    "device": 0, "visible": 0, "role": "main",
                    "total": 34000000000.0, "free": 20000000000.0, "used": 14000000000.0,
                    "reserve": 1000000000.0, "weights": 15000000000.0, "workspace": 500000000.0,
                    "runtime": 200000000.0, "vision": 0.0, "reclaimed": 0.0,
                    "kv": {"bytes": 3000000000.0, "full": 3000000000.0},
                    "experts": {"count": 0, "bytes": 0.0}
                }],
                "host": {"total": 0.0, "available": 0.0, "experts": 0, "expert_bytes": 0.0, "ple": 0.0, "pinned": 0.0},
                "largest_context": {"q8_0": {"starts": 262144, "fits": 262144}, "f16": {"starts": 131072, "fits": 0}}
            },
            "cards": [{"visible": 0, "name": "NVIDIA GeForce RTX 5090"}],
            "entry": {"model": "/m/x.basalt", "alias": "x"},
            "setup": false,
            "from": "header"
        })
    }

    #[test]
    fn row_fit_words() {
        let (dot, text, _t) = row_fit(Some(&fit_answer("yes")));
        assert_eq!(text, "Fits · 256K context");
        assert_eq!(dot, theme::ADD);
        let (_, text, _) = row_fit(Some(&fit_answer("ram")));
        assert_eq!(text, "Experts in RAM · 256K context");
        let (_, text, _) = row_fit(Some(&fit_answer("no")));
        assert_eq!(text, "Doesn't fit");
        let (_, text, _) = row_fit(None);
        assert_eq!(text, "Measuring…");
        let (_, text, _) = row_fit(Some(&json!({"error": "no engine installed yet"})));
        assert_eq!(text, "No fit preview");
    }

    #[test]
    fn why_and_segments() {
        let a = fit_answer("no");
        let why = why_line(&a);
        assert!(!why.is_empty(), "a no verdict explains itself");
        let m = &a["memory"];
        let segs = card_segs(&m["cards"][0], m);
        assert!(segs.iter().any(|(k, _, _)| *k == "weights"));
        assert!(segs.iter().any(|(k, _, _)| *k == "kv"));
    }
}

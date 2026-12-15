//! Memory plans share data and colors. The editor uses compact meters and the
//! read-only report keeps the larger bars and KV table.
use super::{fields_view::*, shell::*, *};
use basalt_desktop::fit::{card_name, context, memory_size};
const GIB: f64 = 1073741824.;
const COLORS: [u32; 7] = [0x3a3c42, 0x8b8f99, 0x5b8def, 0x55585f, 0xe07a3f, 0x2b2d32, 0xa58bd6];
const KINDS: [&str; 7] = ["In use", "Model", "KV cache", "Workspace", "Experts", "Kept free", "N-gram table"];
const WARN: u32 = 0xd9a35a;

struct Part {
    kind: usize,
    bytes: f64,
    label: String,
}
struct Device {
    name: String,
    short: String,
    used: String,
    total: f64,
    parts: Vec<Part>,
    reclaimed: f64,
}
fn parts(rows: impl IntoIterator<Item = (usize, f64, String)>) -> Vec<Part> {
    rows.into_iter().filter(|(_, b, _)| *b > 0.).map(|(kind, bytes, label)| Part { kind, bytes, label }).collect()
}
fn segment(i: usize, n: f64, title: &str) -> (usize, f64, String) {
    (i, n, format!("{title} {}", memory_size(n)))
}
fn devices(a: &V, edit: bool) -> Vec<Device> {
    let m = &a["memory"];
    let cards = list(&m["cards"]);
    let many = cards.len() > 2;
    let count = number(&m["experts"]["total"]).max(1.);
    let main = cards.iter().find(|c| c["role"] == "main");
    let mut devices = Vec::new();
    for c in cards {
        let free = number(&c["free"]);
        let total = number(&c["total"]);
        let used = number(&c["used"]);
        let reserve = number(&c["reserve"]);
        let work = number(&c["workspace"]) + number(&c["runtime"]) + number(&c["vision"]);
        let expert_share = (100. * number(&c["experts"]["count"]) / count).round() as u64;
        let copies = c["role"] == "peer" && main.is_some_and(|c| number(&c["experts"]["count"]) >= count);
        let experts = if expert_share == 0 {
            String::new()
        } else {
            format!("{} {expert_share}%", if copies { "Expert copies" } else { "Experts" })
        };
        let mut name = card_name(a, c);
        let short = format!("{} · {}", c["visible"], name.trim_start_matches("RTX "));
        if edit {
            name = format!("{} · {name}", c["visible"])
        } else if !many && c["role"] == "peer" {
            name.push_str(", beside the main card")
        }
        let used = if edit && many {
            format!("{:.1} / {} GB", used / GIB, (total / GIB).round())
        } else if edit {
            format!("{:.1} GB of {} GB", used / GIB, (total / GIB).round())
        } else if used + reserve > free {
            format!("over by {}", memory_size(used + reserve - free))
        } else {
            format!("{} of {}", memory_size(used), memory_size(total))
        };
        devices.push(Device {
            name,
            short,
            used,
            total,
            reclaimed: number(&c["reclaimed"]),
            parts: parts([
                segment(0, total - free, if edit { "Other apps" } else { "In use" }),
                segment(1, number(&c["weights"]), "Model"),
                segment(2, number(&c["kv"]["bytes"]), "KV"),
                segment(3, if work < 0.05 * GIB { 0. } else { work }, "Workspace"),
                (4, number(&c["experts"]["bytes"]), experts),
                segment(5, reserve, "Kept free"),
            ]),
        });
    }
    let h = &m["host"];
    let n = number(&h["total"]);
    let free = number(&h["available"]);
    if n > 0. {
        let used = if edit && many {
            format!("{:.1} / {} GB", n / GIB, (free / GIB).round())
        } else if edit {
            format!("{:.1} GB of {} GB free", n / GIB, (free / GIB).round())
        } else {
            format!("{} of {} free", memory_size(n), memory_size(free))
        };
        devices.push(Device {
            name: "System RAM".into(),
            short: "RAM".into(),
            used,
            total: n.max(free),
            reclaimed: 0.,
            parts: parts([
                segment(
                    4,
                    number(&h["expert_bytes"]),
                    if number(&h["experts"]) > 0. { "Experts" } else { "Expert copy" },
                ),
                segment(6, number(&h["ple"]), "N-gram table"),
                segment(3, number(&h["pinned"]), "Buffers"),
            ]),
        });
    }
    devices
}

fn meter(d: &Device, edit: bool, many: bool) -> Div {
    row()
        .w_full()
        .flex_none()
        .h(px(if edit {
            8.
        } else if many {
            12.
        } else {
            26.
        }))
        .rounded(px(if many || edit { 4. } else { 7. }))
        .overflow_hidden()
        .bg(rgb(if edit { 0x232428 } else { FIELD }))
        .when(edit, |v| v.gap(px(1.)))
        .children(d.parts.iter().map(|p| {
            let segment = div()
                .h_full()
                .flex_none()
                .bg(rgb(COLORS[p.kind]))
                .w(relative((p.bytes / d.total.max(1.)).min(1.) as f32));
            if edit {
                segment.into_any_element()
            } else {
                let hint =
                    SharedString::from(if p.label.is_empty() { "Experts 0%".to_owned() } else { p.label.clone() });
                segment
                    .id(SharedString::from(format!("fit-{}-{}", d.short, p.kind)))
                    .tooltip(move |_, cx| cx.new(|_| Tip(hint.clone())).into())
                    .into_any_element()
            }
        }))
}
fn legend(items: impl IntoIterator<Item = (usize, String)>, edit: bool) -> Div {
    row().flex_wrap().w_full().gap_x(px(14.)).gap_y(px(4.)).flex_none().children(
        items.into_iter().filter(|(_, name)| !name.is_empty()).map(|(kind, name)| {
            row()
                .flex_none()
                .gap(px(6.))
                .child(div().rounded(px(2.)).size(px(if edit { 7. } else { 8. })).bg(rgb(COLORS[kind])))
                .child(word(name, 12., SOFT).whitespace_nowrap())
        }),
    )
}
fn shared_legend(devices: &[Device], edit: bool) -> Div {
    legend(
        KINDS
            .into_iter()
            .enumerate()
            .filter(|(kind, _)| devices.iter().any(|d| d.parts.iter().any(|p| p.kind == *kind && !p.label.is_empty())))
            .map(|(i, word)| (i, if edit && i == 0 { "Other apps".into() } else { word.into() })),
        edit,
    )
}
fn full_row(d: &Device, edit: bool, many: bool, first: bool, cx: &Cx) -> Div {
    let size = if edit { 13.5 } else { 13. };
    col()
        .flex_none()
        .gap(px(if edit {
            9.
        } else if many {
            5.
        } else {
            7.
        }))
        .child(
            row()
                .justify_between()
                .child(word(d.name.clone(), size, FG).min_w_0().truncate())
                .child(word(d.used.clone(), size, DIM).flex_none()),
        )
        .child(meter(d, edit, many).when(edit && first, |v| v.measure("ms-bar", cx)))
        .when(!many, |v| {
            v.child(
                legend(d.parts.iter().map(|p| (p.kind, p.label.clone())), edit)
                    .when(first, |v| v.measure(if edit { "ms-legend" } else { "fit-legend" }, cx)),
            )
        })
        .when(edit && d.reclaimed > 0., |v| v.child(word(format!("{} reclaimed", memory_size(d.reclaimed)), 12., DIM)))
}
fn compact_rows(devices: &[Device], cx: &Cx) -> Div {
    col().gap(px(9.)).flex_none().children(devices.iter().enumerate().map(|(i, d)| {
        let detail = SharedString::from(
            d.parts.iter().filter(|p| !p.label.is_empty()).map(|p| p.label.as_str()).collect::<Vec<_>>().join(" · "),
        );
        row()
            .gap(px(12.))
            .flex_none()
            .when(d.short == "RAM", |v| v.mt(px(6.)))
            .child(word(d.short.clone(), 13., FG).w(px(96.)).flex_none().truncate())
            .child(meter(d, true, true).flex_1().min_w_0().when(i == 0, |v| v.measure("ms-bar", cx)))
            .child(word(d.used.clone(), 12.5, DIM).w(px(96.)).flex_none().text_right())
            .id(("ms-device", i))
            .tooltip(move |_, cx| cx.new(|_| Tip(detail.clone())).into())
    }))
}
fn preview_verdict(m: &V) -> (&'static str, u32, String) {
    let cards = list(&m["cards"]);
    match text(&m["verdict"]) {
        "no" => {
            let short = cards
                .iter()
                .map(|c| number(&c["used"]) + number(&c["reserve"]) - number(&c["free"]))
                .fold(0., f64::max);
            let shortage =
                if short > 0. { short } else { number(&m["host"]["total"]) - number(&m["host"]["available"]) };
            ("Doesn't fit", RED, if shortage > 0. { format!("Short {}", memory_size(shortage)) } else { String::new() })
        }
        "ram" => {
            let grows =
                cards.iter().map(|c| number(&c["experts"]["count"]) - number(&c["experts"]["full"])).sum::<f64>() > 0.;
            let pct = (100. * (1. - number(&m["host"]["experts"]) / number(&m["experts"]["total"]).max(1.))).round();
            ("Experts in RAM", WARN, format!("{pct}% in VRAM{}", if grows { " when full" } else { "" }))
        }
        _ => ("Fits on the cards", GREEN, "All VRAM".into()),
    }
}
fn empty(plan: &V, loading: bool, cx: &Cx) -> Div {
    let update = !plan["update"].is_null() && plan["update"] != false;
    let raw = text(&plan["error"]);
    let (title, detail) = if update {
        ("Fit preview", "Needs a newer version".into())
    } else if loading {
        ("Measuring on your hardware", String::new())
    } else if !raw.is_empty() {
        ("Can't start like this", refusal(raw))
    } else {
        ("No fit preview", text(&plan["reason"]).to_owned())
    };
    let mut d = col()
        .flex_1()
        .items_center()
        .justify_center()
        .text_center()
        .gap(px(10.))
        .p(px(24.))
        .when(loading && !update, |v| v.child(steps::pulsing_hexagon(WARN, 24., 26.)))
        .when(!loading || update, |v| v.child(steps::outline_hexagon(24., 26.)))
        .child(word(title, 18., FG).font_family("BasaltSemibold").mt(px(8.)).measure("ms-empty", cx));
    if !detail.is_empty() {
        let full = SharedString::from(raw.to_owned());
        d = d.child(
            label(detail, 14., SOFT)
                .max_w(px(340.))
                .id("ms-reason")
                .when(!raw.is_empty(), |v| v.tooltip(move |_, cx| cx.new(|_| Tip(full.clone())).into())),
        );
    }
    d.when(update, |v| {
        v.child(action(cx, "ms-update", div().mt(px(10.)).child(settings_view::face("Update")), |s| {
            s.go(Page::Engine);
            s.editor = Default::default();
            s.cache.remove("field-menu");
            s.cache.insert("show-versions".into(), json!(true));
        }))
    })
}
fn refusal(error: &str) -> String {
    if error.contains("no GPU is visible") || error.contains(" GPUs are visible") || error.contains(" GPU is visible") {
        return "Card not found".into();
    }
    if let Some((_, v)) = error.split_once(" takes at most ")
        && let Some(n) = v.split_whitespace().next()
    {
        return format!("Max {n} cards");
    }
    if error.starts_with("gpu-mode ") {
        if error.contains("gpu names one card") {
            return "Mode needs two cards".into();
        }
        if error.contains("does not run it") {
            return if error.starts_with("gpu-mode peer:") { "Peer not supported" } else { "Split not supported" }
                .into();
        }
        if error.starts_with("gpu-mode \"") {
            return "Mode not valid".into();
        }
        if error.contains("is ") || error.contains("runs peer on") {
            return "Card not supported".into();
        }
    }
    if error.starts_with("gpu-share: gpu names one card") {
        return "Shares need two cards".into();
    }
    if error.starts_with("gpu-share \"") {
        return "Shares not valid".into();
    }
    if error.starts_with("gpu \"") || error.contains("is listed twice") {
        return "Cards not valid".into();
    }
    if error.contains("cards: set gpu-mode") {
        return "Pick a card mode".into();
    }
    if error.starts_with("gpu ") && error.contains(" is ") {
        return "Card not supported".into();
    }
    if ["not enough memory", "out of memory", "does not fit"].iter().any(|v| error.to_lowercase().contains(v)) {
        return "Not enough memory".into();
    }
    "Engine said no".into()
}
fn note(text: String) -> Div {
    label(text, 14., SOFT).flex_none()
}
fn kv_table(m: &V) -> Div {
    let line = |values: [String; 3], color, head| {
        row().flex_none().children(values.into_iter().enumerate().map(|(i, s)| {
            word(s, 13., color).w(px([83., 124.5, 121.][i])).when(head, |d| d.pb(px(6.))).when(!head, |d| d.py(px(3.)))
        }))
    };
    let mut d = col().flex_none().w(px(328.5)).child(line(
        ["KV cache".into(), "Longest context".into(), "All on the cards".into()],
        DIM,
        true,
    ));
    if let Some(rows) = m["largest_context"].as_object() {
        for (kv, limits) in rows {
            let len = |k: &str, fallback: &str| {
                if number(&limits[k]) > 0. { context(number(&limits[k])) } else { fallback.into() }
            };
            d = d.child(line(
                [kv.clone(), len("starts", "Does not start"), len("fits", "None")],
                if m["kv"] == *kv { FG } else { SOFT },
                false,
            ));
        }
    }
    d
}

impl Desktop {
    pub(super) fn settings_plan(&self, cx: &Cx) -> Div {
        let e = &self.s.editor;
        let a = &e.plan;
        let m = &a["memory"];
        let pending = e.pending_since.is_some();
        let waiting = e.pending_since.is_some_and(|t| t.elapsed().as_millis() >= 600);
        let measuring = a.is_null() || waiting;
        let mut body = col()
            .flex_1()
            .min_w_0()
            .min_h(px(420.))
            .rounded(px(12.))
            .bg(rgb(CARD))
            .py(px(22.))
            .px(px(24.))
            .gap(px(22.))
            .measure("ms-plan", cx);
        if measuring || !m.is_object() {
            return body.child(empty(a, measuring, cx));
        }
        let (name, color, detail) = preview_verdict(m);
        let head = col()
            .gap(px(3.))
            .flex_none()
            .measure("ms-verdict", cx)
            .child(
                row().gap(px(9.)).child(steps::hexagon(color)).child(word(name, 15., FG).font_family("BasaltSemibold")),
            )
            .when(!detail.is_empty(), |v| {
                v.child(word(detail, 13., SOFT).ml(px(19.)).id("ms-shortage").when(m["verdict"] == "no", |d| {
                    let hint = SharedString::from(why_line(a));
                    d.tooltip(move |_, cx| cx.new(|_| Tip(hint.clone())).into())
                }))
            });
        body = body.child(head).when(pending, |v| v.opacity(0.6));
        let rows = devices(a, true);
        let cards = list(&m["cards"]);
        if m["verdict"] == "no" && !pending {
            let fixes = self.s.model_fixes();
            if !fixes.is_empty() {
                body =
                    body.child(row().flex_wrap().gap(px(6.)).children(fixes.into_iter().enumerate().map(|(i, f)| {
                        action(
                            cx,
                            ("ms-fix", i),
                            page_button(f.label, FG).hover(|v| v.border_color(rgb(SOFT))),
                            move |s| s.apply_model_fix(&f.changes),
                        )
                    })))
            }
        }
        if cards.len() > 2 {
            body = body
                .child(shared_legend(&rows[..cards.len()], true).measure("ms-legend", cx))
                .child(compact_rows(&rows, cx));
            for c in cards.iter().filter(|c| number(&c["reclaimed"]) > 0.) {
                body = body.child(word(
                    format!("Card {} · {} reclaimed", c["visible"], memory_size(number(&c["reclaimed"]))),
                    12.,
                    DIM,
                ))
            }
        } else {
            body = body.children(rows.iter().enumerate().map(|(i, d)| full_row(d, true, false, i == 0, cx)));
        }
        if m["verdict"] != "no" {
            let max = number(&m["largest_context"][text(&m["kv"])]["starts"]);
            body = body.child(
                word(format!("Max context {}", context(max)), 14., SOFT).line_height(px(21.)).measure("ms-note", cx),
            );
        }
        body
    }
    pub(super) fn fit_dialog(&self, window: &Window, cx: &Cx) -> Div {
        let s = &self.s;
        let id = text(s.data("fit-model"));
        let a = s.plans.answers.get(id).unwrap_or(&V::Null);
        let m = &a["memory"];
        let title = s.catalog(id)["name"].as_str().unwrap_or(id).to_owned();
        let (_, verdict, color) = model_list::fit_description(a);
        let rows = devices(a, false);
        let cards = list(&m["cards"]);
        let many = cards.len() > 2;
        let mut split = col().gap(px(if many { 10. } else { 16. })).flex_none().measure("fit-bars", cx);
        if many {
            let mode = if cards.iter().any(|c| c["role"] == "split") {
                "the layers divided between them (split)"
            } else {
                "the main card and its peers"
            };
            split = split.child(note(format!("{} cards, {mode}.", cards.len())));
        }
        split = split.children(rows.iter().enumerate().map(|(i, d)| full_row(d, false, many, i == 0, cx)));
        if many {
            split = split.child(shared_legend(&rows, false).measure("fit-legend", cx));
        }
        let freed = rows.iter().map(|r| r.reclaimed).sum::<f64>();
        if freed > 0. {
            split = split.child(note(format!("Counts the {} the running model frees on restart.", memory_size(freed))));
        }
        let own = s.local_pack(id).is_some_and(|p| {
            basalt_desktop::entry::config(text(&s.config["text"]))
                .is_ok_and(|cfg| list(&cfg["models"]).iter().any(|entry| entry["model"] == p["path"]))
        });
        let mut how = vec![if own {
            "its entry in the config".into()
        } else if a["setup"] == true {
            "the recommended setup".into()
        } else if m["largest_context"][text(&m["kv"])]["fits"] == m["context"] {
            "the longest context that keeps the model on the cards".into()
        } else {
            "the longest context that starts".into()
        }];
        if let Some(kv) = a["entry"]["kv"].as_str() {
            how.push(format!("{kv} KV"));
        }
        let size = context(number(&m["context"]));
        how.push(if own || a["setup"] == true {
            format!("{size} context")
        } else {
            format!("{size} with {} KV", text(&m["kv"]))
        });
        if a["from"] == "stub" {
            how.push("planned from the pack's header before it is downloaded".into())
        }
        let head = row()
            .justify_between()
            .flex_none()
            .measure("fit-heading", cx)
            .child(dialog_heading(title))
            .child(icon_button(cx, "fit-close", "x", "Close", |s| s.modal = None).size(px(36.)));
        let card = col()
            .gap(px(16.))
            .w(px(720.))
            .max_h(window.viewport_size().height * 0.9)
            .bg(rgb(CARD))
            .rounded(px(12.))
            .p(px(24.))
            .occlude()
            .measure("fit-dialog", cx)
            .on_mouse_down_out(cx.listener(|ui, _, w, cx| {
                ui.s.modal = None;
                ui.sync(w, cx)
            }))
            .id("fit-details-scroll")
            .overflow_y_scroll()
            .child(head)
            .child(
                row()
                    .flex_none()
                    .gap(px(8.))
                    .measure("fit-verdict", cx)
                    .child(steps::hexagon(color))
                    .child(word(verdict, 15., FG).font_family("BasaltSemibold")),
            )
            .when(m["verdict"] == "no", |v| v.child(note(why_line(a))))
            .child(split)
            .child(kv_table(m).measure("fit-kv", cx))
            .child(note(format!(
                "The engine's own plan of this start ({}): the placement it does at load, with nothing allocated.",
                how.join(", ")
            )));
        dialog_layer(div().occlude().child(card))
    }
}
fn why_line(a: &V) -> String {
    let m = &a["memory"];
    let cards = list(&m["cards"]);
    let Some(c) = cards.iter().min_by(|x, y| {
        let room = |c: &V| number(&c["free"]) - number(&c["reserve"]) - number(&c["used"]);
        if cards.iter().any(|c| c["role"] == "split") { room(x).total_cmp(&room(y)) } else { std::cmp::Ordering::Equal }
    }) else {
        return "The model and its KV cache do not fit on these cards, however its layers are divided.".into();
    };
    let room = number(&c["free"]) - number(&c["reserve"]);
    let beside = number(&c["weights"]) + number(&c["runtime"]) + number(&c["vision"]) + number(&c["workspace"]);
    let name = card_name(a, c);
    if beside > room {
        return format!(
            "The model's weights take {}, more than the {name} has free ({}).",
            memory_size(number(&c["weights"])),
            memory_size(room)
        );
    }
    if number(&m["host"]["total"]) > number(&m["host"]["available"]) {
        return format!(
            "The experts left in RAM need {}, more than the {} of RAM free.",
            memory_size(number(&m["host"]["total"])),
            memory_size(number(&m["host"]["available"]))
        );
    }
    let asked = format!("{} context with {} KV", context(number(&m["context"])), text(&m["kv"]));
    if number(&c["kv"]["full"]) > room - beside {
        return format!(
            "{asked} needs {} of KV cache, more than the {name} has left.",
            memory_size(number(&c["kv"]["full"]))
        );
    }
    format!("{asked} leaves the {name} too little room for the experts it must hold.")
}

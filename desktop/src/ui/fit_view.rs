//! Memory plans share data and colors. The editor uses compact meters and the
//! read-only report keeps the larger bars and KV table.
use super::{fields_view::*, shell::*, *};
use basalt_common::packs;
use basalt_desktop::fit::{card_name, context, memory_size, restart_warning};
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
    // where RAM has no room for a copy of every expert, only the ones it holds count
    let n = packs::ram_need(a) as f64;
    let experts = number(&h["expert_bytes"]) - (number(&h["total"]) - n);
    let free = number(&h["available"]);
    if n > 0. {
        let used = if edit && many {
            format!("{:.1} GB needed", n / GIB)
        } else if edit {
            format!("needs {:.1} GB · {} GB free", n / GIB, (free / GIB).round())
        } else {
            format!("needs {} · {} free", memory_size(n), memory_size(free))
        };
        devices.push(Device {
            name: "System RAM".into(),
            short: "RAM".into(),
            used,
            total: n.max(free),
            reclaimed: 0.,
            parts: parts([
                segment(4, experts, if number(&h["experts"]) > 0. { "Experts" } else { "Expert copy" }),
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
/// How much of the experts the cards hold, said as the bars show it (at the start), and when the whole context is in
/// use if that is less: the engine counts `host.experts` for that later moment, so it is not the figure of the bars.
fn experts_in_vram(m: &V) -> String {
    let total = number(&m["experts"]["total"]).max(1.);
    let share = |key: &str| {
        let held = list(&m["cards"]).iter().map(|c| number(&c["experts"][key])).sum::<f64>();
        (100. * held / total).min(100.).round()
    };
    let (now, full) = (share("count"), share("full"));
    if full < now { format!("{now}% in VRAM · {full}% when the context is full") } else { format!("{now}% in VRAM") }
}
fn preview_verdict(a: &V) -> (&'static str, u32, String) {
    let m = &a["memory"];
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
        "ram" if packs::reads_ssd(a) => {
            (model_list::READS_SSD, model_list::SPILL, model_list::experts_line(a).unwrap_or_default())
        }
        "ram" => ("Experts in RAM", WARN, experts_in_vram(m)),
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
            s.open_tab(ServerTab::Versions);
            s.editor = Default::default();
            s.cache.remove("field-menu");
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
// A restart plan starts with today's free memory. Never mix that hypothetical
// allocation with counters from the running process in the same bar.
fn live_summary(frame: &V) -> String {
    let engine = &frame["engine"];
    let mut info = vec!["Running".to_owned()];
    if let Some(kv) = engine["kv"].as_str().filter(|k| !k.is_empty()) {
        info.push(format!("{} KV", kv.to_ascii_uppercase()));
    }
    let ctx = engine["context"].as_u64().or_else(|| engine["max_context"].as_u64());
    if let Some(n) = ctx.filter(|n| *n > 0) {
        info.push(format!("{} token context", basalt_desktop::fit::grouped(n as f64)));
    }
    info.join(" · ")
}

fn live_devices(frame: &V) -> Vec<Device> {
    let hw = &frame["hardware"];
    let mut rows = Vec::new();
    let mut add = |name: String, short: String, used: &V, total: &V, detail: &V| {
        let (Some(used), Some(total)) = (used.as_f64(), total.as_f64()) else {
            return;
        };
        if total <= 0. || used < 0. || used > total {
            return;
        }
        let (mut kv, mut experts) = (number(&detail["kv"]), number(&detail["experts"]));
        if kv < 0. || experts < 0. || kv + experts > used {
            (kv, experts) = (0., 0.);
        }
        let label = if kv + experts > 0. { "Other use" } else { "In use" };
        rows.push(Device {
            name,
            short,
            total,
            reclaimed: 0.,
            used: format!("{:.1} / {:.1} GiB used", used / GIB, total / GIB),
            parts: parts([
                (4, experts, format!("Experts {:.1} GiB", experts / GIB)),
                (2, kv, format!("KV {:.1} GiB", kv / GIB)),
                (0, used - kv - experts, format!("{label} {:.1} GiB", (used - kv - experts) / GIB)),
                (3, total - used, format!("Free {:.1} GiB", (total - used) / GIB)),
            ]),
        });
    };
    for (i, g) in list(&hw["gpus"]).iter().enumerate() {
        let short = format!("GPU {}", g["index"].as_u64().unwrap_or(i as u64));
        let name = list(&frame["hardware_static"]["gpus"])
            .iter()
            .find(|r| g["index"].is_number() && r["index"] == g["index"])
            .and_then(|r| r["name"].as_str())
            .or_else(|| g["name"].as_str())
            .unwrap_or(&short)
            .trim_start_matches("NVIDIA ")
            .trim_start_matches("GeForce ")
            .to_owned();
        add(name, short, &g["mem_used"], &g["mem_total"], &g["vram_parts"]);
    }
    add("System RAM".into(), "RAM".into(), &hw["ram_used"], &hw["ram_total"], &V::Null);
    rows
}

fn live_usage(frame: &V, cx: &Cx) -> Div {
    let rows = live_devices(frame);
    col()
        .gap(px(12.))
        .flex_none()
        .measure("fit-live-memory", cx)
        .when(!rows.is_empty(), |d| d.child(word("Current memory · all processes", 13., SOFT)))
        .children(rows.iter().enumerate().map(|(i, d)| full_row(d, false, false, i == 0, cx)))
}

fn uncertain_restart(a: &V, reason: &str, cx: &Cx) -> Div {
    let raw = SharedString::from(why_line(a));
    col()
        .flex_none()
        .gap(px(4.))
        .measure("fit-uncertain", cx)
        .child(
            row()
                .gap(px(8.))
                .items_center()
                .child(steps::status_hexagon(WARN))
                .child(word("Restart estimate unavailable", 14., FG).font_family("BasaltSemibold"))
                .id("fit-raw-reason")
                .tooltip(move |_, cx| cx.new(|_| Tip(raw.clone())).into()),
        )
        .child(word(reason.to_owned(), 13., SOFT))
}

/// The KV table's rows: the KV format, the longest context that starts, and the longest that keeps every expert on the
/// cards. The last column is left out when no format can: a column of "None" says nothing the verdict has not said.
fn kv_rows(m: &V) -> Vec<Vec<String>> {
    let Some(rows) = m["largest_context"].as_object() else {
        return vec![];
    };
    let len = |limits: &V, k: &str, fallback: &str| {
        if number(&limits[k]) > 0. { context(number(&limits[k])) } else { fallback.into() }
    };
    let all_on_cards = rows.values().any(|limits| number(&limits["fits"]) > 0.);
    let mut table = vec![{
        let mut head = vec!["KV cache".to_owned(), "Longest context".into()];
        if all_on_cards {
            head.push("All on the cards".into())
        }
        head
    }];
    for (kv, limits) in rows {
        let mut line = vec![kv.clone(), len(limits, "starts", "Does not start")];
        if all_on_cards {
            line.push(len(limits, "fits", "None"))
        }
        table.push(line)
    }
    table
}
fn kv_table(m: &V) -> Div {
    let table = kv_rows(m);
    let wide = table.first().is_some_and(|head| head.len() > 2);
    let widths = if wide { vec![83., 124.5, 121.] } else { vec![83., 245.5] };
    let mut d = col().flex_none().w(px(328.5));
    for (n, line) in table.into_iter().enumerate() {
        let current = n > 0 && m["kv"] == *line[0];
        let color = if n == 0 {
            DIM
        } else if current {
            FG
        } else {
            SOFT
        };
        d = d.child(row().flex_none().children(line.into_iter().enumerate().map(|(i, s)| {
            word(s, 13., color).w(px(widths[i])).when(n == 0, |d| d.pb(px(6.))).when(n > 0, |d| d.py(px(3.)))
        })));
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
        if let Some(reason) = restart_warning(a) {
            return body
                .child(uncertain_restart(a, reason, cx))
                .child(live_usage(&self.s.frame, cx))
                .when(pending, |v| v.opacity(0.6));
        }
        let (name, color, detail) = preview_verdict(a);

        let head = col()
            .gap(px(3.))
            .flex_none()
            .measure("ms-verdict", cx)
            .child(
                row()
                    .gap(px(9.))
                    .child(steps::status_hexagon(color))
                    .child(word(name, 15., FG).font_family("BasaltSemibold")),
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
        if !pending {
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
        let version = s.modal.as_deref() == Some(basalt_desktop::versions::MODAL);
        let (id, plan) = if version {
            (s.versions.model.as_str(), s.versions.answers.get(&s.versions.chosen))
        } else {
            let id = text(s.data("fit-model"));
            (id, s.plans.answers.get(id))
        };
        let a = plan.unwrap_or(&V::Null);
        let m = &a["memory"];
        let mut title = s.catalog(id)["name"].as_str().unwrap_or(id).to_owned();
        if version {
            title.push_str(&format!(" · {}", s.version_name(id, &s.versions.chosen)));
        }
        let head = dialog_header(title, "fit-close", dismiss_dialog, cx).measure("fit-heading", cx);
        let card = dialog_card()
            .w(px(720.))
            .gap(px(16.))
            .max_h(window.viewport_size().height * 0.9)
            .measure("fit-dialog", cx)
            .on_mouse_down_out(cx.listener(|ui, _, w, cx| {
                dismiss_dialog(&mut ui.s);
                ui.sync(w, cx)
            }))
            .child(head);
        let content = scroll("fit-details-scroll").flex_initial().gap(px(16.));
        let running = !version && s.is_running(id);
        let content = content.when(running, |d| {
            d.child(word(live_summary(&s.frame), 15., GREEN).measure("fit-running", cx)).child(live_usage(&s.frame, cx))
        });
        if !m.is_object() {
            return dialog_layer(card.child(content));
        }
        if let Some(reason) = restart_warning(a) {
            return dialog_layer(card.child(content.child(uncertain_restart(a, reason, cx))));
        }
        let (_, mut verdict, color) = model_list::fit_description(a);
        if running {
            verdict = format!("Restart estimate · {verdict}");
        }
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
        let own = !version
            && s.local_pack(id).is_some_and(|p| {
                basalt_desktop::entry::config(text(&s.config["text"])).is_ok_and(|cfg| {
                    list(&cfg["models"]).iter().any(|entry| s.inventory_path(entry) == p["path"].as_str())
                })
            });
        let mut how = vec![if own {
            "this model's settings".into()
        } else if a["setup"] == true {
            "the recommended setup".into()
        } else {
            "the proposed settings".into()
        }];
        if let Some(kv) = a["entry"]["kv"].as_str() {
            how.push(format!("{kv} KV"));
        }
        if let Some(layout) = layout(s, a) {
            how.push(layout);
        }
        let size = context(number(&m["context"]));
        how.push(if own || a["setup"] == true {
            format!("{size} context")
        } else {
            format!("{size} with {} KV", text(&m["kv"]))
        });
        if a["reduced"].is_object() {
            how.push(format!("shortened from {} to fit with a margin", context(number(&a["reduced"]["from"]))));
        }
        if a["from"] == "stub" {
            how.push("planned from the pack's header before it is downloaded".into())
        }
        let content = content
            .child(
                row()
                    .flex_none()
                    .gap(px(8.))
                    .measure("fit-verdict", cx)
                    .child(steps::status_hexagon(color))
                    .child(word(verdict, 15., FG).font_family("BasaltSemibold")),
            )
            .when(m["verdict"] == "no", |v| v.child(note(why_line(a))))
            .child(split)
            .when(packs::reads_ssd(a), |v| {
                let at = model_list::experts_line(a).unwrap_or_default();
                v.child(note(format!("Experts past the cards: {at}.")).measure("fit-ssd", cx))
            })
            .child(kv_table(m).measure("fit-kv", cx))
            .child(note(format!("Planned before a start, from {}. Nothing is loaded.", how.join(", "))));
        dialog_layer(card.child(content))
    }
}
/// Which cards the plan uses and how, in words: "one card", "split across 2 cards", "peer across 2 cards". Said only
/// on a machine with more than one card, where the choice exists.
fn layout(s: &State, a: &V) -> Option<String> {
    if list(&s.hardware["gpus"]).len() < 2 {
        return None;
    }
    let cards = list(&a["memory"]["cards"]).len();
    Some(match text(&a["entry"]["gpu-mode"]) {
        mode @ ("split" | "peer") if cards > 1 => format!("{mode} across {cards} cards"),
        _ => "one card".into(),
    })
}
fn why_line(a: &V) -> String {
    if let Some(reason) = a["memory"]["why"].as_str().filter(|v| !v.is_empty()) {
        return reason.to_owned();
    }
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
#[cfg(test)]
mod tests {
    use super::{
        GIB, State, V, devices, experts_in_vram, json, kv_rows, layout, live_devices, live_summary, preview_verdict,
    };
    #[test]
    fn the_plan_detail_names_the_layout_on_a_machine_with_several_cards() {
        let mut s = State::default();
        let plan =
            |mode: &str, cards: usize| json!({"entry":{"gpu-mode":mode},"memory":{"cards":vec![json!({}); cards]}});
        assert_eq!(layout(&s, &plan("peer", 2)), None, "one card or none: nothing to choose");
        s.hardware = json!({"gpus":[{"index":0},{"index":1}]});
        assert_eq!(layout(&s, &plan("peer", 2)).as_deref(), Some("peer across 2 cards"));
        assert_eq!(layout(&s, &plan("split", 2)).as_deref(), Some("split across 2 cards"));
        assert_eq!(layout(&s, &plan("", 1)).as_deref(), Some("one card"));
    }
    #[test]
    fn active_numbers_come_from_live_memory_and_not_the_startup_plan() {
        let frame = json!({"engine":{"kv":"int8","context":262144},
            "hardware_static":{"gpus":[{"index":3,"name":"GPU A"},{"index":1,"name":"GPU B"}]},
            "hardware":{"gpus":[{"index":1,"mem_total":8.*GIB,"mem_used":7.*GIB,"vram_parts":{"experts":3.*GIB,"kv":GIB}},
                {"index":3,"mem_total":0,"mem_used":12}],"ram_total":48.*GIB,"ram_used":40.*GIB}});
        assert_eq!(live_summary(&frame), "Running · INT8 KV · 262,144 token context");
        let rows = live_devices(&frame);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].name, "GPU B");
        assert_eq!(rows[0].used, "7.0 / 8.0 GiB used");
        assert_eq!(rows[1].used, "40.0 / 48.0 GiB used");
        for r in rows {
            assert_eq!(r.parts.iter().map(|p| p.bytes).sum::<f64>(), r.total);
        }
        assert!(live_devices(&V::Null).is_empty());
        assert_eq!(live_summary(&V::Null), "Running");
    }
    #[test]
    fn the_kv_table_has_no_column_that_is_none_all_the_way_down() {
        let m = json!({"kv":"int8","largest_context":{"fp16":{"starts":131072,"fits":0},"int8":{"starts":262144,"fits":0}}});
        let table = kv_rows(&m);
        assert!(table.iter().all(|r| r.len() == 2), "{table:?}");
        assert_eq!(table[1], ["fp16", "128K"]);
        let m = json!({"kv":"int8","largest_context":{"fp16":{"starts":131072,"fits":0},"int8":{"starts":262144,"fits":65536}}});
        let table = kv_rows(&m);
        assert_eq!(table[0], ["KV cache", "Longest context", "All on the cards"]);
        assert_eq!(table[1], ["fp16", "128K", "None"]);
        assert_eq!(table[2], ["int8", "256K", "64K"]);
    }
    #[test]
    fn the_experts_line_counts_what_the_bars_show_and_says_what_changes_when_full() {
        let m =
            json!({"experts":{"total":10000},"cards":[{"experts":{"count":6800,"full":300}}],"host":{"experts":9700}});
        assert_eq!(experts_in_vram(&m), "68% in VRAM · 3% when the context is full");
        let steady = json!({"experts":{"total":100},"cards":[{"experts":{"count":40,"full":40}},{"experts":{"count":20,"full":20}}]});
        assert_eq!(experts_in_vram(&steady), "60% in VRAM");
    }
    #[test]
    fn model_settings_name_the_ssd_too() {
        let plan = |ram: u64| {
            json!({"error":"","memory":{"verdict":"ram","experts":{"total":100,"bytes":200e9},
            "cards":[{"experts":{"count":10,"full":10}}],
            "host":{"experts":90,"expert_bytes":ram,"total":ram,"available":118000000000u64}}})
        };
        let (word, _, detail) = preview_verdict(&plan(106_000_000_000));
        assert_eq!((word, detail.as_str()), ("Reads from SSD", "106 GB in RAM · 74 GB from SSD"));
        // the engine says it starts and counts every expert off the cards in RAM: all held, though it is more than is free
        assert_eq!(preview_verdict(&plan(180_000_000_000)).0, "Experts in RAM");
    }
    #[test]
    fn the_ram_row_says_it_needs_the_experts_and_how_much_is_free() {
        let a =
            json!({"memory":{"cards":[],"host":{"total":19327352832u64,"available":114890375168u64,"expert_bytes":0}}});
        assert_eq!(devices(&a, false).last().unwrap().used, "needs 18 GB · 107 GB free");
        assert_eq!(devices(&a, true).last().unwrap().used, "needs 18.0 GB · 107 GB free");
    }
}

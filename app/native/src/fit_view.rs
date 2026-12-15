use super::{shell::*, *};
use basalt_desktop::fit::{card_name, context, memory_size, verdict};

fn bar(name: String, used: String, capacity: f64, parts: &[(&str, f64, u32)]) -> Div {
    let segments: Vec<_> = parts.iter().filter(|(_, n, _)| *n > 0.).collect();
    col()
        .flex_none()
        .gap(px(6.))
        .child(row().justify_between().child(label(name, 15., FG)).child(label(used, 14., SOFT)))
        .child(row().w_full().overflow_hidden().rounded(px(3.)).bg(rgb(BG)).h(px(16.)).children(segments.iter().map(
            |(_, n, color)| {
                div().h_full().flex_none().bg(rgb(*color)).w(relative((n / capacity.max(1.)).clamp(0., 1.) as f32))
            },
        )))
        .child(row().w_full().flex_wrap().gap(px(10.)).children(segments.iter().map(|(key, n, color)| {
            row().gap(px(5.)).child(div().size(px(9.)).bg(rgb(*color))).child(label(
                format!("{key} {}", memory_size(*n)),
                12.,
                SOFT,
            ))
        })))
}
fn gpu(plan: &V, c: &V) -> Div {
    let free = number(&c["free"]);
    let total = number(&c["total"]);
    let used = number(&c["used"]);
    let reserve = number(&c["reserve"]);
    let left = free - used - reserve;
    let detail = if left < 0. {
        format!("Over by {}", memory_size(-left))
    } else {
        format!("{} of {}", memory_size(used), memory_size(total))
    };
    bar(
        card_name(plan, c),
        detail,
        total,
        &[
            ("In use", total - free, 0x3a3c42),
            ("Model", number(&c["weights"]), 0x8b8f99),
            ("KV", number(&c["kv"]["bytes"]), 0x5b8def),
            ("Workspace", number(&c["workspace"]) + number(&c["runtime"]) + number(&c["vision"]), 0x55585f),
            ("Experts", number(&c["experts"]["bytes"]), 0xe07a3f),
            ("Kept free", reserve, 0x2b2d32),
        ],
    )
}
fn status(plan: &V) -> u32 {
    match text(&plan["memory"]["verdict"]) {
        "no" => RED,
        "fits" => GREEN,
        "ram" => ACCENT,
        _ => SOFT,
    }
}
fn kv_row(name: String, starts: String, fits: String, color: u32) -> Div {
    row().flex_none().children([name, starts, fits].into_iter().map(|v| label(v, 13., color).flex_1()))
}
impl Desktop {
    pub fn fit_cell(&self, id: &str, cx: &Cx) -> Div {
        let Some(plan) = self.s.plans.answers.get(id) else {
            return label("Measuring…", 13., SOFT);
        };
        let id = id.to_owned();
        div().child(action(
            cx,
            SharedString::from(format!("fit/{id}")),
            label(verdict(plan), 13., status(plan)).p(px(6.)).rounded_md().hover(|d| d.bg(rgb(HOVER))),
            move |s| s.show_fit(&id),
        ))
    }
    pub fn fit_dialog(&self) -> (String, Div) {
        let s = &self.s;
        let id = text(s.data("fit-model"));
        let plan = s.plans.answers.get(id).unwrap_or(&V::Null);
        let title = s.catalog(id)["name"].as_str().unwrap_or(id).to_owned();
        (title, Self::plan_panel(plan))
    }
    pub fn plan_panel(plan: &V) -> Div {
        let m = &plan["memory"];
        let mut body = scroll("fit-plans").flex_initial().max_h(px(410.)).gap(px(14.)).child(label(
            verdict(plan),
            16.,
            status(plan),
        ));
        if !m.is_object() {
            let reason = ["error", "reason", "update"]
                .into_iter()
                .map(|key| text(&plan[key]))
                .find(|v| !v.is_empty())
                .unwrap_or("No memory plan is available for this pack.");
            return col().child(body.child(label(reason.to_owned(), 14., SOFT)));
        }
        if !text(&m["why"]).is_empty() {
            body = body.child(label(text(&m["why"]).to_owned(), 14., SOFT));
        }
        body = body.children(list(&m["cards"]).iter().map(|c| gpu(plan, c)));
        let h = &m["host"];
        let total = number(&h["total"]);
        let free = number(&h["available"]);
        if total > 0. {
            body = body.child(bar(
                "System RAM".into(),
                format!("{} of {} free", memory_size(total), memory_size(free)),
                free.max(total),
                &[
                    (
                        if number(&h["experts"]) > 0. { "Experts" } else { "Expert copy" },
                        number(&h["expert_bytes"]),
                        0xe07a3f,
                    ),
                    ("N-gram table", number(&h["ple"]), 0xa58bd6),
                    ("Buffers", number(&h["pinned"]), 0x55585f),
                ],
            ));
        }
        let reclaimed: f64 = list(&m["cards"]).iter().map(|c| number(&c["reclaimed"])).sum();
        if reclaimed > 0. {
            body = body.child(label(
                format!("Counts the {} the running model frees on restart.", memory_size(reclaimed)),
                13.,
                SOFT,
            ));
        }
        if let Some(kvs) = m["largest_context"].as_object() {
            body = body.child(kv_row("KV cache".into(), "Longest context".into(), "All on the cards".into(), SOFT));
            for (kv, v) in kvs {
                let word =
                    |key: &str, empty: &str| if number(&v[key]) > 0. { context(number(&v[key])) } else { empty.into() };
                body = body.child(kv_row(
                    kv.clone(),
                    word("starts", "Does not start"),
                    word("fits", "None"),
                    if m["kv"] == *kv { FG } else { SOFT },
                ));
            }
        }
        let source = if plan["from"] == "stub" {
            "the pack header"
        } else if plan["setup"] == true {
            "the recommended setup"
        } else {
            "the installed pack"
        };
        col().child(body.child(label(
            format!(
                "The engine planned this start from {source} with {} KV. No model memory was allocated.",
                text(&m["kv"])
            ),
            13.,
            SOFT,
        )))
    }
}

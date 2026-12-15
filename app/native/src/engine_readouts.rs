use super::*;
use basalt_desktop::engine::{rates, series, tiers};
use chrono::{Local, TimeZone};

fn short(n: f64) -> String {
    if n >= 1e6 {
        format!("{:.2}M", n / 1e6)
    } else if n >= 1000. {
        let places = if n < 1e4 {
            2
        } else if n < 1e5 {
            1
        } else {
            0
        };
        format!("{:.*}K", places, n / 1000.)
    } else if n < 10. && n.fract() != 0. {
        format!("{n:.1}")
    } else {
        n.round().to_string()
    }
}
pub(super) fn grouped(n: f64) -> String {
    let digits = (n.round() as u64).to_string();
    let mut s = String::new();
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            s.push(',');
        }
        s.push(d);
    }
    s
}

fn spark(values: Vec<f64>) -> Option<AnyElement> {
    if values.len() < 2 {
        return None;
    }
    Some(
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let lo = values.iter().copied().fold(f64::INFINITY, f64::min);
                let hi = values.iter().copied().fold(0., f64::max);
                let points: Vec<_> = values
                    .iter()
                    .enumerate()
                    .map(|(i, v)| {
                        let y = if hi == lo { 0.5 } else { (hi - v) / (hi - lo) };
                        bounds.origin
                            + point(
                                bounds.size.width * (i as f32 / (values.len() - 1) as f32),
                                px(3.) + (bounds.size.height - px(6.)) * y as f32,
                            )
                    })
                    .collect();
                steps::stroke(window, &points, 1.6, rgb(ACCENT), false);
            },
        )
        .h(px(28.))
        .w_full()
        .flex_none()
        .into_any_element(),
    )
}
fn bar(fraction: f64) -> AnyElement {
    div()
        .w_full()
        .h(px(3.))
        .flex_none()
        .bg(rgb(SELECTED))
        .child(div().h_full().w(relative(fraction.clamp(0., 1.) as f32)).bg(rgb(ACCENT)))
        .into_any_element()
}

struct Stat {
    title: &'static str,
    value: String,
    unit: &'static str,
    detail: String,
    foot: Option<AnyElement>,
}
impl Stat {
    fn render(self, width: f32, index: usize, cx: &Cx) -> Div {
        let size = ((width - 36.) * 0.15).clamp(1., 32.);
        let mut content = col()
            .w(px(width))
            .px(px(18.))
            .pt(px(14.))
            .flex_none()
            .child(label(self.title, 13., SOFT).line_height(px(20.15)).whitespace_nowrap());
        if !self.value.is_empty() {
            content = content.child(
                row()
                    .items_baseline()
                    .overflow_hidden()
                    .mt(px(2.))
                    .gap(px(4.))
                    .h(px(size * 1.15))
                    .child(
                        label(self.value, size, INK)
                            .line_height(px(size * 1.15))
                            .font_family("BasaltDisplay")
                            .flex_none(),
                    )
                    .child(label(self.unit, 14., SOFT).font_family("BasaltMedium").line_height(px(18.)).flex_none()),
            );
        }
        if !self.detail.is_empty() {
            content = content.child(
                row()
                    .w(px((width - 36.).max(0.)))
                    .h(px(20.15))
                    .mt(px(2.))
                    .measure(format!("engine-detail-{index}"), cx)
                    .child(ellipsized(self.detail, "Geist", 13., DIM)),
            );
        }
        col()
            .w(px(width))
            .min_w_0()
            .flex_none()
            .rounded(px(10.))
            .bg(rgb(CARD))
            .overflow_hidden()
            .measure(format!("engine-stat-{index}"), cx)
            .child(content.pb(px(if self.foot.is_some() { 12. } else { 14. })))
            .justify_between()
            .children(self.foot)
    }
}

pub(super) fn summary(f: &V, width: f32, cx: &Cx) -> Div {
    let (writing, reading) = rates(f);
    let best = number(&f["best"]["decode"]["tok_s"]);
    let mut dec = if writing <= 0. {
        "No reply yet"
    } else if number(&f["live"]["tok_s"]) > 0. {
        "Writing now"
    } else {
        "Last reply"
    }
    .to_owned();
    if best > 0. && writing > 0. {
        dec.push_str(&format!(" · best {}", short(best)));
    }
    let reqs = list(&f["requests"]);
    let prompt = reqs
        .iter()
        .find(|r| number(&r["prompt_ms"]) > 0. && number(&r["prompt_tokens"]) - number(&r["reused"]) >= 512.);
    let pre = if reading <= 0. {
        "No prompt yet".into()
    } else if let Some(r) = prompt {
        format!("Last long prompt, {} tokens", grouped(number(&r["prompt_tokens"])))
    } else if let Some(r) = reqs.first().filter(|r| number(&r["prompt_tokens"]) > 0.) {
        format!("Last prompt, {} tokens", grouped(number(&r["prompt_tokens"])))
    } else {
        String::new()
    };
    let speed = |title, rate, detail, read| Stat {
        title,
        value: if rate > 0. { short(rate) } else { String::new() },
        unit: "tok/s",
        detail,
        foot: spark(series(f, read)),
    };
    let third = if let Some([gpu, peer, cpu, disk]) = tiers(f) {
        let rest = [(peer, "on the second card"), (cpu, "in RAM"), (disk, "on disk")]
            .into_iter()
            .filter(|(n, _)| *n > 0.)
            .map(|(n, place)| format!("{:.1}% {place}", 100. * n))
            .collect::<Vec<_>>();
        Stat {
            title: "Experts in VRAM",
            value: if gpu >= 0.9995 { "100".into() } else { format!("{:.1}", gpu * 100.) },
            unit: "%",
            detail: if rest.is_empty() { "None in RAM".into() } else { rest.join(" · ") },
            foot: Some(bar(gpu)),
        }
    } else {
        let gpu = number(&f["engine"]["gpu_weight_bytes"]);
        let host = number(&f["engine"]["host_weight_bytes"]);
        let gib = |n: f64| format!("{:.1}", n / 1073741824.);
        Stat {
            title: "Weights in VRAM",
            value: if gpu > 0. { gib(gpu) } else { String::new() },
            unit: "GiB",
            detail: if host > 0. {
                format!("{} GiB in RAM", gib(host))
            } else if gpu > 0. {
                "None in RAM".into()
            } else {
                "Not reported yet".into()
            },
            foot: (gpu > 0.).then(|| bar(gpu / (gpu + host))),
        }
    };
    let columns = ((width + 8.) / 188.).floor().clamp(1., 3.);
    let w = (width + 8.) / columns - 8.;
    div().flex().w_full().flex_none().flex_wrap().gap(px(8.)).mb(px(24.)).measure("engine-stats", cx).children(
        [speed("Writing", writing, dec, false), speed("Reading", reading, pre, true), third]
            .into_iter()
            .enumerate()
            .map(|(i, v)| v.render(w, i, cx)),
    )
}

fn cells(r: &V) -> [String; 7] {
    let time = r["time"]
        .as_f64()
        .and_then(|t| Local.timestamp_opt(t as i64, 0).single())
        .map(|t| t.format("%H:%M").to_string())
        .unwrap_or_default();
    let kind = text(&r["path"])
        .trim_start_matches("/v1/")
        .replace("chat/completions", "Chat")
        .replace("completions", "Completion");
    let amount = |key: &str, unit: &str| r[key].as_f64().map(|n| format!("{} {unit}", grouped(n))).unwrap_or_default();
    let share = |key: &str, total: &str, unit: &str| {
        if number(&r[total]) > 0. && (key != "reused" || number(&r[key]) > 0.) {
            format!("{}% {unit}", (number(&r[key]) * 100. / number(&r[total])).round())
        } else {
            String::new()
        }
    };
    [
        time,
        kind,
        amount("prompt_tokens", "in"),
        amount("output_tokens", "out"),
        r["decode_tok_s"].as_f64().map(|n| format!("{} tok/s", n.round())).unwrap_or_default(),
        share("reused", "prompt_tokens", "cached"),
        share("drafts_accepted", "drafts_offered", "drafts kept"),
    ]
}

pub(super) fn requests(f: &V, width: f32, window: &Window, cx: &Cx) -> Div {
    let records: Vec<_> = list(&f["requests"]).iter().take(8).map(cells).collect();
    let body = col().flex_none().child(heading("Recent requests", false));
    if records.is_empty() {
        return body.child(
            label("No request yet. Send one from a chat.", 14., DIM)
                .line_height(px(21.7))
                .py(px(12.))
                .measure("engine-no-requests", cx),
        );
    }
    let mut columns = vec![];
    for (i, threshold) in [0., 0., 500., 500., 0., 600., 700.].into_iter().enumerate() {
        if width <= threshold {
            continue;
        }
        let natural = records
            .iter()
            .map(|cells| {
                let cell = &cells[i];
                let mut style = window.text_style().to_run(cell.len());
                style.font = font("Geist");
                let line = window.text_system().shape_line(cell.clone().into(), px(14.), &[style], None);
                f32::from(line.width)
            })
            .fold(0., f32::max);
        columns.push((i, natural + 36.));
    }
    let total = columns.iter().map(|c| c.1).sum::<f32>();
    body.child(col().py(px(6.)).gap(px(6.)).flex_none().measure("engine-requests", cx).children(
        records.into_iter().enumerate().map(|(n, record)| {
            row()
                .bg(rgb(CARD))
                .rounded(px(8.))
                .h(px(41.7))
                .flex_none()
                .measure(format!("engine-request-{n}"), cx)
                .children(columns.iter().enumerate().map(|(j, &(i, natural))| {
                    let align = j + 1 == columns.len();
                    label(record[i].clone(), 14., if i == 0 { SOFT } else { INK })
                        .line_height(px(21.7))
                        .w(relative(natural / total))
                        .px(px(18.))
                        .truncate()
                        .when(align, |d| d.text_right())
                }))
        }),
    ))
}

#[cfg(test)]
mod tests {
    use super::{cells, grouped, short};
    use serde_json::json;
    #[test]
    fn rates_and_request_counts_match_electron() {
        assert_eq!(short(7680.), "7.68K");
        assert_eq!(short(32_700.), "32.7K");
        assert_eq!(short(1_050_000.), "1.05M");
        assert_eq!(grouped(1_048_576.), "1,048,576");
        let c = cells(
            &json!({"path":"/v1/chat/completions","prompt_tokens":8192,"reused":2048,"drafts_offered":4,"drafts_accepted":3}),
        );
        assert_eq!(&c[1..], ["Chat", "8,192 in", "", "", "25% cached", "75% drafts kept"]);
    }
}

use super::*;
use basalt_desktop::engine::{experts_held, rates, slot_busy as busy, tiers};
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
struct Stat {
    title: &'static str,
    value: String,
    unit: &'static str,
    detail: String,
}
impl Stat {
    fn render(self, width: f32, index: usize, selected: usize, cx: &Cx) -> Stateful<Div> {
        let size = (width * 0.16).clamp(18., 32.);
        let on = selected == index;
        // the figure picks what the graph shows, so it looks like a button: lit under the pointer and while picked
        let group = SharedString::from(format!("engine-stat-{index}"));
        let back = div()
            .absolute()
            .top(px(-7.))
            .bottom(px(-5.))
            .left(px(-9.))
            .right(px(5.))
            .rounded(px(7.))
            .when(on, |d| d.bg(rgb(SELECTED)))
            .group_hover(group.clone(), |d| d.bg(rgb(HOVER)));
        let face = col()
            .relative()
            .group(group)
            .w(px(width))
            .min_w_0()
            .flex_none()
            .gap(px(3.))
            .pr(px(8.))
            .when(index < 2, |d| d.border_r_1().border_color(rgb(0x292a2d)))
            .measure(format!("engine-stat-{index}"), cx)
            .child(back)
            .child(
                row()
                    .gap(px(7.))
                    .child(div().w(px(12.)).h(px(3.)).rounded(px(1.)).bg(rgb(if on { ACCENT } else { 0x484a50 })))
                    .child(label(self.title, 13., if on { INK } else { SOFT }).truncate()),
            )
            .child(
                row()
                    .items_baseline()
                    .gap(px(5.))
                    .child(
                        label(if self.value.is_empty() { "—".to_string() } else { self.value }, size, INK)
                            .line_height(px(size * 1.2))
                            .font_family("BasaltDisplay"),
                    )
                    .child(label(self.unit, 13., SOFT)),
            )
            .child(row().h(px(20.)).measure(format!("engine-detail-{index}"), cx).child(ellipsized(
                self.detail,
                "Geist",
                13.,
                DIM,
            )));
        action(cx, ("metric", index), face, move |s| {
            s.cache.insert("metric".into(), json!(index));
        })
    }
}

/// What sits under the Writing rate. The engine's best is the fastest finished reply of some length, a single
/// request's own rate; the live rate is the last seconds summed over the pool, and the last reply may be a short
/// one. Either can pass it, and then it is no longer the best of anything shown, so it is left out.
fn writing_detail(f: &V, writing: f64) -> String {
    let best = number(&f["best"]["decode"]["tok_s"]);
    let mut dec = if writing <= 0. {
        "No reply yet"
    } else if number(&f["live"]["tok_s"]) > 0. {
        "Writing now"
    } else {
        "Last reply"
    }
    .to_owned();
    if best > 0. && writing > 0. && writing <= best {
        dec.push_str(&format!(" · best {}", short(best)));
    }
    dec
}

/// Where the loaded model's experts are, or its weights when it has none.
fn placement(s: &State) -> Stat {
    let f = &s.frame;
    if s.nothing_loaded() {
        return Stat {
            title: "Weights in VRAM",
            value: String::new(),
            unit: "GiB",
            detail: "Choose a model below".into(),
        };
    }
    if let Some([gpu, peer, cpu, disk]) = tiers(f) {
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
        }
    } else if let Some((held, total)) = experts_held(f) {
        Stat {
            title: "Experts in VRAM",
            value: format!("{:.1}", 100. * held / total),
            unit: "%",
            detail: format!("{} of {} held", grouped(held), grouped(total)),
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
        }
    }
}

pub(super) fn summary(s: &State, width: f32, cx: &Cx) -> Div {
    let f = &s.frame;
    let (writing, reading) = rates(f);
    let dec = writing_detail(f, writing);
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
    let speed = |title, rate, detail| Stat {
        title,
        value: if rate > 0. { short(rate) } else { String::new() },
        unit: "tok/s",
        detail,
    };
    let third = placement(s);
    let index = s.data("metric").as_u64().unwrap_or(0).min(2) as usize;
    let gap = if width > 680. { 22. } else { 10. };
    let w = if width > 730. { (width - 184.) / 3. - gap } else { (width - 2. * gap) / 3. };
    let range = s.data("graph-minutes").as_i64().unwrap_or(1);
    // with room for both the map sits beside the graph, under the experts' own figure; without, a switch picks one
    let has_map = super::experts::has_map(f);
    let both = has_map && width > 730.;
    let map_only = has_map && !both && s.data("expert-map") == true;
    let mut controls = row().flex_none().gap(px(3.));
    if has_map && !both {
        for (word, on) in [("Graph", false), ("Map", true)] {
            controls = controls.child(action(
                cx,
                ("engine-view", on as usize),
                label(word, 13., if map_only == on { INK } else { SOFT })
                    .line_height(px(26.))
                    .px(px(9.))
                    .rounded(px(5.))
                    .when(map_only == on, |d| d.bg(rgb(0x25262a)))
                    .hover(|d| d.bg(rgb(HOVER)))
                    .measure(format!("engine-view-{word}"), cx),
                move |s| {
                    s.cache.insert("expert-map".into(), json!(on));
                },
            ));
        }
        controls = controls.child(div().flex_1());
    }
    for (i, min) in [1, 5, 15].into_iter().enumerate() {
        controls = controls.child(action(
            cx,
            ("range", i),
            label(format!("{min}m"), 13., if range == min { INK } else { SOFT })
                .line_height(px(26.))
                .px(px(9.))
                .rounded(px(5.))
                .when(range == min, |d| d.bg(rgb(0x25262a)))
                .hover(|d| d.bg(rgb(HOVER))),
            move |s| {
                s.cache.insert("graph-minutes".into(), json!(min));
            },
        ));
    }
    let (symbol, title) = if s.history.paused() { ("play", "Resume graph") } else { ("pause", "Pause graph") };
    controls = controls.child(icon_button(cx, "pause-graph", symbol, title, |s| s.history.toggle()).size(px(26.)));
    let stats = [speed("Writing", writing, dec), speed("Reading", reading, pre), third];
    let unit = stats[index].unit;
    let name = format!("{}, {unit}", stats[index].title);
    let metrics = row()
        .flex_none()
        .gap(px(gap))
        .measure("engine-stats", cx)
        .children(stats.into_iter().enumerate().map(|(i, v)| v.render(w, i, index, cx)));
    let top = if width > 730. {
        row().items_start().justify_between().child(metrics).child(controls)
    } else {
        col().gap(px(10.)).child(metrics).child(row().justify_end().child(controls.when(has_map, |d| d.w_full())))
    };
    let plot = |height: f32| {
        col()
            .w_full()
            .child(label(name, 12., SOFT).line_height(px(18.)).measure("engine-chart-name", cx))
            .child(super::chart::plot(s, index, range * 60, unit, height - 18., cx))
    };
    let view = if both {
        row()
            .items_start()
            .gap(px(gap))
            .child(div().w(px(2. * w + gap)).flex_none().child(plot(191.)))
            .child(super::experts::map(s, 191., cx))
    } else if map_only {
        row().child(super::experts::map(s, 191., cx))
    } else {
        row().child(plot(169.))
    };
    col().flex_none().gap(px(15.)).child(top).child(view)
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

pub(super) fn activity(s: &State, width: f32, compact: bool, cx: &Cx) -> Div {
    let slots = list(&s.frame["slots"]);
    let active = slots.iter().filter(|v| busy(v)).count();
    let title = row().justify_between().child(pages::section_title(if compact { "Activity" } else { "Slots" }));
    let mut body = rows().child(if compact {
        title.child(pages::tab_link(
            cx,
            "view-requests",
            format!("{active} of {} slots busy", slots.len()),
            ServerTab::Requests,
        ))
    } else {
        title.child(label(format!("{active} of {} busy", slots.len()), 13., SOFT))
    });
    if compact && active == 0 {
        body = body.child(settings_view::empty("No active requests."))
    }
    for (i, slot) in
        slots.iter().enumerate().filter(|(_, v)| !compact || busy(v)).take(if compact { 1 } else { usize::MAX })
    {
        let id = format!("Slot {}", slot["id"].as_u64().unwrap_or(i as u64) + 1);
        let name = if busy(slot) && s.chat.streaming && !s.chat.title.is_empty() {
            s.chat.title.clone()
        } else if busy(slot) {
            if compact { id.clone() } else { "Processing".into() }
        } else {
            "Available".into()
        };
        let speed = number(&slot["tok_s"]);
        let state = if slot["state"] == "prefill" { "Reading" } else { "Writing" };
        let status = row().gap(px(5.)).child(label(state, 13., GREEN)).child(label(
            format!("· {} tokens", short(number(&slot["ctx_used"]))),
            13.,
            SOFT,
        ));
        let mut entry = info_row().measure(format!("engine-slot-{i}"), cx);
        let color = if busy(slot) { INK } else { DIM };
        if compact {
            entry = entry.child(
                col()
                    .flex_1()
                    .min_w_0()
                    .child(row().w_full().child(ellipsized(name, "Geist", 14., color)))
                    .child(status),
            )
        } else {
            entry = entry.child(fact(id, SOFT).w(px(64.))).child(fact(name, color).min_w_0().flex_1());
            if busy(slot) {
                entry = entry.child(status)
            }
        }
        let face = entry
            .when(speed > 0., |d| d.child(fact(format!("{speed:.0} tok/s"), INK)))
            .hover(|d| d.bg(rgba(0xffffff05)));
        let index = slot["id"].as_u64().unwrap_or(i as u64);
        body = body.child(action(cx, ("inspect-slot", i), face, move |s| {
            s.cache.insert("slot-index".into(), json!(index));
            s.modal = Some("slot-info".into());
        }));
    }
    if !compact {
        body = body.child(
            row().mt(px(30.)).justify_between().child(pages::section_title("Recent requests")).child(pages::selection(
                s,
                cx,
                "request-filter",
                &["All", "Chat", "Completion"],
            )),
        );
    }
    let filter = text(s.data("request-filter"));
    let records = list(&s.frame["requests"])
        .iter()
        .map(cells)
        .filter(|v| compact || matches!(filter, "" | "All") || filter == v[1])
        .take(if compact { 3 } else { usize::MAX })
        .collect::<Vec<_>>();
    if records.is_empty() {
        return body.child(settings_view::empty("No matching requests yet.").measure("engine-no-requests", cx));
    }
    let headings =
        [if compact { "Recent" } else { "Time" }, "Request", "Input", "Output", "tok/s", "Cached", "Drafts kept"];
    let render = |record: [String; 7], header: bool| {
        let mut line = row()
            .gap(px(6.))
            .h(px(if compact { 27. } else { 41. }))
            .flex_none()
            .when(!compact, |d| d.border_b_1().border_color(rgba(0xffffff10)));
        for (i, word) in record.into_iter().enumerate() {
            if (compact && matches!(i, 1 | 5 | 6))
                || (i == 6 && width < 680.)
                || (i == 5 && width < 560.)
                || (i == 1 && width < 455.)
            {
                continue;
            }
            let value =
                if header || i <= 1 { word } else { word.split_once(' ').map_or(word.clone(), |p| p.0.to_owned()) };
            line = line.child(
                label(value, if compact || header { 13. } else { 14. }, if header || i == 0 { SOFT } else { INK })
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .when(i >= 2, |d| d.text_right()),
            );
        }
        line
    };
    body.child(
        rows().mt(px(10.)).measure("engine-requests", cx).child(render(headings.map(str::to_owned), true)).children(
            records.into_iter().enumerate().map(|(n, v)| {
                let face = render(v.clone(), false)
                    .measure(format!("engine-request-{n}"), cx)
                    .hover(|d| d.bg(rgba(0xffffff05)));
                // Keep the clicked request stable when a newer reply arrives.
                action(cx, ("inspect-request", n), face, move |s| {
                    s.cache.insert("request-info".into(), json!(v));
                    s.modal = Some("request-info".into());
                })
            }),
        ),
    )
}
fn detail(key: &str, value: &str) -> Div {
    info_row()
        .justify_between()
        .child(fact(key.to_owned(), SOFT))
        .child(fact(if value.is_empty() { "—".to_owned() } else { value.to_owned() }, INK))
}
pub(crate) fn request_info(s: &State) -> (String, Div) {
    let record = s.data("request-info");
    let mut body = rows();
    for (key, i) in [("Time", 0), ("Input", 2), ("Cached input", 5), ("Output", 3), ("Writing", 4), ("Drafts kept", 6)]
    {
        let value = text(&record[i]);
        body = body
            .child(detail(key, if i == 0 || i == 4 { value } else { value.split_once(' ').map_or(value, |p| p.0) }));
    }
    (format!("{} request", text(&record[1])), body)
}
pub(crate) fn slot_info(s: &State) -> (String, Div) {
    let id = s.data("slot-index").as_u64().unwrap_or(0);
    let name = format!("Slot {}", id + 1);
    let Some((_, v)) =
        list(&s.frame["slots"]).iter().enumerate().find(|(i, v)| v["id"].as_u64().unwrap_or(*i as u64) == id)
    else {
        return (name, settings_view::empty("Slot unavailable."));
    };
    let state = if !busy(v) {
        "Idle"
    } else if v["state"] == "prefill" {
        "Reading"
    } else {
        "Writing"
    };
    let mut body = rows().child(detail("State", state));
    if busy(v) {
        body = body
            .child(detail("Context", &format!("{} tokens", grouped(number(&v["ctx_used"])))))
            .when_some(v["tok_s"].as_f64(), |d, n| d.child(detail("Speed", &format!("{n:.1} tok/s"))));
    } else {
        body = body.child(settings_view::empty("Available for the next request."))
    }
    (name, body)
}
#[cfg(test)]
mod tests {
    use super::{State, cells, grouped, placement, short, writing_detail};
    use serde_json::json;
    #[test]
    fn no_model_loaded_shows_no_placement_of_the_one_before() {
        let mut s = State::default();
        s.server = json!({"state":"running"});
        let frame = |status: &str| json!({"engine":{"gpu_weight_bytes":21474836480u64},"models":[{"id":"a","status":{"value":status}}]});
        s.frame = frame("loaded");
        assert_eq!((placement(&s).value.as_str(), placement(&s).detail.as_str()), ("20.0", "None in RAM"));
        s.frame = frame("failed");
        assert_eq!((placement(&s).value.as_str(), placement(&s).detail.as_str()), ("", "Choose a model below"));
    }
    #[test]
    fn best_is_named_only_beside_a_writing_rate_it_has_not_been_passed_by() {
        let frame = |live: f64| json!({"live":{"state":"generating","tok_s":live},"best":{"decode":{"tok_s":44.0}}});
        assert_eq!(writing_detail(&frame(40.), 40.), "Writing now · best 44");
        assert_eq!(writing_detail(&frame(44.), 44.), "Writing now · best 44");
        assert_eq!(writing_detail(&frame(52.), 52.), "Writing now");
        let idle = json!({"live":{"state":"idle"},"best":{"decode":{"tok_s":44.0}}});
        assert_eq!(writing_detail(&idle, 120.), "Last reply");
        assert_eq!(writing_detail(&idle, 30.), "Last reply · best 44");
        assert_eq!(writing_detail(&idle, 0.), "No reply yet");
    }
    #[test]
    fn rates_are_compact_and_request_counts_are_grouped() {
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

use super::{pages::line, shell::*, *};
use basalt_desktop::engine::{job_label, rates, series, tiers, version};
use chrono::{Local, TimeZone};

fn spark(values: Vec<f64>) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            if values.len() < 2 {
                return;
            }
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
}
fn stat(title: &'static str, value: String, sub: String) -> Div {
    col().min_w_0().flex_1().rounded_md().bg(rgb(CARD)).overflow_hidden().child(
        col()
            .p(px(12.))
            .gap(px(4.))
            .child(label(title, 13., SOFT))
            .child(label(value, 22., FG).font_weight(FontWeight::SEMIBOLD))
            .child(label(sub, 12., SOFT).truncate()),
    )
}
fn summary(f: &V) -> Div {
    let (writing, reading) = rates(f);
    let speed = |n: f64| if n > 0. { format!("{n:.0} tok/s") } else { String::new() };
    let best = number(&f["best"]["decode"]["tok_s"]);
    let mut dec = if writing <= 0. {
        "No reply yet"
    } else if number(&f["live"]["tok_s"]) > 0. {
        "Writing now"
    } else {
        "Last reply"
    }
    .to_owned();
    if best > 0. {
        dec.push_str(&format!(" · best {best:.0}"));
    }
    let pre = if reading <= 0. {
        "No prompt yet"
    } else if f["live"]["state"] == "reading" {
        "Reading now"
    } else {
        "Last long prompt"
    };
    let (card, share) = if let Some([gpu, peer, cpu, disk]) = tiers(f) {
        let rest = [(peer, "on the second card"), (cpu, "in RAM"), (disk, "on disk")]
            .into_iter()
            .filter(|(n, _)| *n > 0.)
            .map(|(n, place)| format!("{:.1}% {place}", 100. * n))
            .collect::<Vec<_>>();
        (
            stat(
                "Experts in VRAM",
                format!("{:.1}%", gpu * 100.),
                if rest.is_empty() { "None in RAM".into() } else { rest.join(" · ") },
            ),
            gpu,
        )
    } else {
        let gpu = number(&f["engine"]["gpu_weight_bytes"]);
        let host = number(&f["engine"]["host_weight_bytes"]);
        let gib = |n: f64| format!("{:.1} GiB", n / 1073741824.);
        (
            stat(
                "Weights in VRAM",
                if gpu > 0. { gib(gpu) } else { String::new() },
                if host > 0. {
                    format!("{} in RAM", gib(host))
                } else if gpu > 0. {
                    "None in RAM".into()
                } else {
                    "Not reported yet".into()
                },
            ),
            gpu / (gpu + host).max(1.),
        )
    };
    row()
        .items_start()
        .gap(px(10.))
        .child(stat("Writing", speed(writing), dec).child(spark(series(f, false))))
        .child(stat("Reading", speed(reading), pre.into()).child(spark(series(f, true))))
        .child(card.justify_between().child(div().h(px(4.)).bg(rgb(ACCENT)).w(relative(share.clamp(0., 1.) as f32))))
}
fn requests(s: &State) -> Div {
    let reqs = list(&s.frame["requests"]);
    let slots = list(&s.frame["slots"]);
    section()
        .child(head("Recent requests"))
        .when(reqs.is_empty(), |d| d.child(label("No request yet. Send one from a chat.", 14., SOFT)))
        .children(reqs.iter().take(8).map(|r| {
            let time = r["time"]
                .as_f64()
                .and_then(|t| Local.timestamp_opt(t as i64, 0).single())
                .map(|t| t.format("%H:%M").to_string())
                .unwrap_or_default();
            let kind = text(&r["path"])
                .trim_start_matches("/v1/")
                .replace("chat/completions", "Chat")
                .replace("completions", "Completion");
            let mut d =
                row().gap(px(12.)).child(label(time, 13., SOFT)).child(label(kind, 14., FG).flex_1().truncate());
            for (key, unit) in [("prompt_tokens", "in"), ("output_tokens", "out"), ("decode_tok_s", "tok/s")] {
                if let Some(n) = r[key].as_f64() {
                    d = d.child(label(format!("{n:.0} {unit}"), 13., SOFT));
                }
            }
            for (n, total, unit) in
                [("reused", "prompt_tokens", "cached"), ("drafts_accepted", "drafts_offered", "drafts kept")]
            {
                if number(&r[total]) > 0. && (n != "reused" || number(&r[n]) > 0.) {
                    d = d.child(label(format!("{:.0}% {unit}", number(&r[n]) * 100. / number(&r[total])), 13., SOFT));
                }
            }
            d
        }))
        .when(!slots.is_empty(), |d| d.child(head("Slots")))
        .children(slots.iter().enumerate().map(|(i, x)| {
            let busy = x["is_processing"] == true || !matches!(text(&x["state"]), "" | "idle");
            let mut parts = vec![
                if !busy {
                    "Idle"
                } else if x["state"] == "prefill" {
                    "Reading"
                } else {
                    "Writing"
                }
                .to_owned(),
            ];
            if busy {
                if s.chat.streaming {
                    parts.push(if s.chat.title.is_empty() { "New chat".into() } else { s.chat.title.clone() });
                }
                for (k, u) in [("ctx_used", "tokens"), ("tok_s", "tok/s")] {
                    if number(&x[k]) > 0. {
                        parts.push(format!("{:.0} {u}", number(&x[k])));
                    }
                }
            }
            row()
                .gap(px(10.))
                .child(label(format!("Slot {}", x["id"].as_u64().unwrap_or(i as u64) + 1), 14., FG))
                .child(label(parts.join(" · "), 14., SOFT))
        }))
}
pub(crate) fn hardware(s: &State) -> Div {
    let h = &s.hardware;
    let mem = |used: &V, total: &V| format!("{:.1} of {:.1} GB", number(used) / 1024., number(total) / 1024.);
    let mut body = section().child(head("Hardware"));
    for g in list(&h["gpus"]) {
        let mut facts = vec![];
        if number(&g["vram_mib"]) > 0. {
            facts.push(mem(&g["used_mib"], &g["vram_mib"]));
        }
        for (key, suffix) in [("util", "% busy"), ("power_w", " W"), ("temp_c", " °C")] {
            if let Some(n) = g[key].as_f64() {
                facts.push(format!("{n:.0}{suffix}"));
            }
        }
        facts.push(if g["engine_mib"].is_null() {
            "Not used".into()
        } else if s.model().is_empty() {
            "Used by the engine".into()
        } else {
            format!("Used by {}", s.model())
        });
        body = body.child(line(text(&g["name"]).trim_start_matches("NVIDIA ").to_owned(), facts.join(" · ")));
    }
    if h["ram_total_mib"].is_number() {
        let mut ram = mem(&h["ram_used_mib"], &h["ram_total_mib"]);
        if let Some(n) = h["engine_ram_mib"].as_f64() {
            ram.push_str(&format!(" · {:.1} GB held by the engine", n / 1024.));
        }
        body = body.child(line("RAM", ram));
    }
    if h["cpu"].is_string() {
        let mut facts = vec![];
        if let Some(load) = h["cpu_load"].as_f64() {
            facts.push(format!("{load:.0}% busy"));
        }
        if let Some(cores) = h["cores"].as_u64() {
            facts.push(format!("{cores} cores"));
        }
        body = body.child(line(text(&h["cpu"]).to_owned(), facts.join(" · ")));
    }
    if h["disk"].is_object() {
        body = body.child(line(
            "Models folder",
            format!(
                "{} free of {}",
                bytes(number(&h["disk"]["free_mib"]) * 1048576.),
                bytes(number(&h["disk"]["total_mib"]) * 1048576.)
            ),
        ));
    }
    body
}
fn versions(s: &State, cx: &Cx) -> Div {
    let installed = list(&s.engine["installed"]);
    let mut all: Vec<_> = list(s.data("/m/v1/engine/releases")).iter().collect();
    for v in installed {
        if !all.iter().any(|r| r["tag"] == v["tag"]) {
            all.push(v);
        }
    }
    all.sort_by_cached_key(|v| std::cmp::Reverse(version(text(&v["tag"]))));
    section()
        .child(head("Versions"))
        .child(label(
            format!("{} installed. Switching to an installed version needs no download.", installed.len()),
            14.,
            SOFT,
        ))
        .children(all.into_iter().enumerate().map(|(i, v)| {
            let tag = text(&v["tag"]).to_owned();
            let here = installed.iter().any(|p| p["tag"] == tag);
            let mut facts = vec![];
            if let Some(date) = v["date"].as_str() {
                facts.push(date.chars().take(10).collect());
            }
            if here {
                facts.push("Installed".into());
            } else if v["pick"].is_object() {
                facts.push(bytes(number(&v["pick"]["size"])));
            }
            if s.engine["previous"] == tag {
                facts.push("Previous".into());
            }
            if let Some(notes) = v["notes"].as_str() {
                facts.push(notes.to_owned());
            }
            let d = line(format!("Basalt {tag}"), facts.join(" · "));
            if let Some(job) = ["engine", "switch"]
                .iter()
                .map(|prefix| s.data(&format!("job/{prefix}-{tag}")))
                .find(|v| v["state"] == "running")
            {
                d.child(label(job_label(job), 14., ACCENT))
            } else if s.engine["active"] == tag {
                d.child(label(if s.engine["running"] == tag { "Running" } else { "Current" }, 14., GREEN))
            } else if !here && !v["pick"].is_object() {
                d.child(label(v["problems"][0].as_str().unwrap_or("No build for this server").to_owned(), 13., SOFT))
            } else if s.switching() {
                d.child(label("Switch", 14., SOFT))
            } else {
                d.child(action(cx, ("switch", i), control("redo", "Switch"), move |s| s.switch_version(&tag)))
            }
        }))
}
impl Desktop {
    pub fn engine(&self, cx: &Cx) -> Div {
        let s = &self.s;
        let state = text(&s.server["state"]);
        let running = state == "running";
        let model = s.model();
        let mut body = col().child(page_heading(
            "Engine",
            if model.is_empty() { format!("Nothing loaded on {}", s.name()) } else { model.to_owned() },
        ));
        if running && s.frame.is_object() {
            body = body.child(summary(&s.frame)).child(requests(s));
        } else if !running && state != "starting" && !s.configured() {
            body = body.child(
                line("The server needs a model before it can start.", "Add one on the Models page.").child(button(
                    cx,
                    "Open Models",
                    |s| s.go(Page::Models),
                )),
            );
        } else {
            let title = match state {
                "starting" => "The engine is starting",
                "failed" => "The engine stopped with an error",
                "running" => "Waiting for the engine",
                _ => "The engine is stopped",
            };
            let stop = running || state == "starting";
            body = body.child(
                line(
                    title,
                    s.server["error"]
                        .as_str()
                        .filter(|v| !v.is_empty())
                        .unwrap_or(if stop {
                            "Waiting for the model."
                        } else {
                            "It runs basalt_config.json on this server."
                        })
                        .to_owned(),
                )
                .child(primary_button(cx, if stop { "Stop" } else { "Start the engine" }, move |s| {
                    s.ask_engine(if stop { "stop" } else { "start" })
                })),
            );
        }
        let checks = list(&s.data("/m/v1/engine/doctor")["lines"]);
        if !checks.is_empty() {
            body = body.child(head("Doctor")).children(checks.iter().map(|v| {
                let (word, color) = match text(&v["level"]) {
                    "ok" => ("OK", GREEN),
                    "warn" => ("Warning", SOFT),
                    _ => ("Problem", RED),
                };
                line(
                    v["label"].as_str().filter(|x| !x.is_empty()).unwrap_or(text(&v["what"])).to_owned(),
                    text(&v["fix"]).to_owned(),
                )
                .child(label(text(&v["value"]).to_owned(), 14., SOFT))
                .child(label(word, 13., color))
            }));
        }
        if s.hardware.is_object() {
            body = body.child(hardware(s));
        }
        let mut actions = row().mt(px(20.)).mb(px(26.)).flex_wrap().gap(px(8.));
        if running && s.frame.is_object() {
            actions = actions.child(button(cx, "Stop the engine", |s| s.ask_engine("stop")));
            if model.is_empty() {
                actions = actions.child(button(cx, "Load the configured model", |s| s.ask_engine("load")));
            } else {
                let asleep = list(&s.frame["models"]).iter().any(|v| v["id"] == model && v["asleep"] == true);
                actions = actions
                    .child(button(cx, if asleep { "Wake the model" } else { "Sleep" }, move |s| {
                        s.ask_engine(if asleep { "wake" } else { "sleep" })
                    }))
                    .child(button(cx, "Unload the model", |s| s.ask_engine("unload")));
            }
        }
        let expanded = s.data("show-versions") == true;
        actions = actions
            .child(action(
                cx,
                "toggle-versions",
                control("", if expanded { "Hide versions" } else { "Switch version" }).px(px(18.)).h(px(38.)),
                move |s| {
                    s.cache.insert("show-versions".into(), json!(!expanded));
                },
            ))
            .child(action(cx, "open-config", control("", "Open the config").px(px(18.)).h(px(38.)), |s| {
                s.go(Page::Settings)
            }));
        body.child(actions)
            .when(expanded, |d| d.child(versions(s, cx)))
            .child(label("Log", 14., SOFT).mb(px(6.)))
            .child(
                scroll("engine-log")
                    .track_scroll(&self.engine_log)
                    .flex_none()
                    .flex_basis(auto())
                    .h(px(if s.logs.is_empty() { 42. } else { 240. }))
                    .rounded(px(8.))
                    .py(px(10.))
                    .px(px(14.))
                    .bg(rgb(BG))
                    .font_family("Geist Mono")
                    .when(s.logs.is_empty(), |d| d.child(label("No log lines yet.", 13., SOFT)))
                    .children(s.logs.iter().rev().take(400).rev().map(|l| {
                        let line = text(&l["text"]);
                        let lower = line.to_lowercase();
                        let color = if ["failed", "error", "traceback"].iter().any(|k| lower.contains(k)) {
                            RED
                        } else if lower.contains("warn") {
                            ACCENT
                        } else if l["source"] == "manager" {
                            SOFT
                        } else {
                            FG
                        };
                        label(line.to_owned(), 13., color).flex_none()
                    })),
            )
    }
}

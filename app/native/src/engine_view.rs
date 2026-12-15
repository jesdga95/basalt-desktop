use super::{pages::line, shell::*, *};
use basalt_desktop::{
    engine::{job_label, version},
    entry::short_alias,
};
use std::sync::LazyLock;
#[path = "engine_readouts.rs"]
mod readouts;
const INK: u32 = 0xe9eaec;
const DIM: u32 = 0x74777e;
const SELECTED: u32 = 0x1e1f23;
const WARN: u32 = 0xd9a35a;

fn heading(title: &'static str, gap: bool) -> Div {
    label(title, 14., SOFT).line_height(px(21.7)).mb(px(4.)).flex_none().when(gap, |d| d.mt(px(26.)))
}
fn rows() -> Div {
    col().w_full().flex_none().gap(px(6.))
}
fn info_row() -> Div {
    row().w_full().min_h(px(44.)).flex_none().px(px(18.)).py(px(10.)).gap(px(16.)).rounded(px(8.)).bg(rgb(CARD))
}
fn fact(s: impl Into<SharedString>, color: u32) -> Div {
    label(s, 14., color).line_height(px(21.7)).truncate()
}
fn card_name(g: &V) -> &str {
    let name = text(&g["name"]);
    let name = name.strip_prefix("NVIDIA ").unwrap_or(name);
    name.strip_prefix("GeForce ").unwrap_or(name)
}
fn subtitle(s: &State) -> String {
    let model = s.model();
    let f = &s.frame;
    let file = text(&f["engine"]["model"]);
    let catalog = list(&s.models["catalog"]["models"]);
    let model_name = if model.is_empty() {
        format!("Nothing loaded on {}", s.name())
    } else if let Some(name) = catalog
        .iter()
        .find(|m| {
            let id = text(&m["id"]);
            !id.is_empty()
                && (id.eq_ignore_ascii_case(model)
                    || short_alias(id).eq_ignore_ascii_case(model)
                    || file.to_lowercase().contains(&id.to_lowercase()))
        })
        .and_then(|m| m["name"].as_str())
    {
        name.into()
    } else {
        static PACK: LazyLock<regex::Regex> =
            LazyLock::new(|| regex::Regex::new(r"(?i)[-_.](nvfp4|mxfp\d|fp\d+|bf16|f16|i?q\d\w*)([-_.].*)?$").unwrap());
        let base = if file.is_empty() { model } else { file }.rsplit(['/', '\\']).next().unwrap_or_default();
        let base = base.rsplit_once('.').map_or(base, |p| p.0);
        PACK.replace(base, "").split(['-', '_']).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ")
    };
    let gpus =
        if f["hardware_static"]["gpus"].is_array() { &f["hardware_static"]["gpus"] } else { &f["hardware"]["gpus"] };
    let mut cards: Vec<_> = list(gpus).iter().map(card_name).filter(|v| !v.is_empty()).collect();
    match cards.pop() {
        None => model_name,
        Some(last) if cards.is_empty() => format!("{model_name} · {last}"),
        Some(last) => format!("{model_name} · {} and {last}", cards.join(", ")),
    }
}

fn slots(s: &State, cx: &Cx) -> Div {
    rows().children(list(&s.frame["slots"]).iter().enumerate().map(|(i, x)| {
        let busy = x["is_processing"] == true || !matches!(text(&x["state"]), "" | "idle");
        let mut state = if !busy {
            "· Idle"
        } else if x["state"] == "prefill" {
            "· Reading"
        } else {
            "· Writing"
        }
        .to_owned();
        if busy && s.chat.streaming {
            state.push_str(" · ");
            state.push_str(if s.chat.title.is_empty() { "New chat" } else { &s.chat.title });
        }
        let mut detail = vec![];
        if number(&x["ctx_used"]) > 0. {
            detail.push(format!("{} tokens", grouped(number(&x["ctx_used"]))));
        }
        if number(&x["tok_s"]) > 0. {
            detail.push(format!("{:.0} tok/s", number(&x["tok_s"])));
        }
        info_row()
            .gap(px(6.))
            .measure(format!("engine-slot-{i}"), cx)
            .child(
                fact(format!("Slot {}", x["id"].as_u64().unwrap_or(i as u64) + 1), INK)
                    .font_family("BasaltMedium")
                    .flex_none(),
            )
            .child(fact(state, SOFT).min_w_0().flex_1())
            .when(busy, |d| d.child(fact(detail.join(" · "), SOFT).max_w(relative(0.5))))
    }))
}

pub(crate) fn hardware(s: &State, width: f32, cx: &Cx) -> Div {
    let h = &s.hardware;
    let mem = |used: &V, total: &V| format!("{:.1} of {:.1} GB", number(used) / 1024., number(total) / 1024.);
    let mut hardware = rows().measure("engine-hardware", cx);
    let entry = |i: usize, name: &str| {
        info_row()
            .measure(format!("engine-hardware-{i}"), cx)
            .child(fact(name.to_owned(), INK).font_family("BasaltMedium").flex_1().min_w_0())
    };
    let value = |v: String| fact(v, SOFT).flex_none();
    let gpus = list(&h["gpus"]);
    for (i, g) in gpus.iter().enumerate() {
        let mut d = entry(i, card_name(g));
        if number(&g["vram_mib"]) > 0. {
            d = d.child(value(mem(&g["used_mib"], &g["vram_mib"])));
        }
        if width > 540.
            && let Some(n) = g["util"].as_f64()
        {
            d = d.child(value(format!("{n}% busy")));
        }
        let power = [("power_w", " W"), ("temp_c", " °C")]
            .into_iter()
            .filter_map(|(k, u)| g[k].as_f64().map(|n| format!("{}{u}", n.round())))
            .collect::<Vec<_>>()
            .join(" · ");
        if width > 640. && !power.is_empty() {
            d = d.child(value(power));
        }
        let usage = if g["engine_mib"].is_null() {
            "Not used".into()
        } else if s.model().is_empty() {
            "Used by the engine".into()
        } else {
            format!("Used by {}", s.model())
        };
        hardware = hardware.child(d.child(fact(usage, DIM).min_w_0()));
    }
    let i = gpus.len();
    if h["ram_total_mib"].is_number() {
        hardware = hardware.child(
            entry(i, "RAM")
                .child(value(mem(&h["ram_used_mib"], &h["ram_total_mib"])))
                .when_some(h["engine_ram_mib"].as_f64(), |d, n| {
                    d.child(fact(format!("{:.1} GB held by the engine", n / 1024.), DIM))
                }),
        );
    }
    if h["cpu"].is_string() || h["cpu_load"].is_number() {
        hardware = hardware.child(
            entry(i + 1, h["cpu"].as_str().filter(|x| !x.is_empty()).unwrap_or("CPU"))
                .when(width > 540. && h["cpu_load"].is_number(), |d| {
                    d.child(value(format!("{}% busy", number(&h["cpu_load"]).round())))
                })
                .when(width > 640. && number(&h["cores"]) > 0., |d| d.child(value(format!("{} cores", h["cores"])))),
        );
    }
    if h["disk"].is_object() {
        let size = |k: &str| panels::file_size(number(&h["disk"][k]) * 1048576.);
        hardware = hardware.child(entry(i + 2, "Models folder").child(value(format!(
            "{} free of {}",
            size("free_mib"),
            size("total_mib")
        ))));
    }
    col().flex_none().child(heading("Hardware", true)).child(hardware)
}
fn checks(s: &State, cx: &Cx) -> Div {
    let checks = list(&s.data("/m/v1/engine/doctor")["lines"]);
    col().flex_none().child(heading("Doctor", true)).child(rows().measure("engine-checks", cx).children(
        checks.iter().enumerate().map(|(i, v)| {
            let color = match text(&v["level"]) {
                "ok" => GREEN,
                "warn" => 0x5f6268,
                _ => RED,
            };
            let what = text(&v["what"]);
            let name = v["label"].as_str().filter(|x| !x.is_empty()).map(str::to_owned).unwrap_or_else(|| {
                let mut chars = what.chars();
                chars.next().map(|first| format!("{}{}", first.to_uppercase(), chars.as_str())).unwrap_or_default()
            });
            let fix = text(&v["fix"]);
            let detail = SharedString::from(text(&v["detail"]).to_owned());
            info_row()
                .measure(format!("engine-check-{i}"), cx)
                .id(("check", i))
                .child(steps::status_hexagon(color, 8., 9.))
                .child(
                    col()
                        .flex_1()
                        .min_w_0()
                        .child(label(name, 14., INK).line_height(px(21.7)).font_family("BasaltMedium"))
                        .when(!fix.is_empty(), |d| d.child(label(fix.to_owned(), 13., SOFT).line_height(px(20.15)))),
                )
                .when(!text(&v["value"]).is_empty(), |d| {
                    d.child(fact(text(&v["value"]).to_owned(), SOFT).max_w(relative(0.5)))
                })
                .when(!detail.is_empty(), |d| d.tooltip(move |_, cx| cx.new(|_| Tip(detail.clone())).into()))
        }),
    ))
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
    let loading = s.data("versions-loading") == true;
    let title = row()
        .flex_none()
        .mt(px(26.))
        .h(px(21.7))
        .mb(px(4.))
        .gap(px(5.))
        .child(fact("Versions", SOFT))
        .when(loading, |d| d.child(row().size(px(26.)).justify_center().child(steps::pulsing_hexagon(WARN, 12., 13.))))
        .when(!loading, |d| {
            d.child(
                icon_button(cx, "engine-refresh-versions", "redo", "Refresh versions", |s| s.load_versions(true))
                    .size(px(26.))
                    .debug_selector(|| "engine-refresh-versions".into()),
            )
        });
    let mut section = col().flex_none().child(title);
    if s.engine.is_null() {
        return section.child(fact("Reading the installed engines", DIM).py(px(12.)));
    }
    let keep = s.engine["keep"].as_u64().unwrap_or(2);
    let mut versions = rows().measure("engine-versions", cx);
    if all.is_empty() {
        versions = versions.child(
            fact(if loading { "Asking GitHub for releases" } else { "No releases available." }, DIM).py(px(12.)),
        );
    }
    for (i, v) in all.into_iter().enumerate() {
        let tag = text(&v["tag"]).to_owned();
        let here = installed.iter().any(|p| p["tag"] == tag);
        let current = s.engine["active"] == tag;
        let mut facts = vec![];
        if let Some(date) = v["date"].as_str() {
            facts.push(date.chars().take(10).collect());
        }
        if here {
            facts.push("installed".into());
        } else if v["pick"].is_object() {
            facts.push(panels::file_size(number(&v["pick"]["size"])));
        }
        if v["unverified"] == true || installed.iter().any(|p| p["tag"] == tag && p["verified"] == false) {
            facts.push("unverified".into());
        }
        if s.engine["previous"] == tag {
            facts.push("previous".into());
        }
        if let Some(notes) = v["notes"].as_str().filter(|v| !v.is_empty()) {
            facts.push(notes.to_owned());
        }
        let detail = SharedString::from(facts.join(" · "));
        let mut d = line(format!("Basalt {tag}"), detail.clone()).when(current, |d| d.bg(rgb(SELECTED)));
        let tag_label = |word: SharedString, color| label(word, 13., color).line_height(px(20.15)).flex_none();
        if let Some(job) = ["engine", "switch"]
            .iter()
            .map(|prefix| s.data(&format!("job/{prefix}-{tag}")))
            .find(|v| v["state"] == "running")
        {
            d = d.child(tag_label(job_label(job).into(), WARN));
            if job["step"] == "download" && number(&job["total"]) > 0. {
                let pct = (number(&job["done"]) / number(&job["total"])).clamp(0., 1.) as f32;
                // A second in-flow row keeps the track inside the same rounded card.
                let track = div()
                    .w_full()
                    .flex_none()
                    .h(px(3.))
                    .rounded(px(2.))
                    .overflow_hidden()
                    .bg(rgb(SELECTED))
                    .measure("engine-progress", cx)
                    .child(div().h_full().w(relative(pct)).bg(rgb(ACCENT)).measure("engine-progress-fill", cx));
                d = col()
                    .w_full()
                    .flex_none()
                    .rounded(px(10.))
                    .bg(rgb(CARD))
                    .px(px(18.))
                    .py(px(17.5))
                    .gap(px(10.))
                    .child(d.p_0().min_h(px(43.4)))
                    .child(track);
            }
        } else if current {
            d = d.child(tag_label(if s.engine["running"] == tag { "Running" } else { "Current" }.into(), SOFT));
        } else if !here && !v["pick"].is_object() {
            d = d.child(tag_label(
                v["problems"][0].as_str().unwrap_or("No build for this server").to_owned().into(),
                DIM,
            ));
        } else if s.switching() {
            d = d.child(page_button("Switch", INK).opacity(0.5));
        } else {
            d = d.child(page_action(
                cx,
                format!("engine-switch-{i}"),
                page_button("Switch", INK).hover(|d| d.border_color(rgb(0x404146))),
                move |s| s.switch_version(&tag),
            ));
        }
        versions = versions.child(
            d.measure(format!("engine-version-{i}"), cx)
                .id(("version", i))
                .when(!detail.is_empty(), |d| d.tooltip(move |_, cx| cx.new(|_| Tip(detail.clone())).into())),
        );
    }
    let count = installed.len();
    let policy = format!(
        "{count} installed. Switching to one of them needs no download; the current one and the {keep} most recent others are kept."
    );
    section = section.child(label(policy, 14., DIM).line_height(px(21.7)).pb(px(12.))).child(versions);
    if !s.switching()
        && let Some(previous) = s.engine["previous"].as_str().filter(|p| !p.is_empty())
    {
        section = section.child(row().mt(px(22.)).child(page_action(
            cx,
            "engine-previous",
            page_button(format!("Go back to {previous}"), INK).hover(|d| d.border_color(rgb(0x404146))),
            State::previous_engine,
        )));
    }
    section
}

fn page_action(cx: &Cx, id: impl Into<SharedString>, face: Div, f: impl Fn(&mut State) + 'static) -> Stateful<Div> {
    action(cx, id.into(), div().flex_none().child(face), f)
}

fn operation(cx: &Cx, op: &'static str, title: &'static str, quiet: bool) -> Stateful<Div> {
    let d = if quiet {
        quiet_button(title)
    } else {
        page_button(title, INK).hover(|d| d.border_color(rgb(0x404146)).text_color(rgb(0xffffff)))
    };
    let id = SharedString::from(format!("engine-{op}"));
    page_action(cx, id, d, move |s| s.ask_engine(op))
}
fn actions(s: &State, cx: &Cx) -> Div {
    let mut d = row().flex_wrap().gap(px(8.)).mt(px(22.)).flex_none().measure("engine-actions", cx);
    if s.server["state"] == "running" {
        d = d.child(operation(cx, "stop", "Stop the engine", false));
        let model = s.model();
        if model.is_empty() {
            d = d.child(operation(cx, "load", "Load the configured model", true));
        } else {
            let asleep = list(&s.frame["models"]).iter().any(|v| v["id"] == model && v["asleep"] == true);
            d = d
                .child(if asleep {
                    operation(cx, "wake", "Wake the model", true)
                } else {
                    operation(cx, "sleep", "Sleep", true)
                })
                .child(operation(cx, "unload", "Unload the model", true));
        }
    }
    let expanded = s.data("show-versions") == true;
    d.child(page_action(
        cx,
        "engine-version-toggle",
        quiet_button(if expanded { "Hide versions" } else { "Switch version" }),
        move |s| {
            s.cache.insert("show-versions".into(), json!(!expanded));
        },
    ))
    .child(page_action(cx, "engine-config", quiet_button("Open the config"), |s| s.go(Page::Settings)))
}
fn status(s: &State, cx: &Cx) -> Div {
    let state = text(&s.server["state"]);
    let missing = state != "starting" && !s.configured();
    let (title, detail, action_id, word) = if missing {
        ("The server needs a model before it can start.", "Add one on the Models page.", "engine-models", "Open Models")
    } else if state == "starting" {
        ("The engine is starting", "Loading the model; the numbers appear when it is ready.", "engine-cancel", "Stop")
    } else {
        (
            if state == "failed" { "The engine stopped with an error" } else { "The engine is stopped" },
            "It runs basalt_config.json on this server.",
            "engine-start",
            "Start the engine",
        )
    };
    let detail = if missing { detail } else { s.server["error"].as_str().filter(|x| !x.is_empty()).unwrap_or(detail) };
    let face = if action_id == "engine-cancel" {
        page_button(word, INK).hover(|d| d.border_color(rgb(0x404146)))
    } else {
        page_button(word, 0x111111)
            .border_color(rgb(ACCENT))
            .bg(rgb(ACCENT))
            .hover(|d| d.bg(rgb(0xff8643)).border_color(rgb(0xff8643)))
    };
    line(title, detail.to_owned()).measure("engine-status", cx).child(page_action(cx, action_id, face, move |s| {
        match action_id {
            "engine-models" => s.go(Page::Models),
            "engine-cancel" => s.ask_engine("stop"),
            _ => s.ask_engine("start"),
        }
    }))
}

impl Desktop {
    pub(super) fn switch_dialog(&self, cx: &Cx) -> Div {
        let s = &self.s;
        let tag = text(s.data("switch-tag"));
        let copy = s.data("fit-version")["kind"] == "unreadable";
        let yes = if copy { "Keep a copy and switch" } else { "Switch" };
        dialog_layer(
            dialog_card()
                .measure("switch-dialog", cx)
                .child(dialog_heading(format!("Switch to Basalt {tag}?")).measure("switch-heading", cx))
                .child(label(s.switch_info(), 14., SOFT).line_height(px(21.7)).measure("switch-summary", cx))
                .child(
                    dialog_actions()
                        .child(self.dialog_action(cx, "switch-cancel", dialog_cancel(), false, |s| s.modal = None))
                        .child(self.dialog_action(
                            cx,
                            "switch-confirm",
                            dialog_accept(yes),
                            true,
                            State::confirm_switch,
                        )),
                ),
        )
    }

    pub fn engine(&self, width: f32, window: &Window, cx: &Cx) -> Div {
        let s = &self.s;
        let running = s.server["state"] == "running" && s.frame.is_object();
        let mut body = col().child(page_heading("Engine", subtitle(s), cx));
        if running {
            body = body.child(readouts::summary(&s.frame, width, cx));
        } else {
            body = body.child(status(s, cx));
        }
        if s.frame.is_object() {
            body = body.child(readouts::requests(&s.frame, width, window, cx));
            if !list(&s.frame["slots"]).is_empty() {
                body = body.child(heading("Slots", true)).child(slots(s, cx));
            }
        }
        if !list(&s.data("/m/v1/engine/doctor")["lines"]).is_empty() {
            body = body.child(checks(s, cx));
        }
        if s.hardware.is_object() {
            body = body.child(hardware(s, width, cx));
        }
        let count = s.logs.len().clamp(1, 400);
        body.child(actions(s, cx))
            .when(s.data("show-versions") == true, |d| d.child(versions(s, cx)))
            .child(heading("Log", true).mb(px(6.)))
            .child(
                scroll("engine-log")
                    .track_scroll(&self.engine_log)
                    // The log owns wheel gestures, including horizontal scrolling and momentum at either end.
                    .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
                    .overflow_x_scroll()
                    .flex_none()
                    .flex_basis(auto())
                    .h(px((20. + 21.25 * count as f32).min(300.)))
                    .rounded(px(8.))
                    .py(px(10.))
                    .px(px(14.))
                    .bg(rgb(0x121315))
                    .font_family("Geist Mono")
                    .measure("engine-log", cx)
                    .when(s.logs.is_empty(), |d| d.child(label("No log lines yet.", 12.5, DIM).line_height(px(21.25))))
                    .children(s.logs.iter().rev().take(400).rev().map(|l| {
                        let line = text(&l["text"]);
                        let lower = line.to_lowercase();
                        let color = if ["failed", "error", "traceback"].iter().any(|k| lower.contains(k)) {
                            RED
                        } else if lower.contains("warn") {
                            WARN
                        } else if l["source"] == "manager" {
                            DIM
                        } else {
                            0xc9ccd1
                        };
                        label(line.to_owned(), 12.5, color).line_height(px(21.25)).whitespace_nowrap().flex_none()
                    })),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{State, json, subtitle};
    #[test]
    fn engine_heading_uses_the_catalog_and_card_names() {
        let mut s = State::default();
        s.server = json!({"state":"running"});
        s.frame = json!({"models":[{"id":"qwen4","status":{"value":"loaded"}}],"hardware_static":{"gpus":[{"name":"NVIDIA GeForce RTX 5090"},{"name":"NVIDIA RTX 5060 Ti"}]}});
        s.models = json!({"catalog":{"models":[{"id":"Qwen4-35B-A3B","name":"Qwen4 35B A3B"}]}});
        assert_eq!(subtitle(&s), "Qwen4 35B A3B · RTX 5090 and RTX 5060 Ti");
        s.frame = json!({"engine":{"model":"/models/Local-Pack-NVFP4.basalt"}});
        assert_eq!(subtitle(&s), "Local Pack");
    }
}

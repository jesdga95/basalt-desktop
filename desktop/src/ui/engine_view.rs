use super::{pages::line, shell::*, *};
use basalt_desktop::entry::short_alias;
use std::sync::LazyLock;
mod chart;
mod hardware;
mod log;
mod readouts;
pub(super) use hardware::system;
pub(super) use readouts::{request_info, slot_info};
mod versions;
const INK: u32 = 0xe9eaec;
const DIM: u32 = 0x74777e;
const SELECTED: u32 = 0x1e1f23;
const WARN: u32 = 0xd9a35a;

fn rows() -> Div {
    col().w_full().flex_none()
}
fn info_row() -> Div {
    row().w_full().min_h(px(44.)).flex_none().py(px(10.)).gap(px(12.)).border_b_1().border_color(rgba(0xffffff10))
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

pub(super) fn check_link(s: &State, narrow: bool, cx: &Cx) -> Stateful<Div> {
    let checks = list(&s.data("/m/v1/engine/doctor")["lines"]);
    let issues = checks.iter().filter(|v| v["level"] != "ok").count();
    let (title, color) = if s.data("doctor-error").is_string() {
        ("Check failed", WARN)
    } else if checks.is_empty() {
        ("Checks", DIM)
    } else if issues > 0 {
        ("Check engine", WARN)
    } else {
        ("All checks passed", GREEN)
    };
    action(
        cx,
        "engine-doctor",
        row()
            .pb(px(7.))
            .gap(px(7.))
            .child(steps::status_hexagon(color, 8., 9.))
            .child(label(if narrow { "Checks" } else { title }, 13., SOFT))
            .child(icon("chev").text_color(rgb(DIM)).size(px(14.))),
        |s| s.modal = Some("engine-checks".into()),
    )
}

pub(super) fn checks(s: &State, window: &Window, cx: &Cx) -> Div {
    let checks = list(&s.data("/m/v1/engine/doctor")["lines"]);
    let limit = (f32::from(window.viewport_size().height) * 0.85 - 136.).max(80.);
    let results = scroll("checks-list")
        .flex_initial()
        .max_h(px(limit))
        .w_full()
        .measure("engine-checks", cx)
        .when(checks.is_empty(), |d| d.child(fact("No check results yet", SOFT)))
        .children(checks.iter().enumerate().map(|(i, v)| {
            let color = match text(&v["level"]) {
                "ok" => GREEN,
                "warn" => WARN,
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
        }));
    let checking = s.data("doctor-busy") == true;
    let footer = dialog_actions()
        .flex_none()
        .measure("doctor-footer", cx)
        .child(action(cx, "doctor-log", dialog_cancel_style("Open log").measure("doctor-log", cx), |s| {
            s.modal = None;
            s.open_tab(ServerTab::Log)
        }))
        .child(action(
            cx,
            "doctor-refresh",
            dialog_accept(if checking { "Checking…" } else { "Check again" }).measure("doctor-refresh", cx),
            |s| s.refresh_doctor(),
        ));
    let card = dialog_card()
        .w(px(640.))
        .measure("checks-dialog", cx)
        .child(dialog_header("Engine checks", "checks-close", |s| s.modal = None, cx))
        .child(results)
        .when_some(s.data("doctor-error").as_str(), |d, msg| d.child(label(msg.to_owned(), 13., RED).truncate()))
        .child(footer);
    dialog_layer(card)
}

fn page_action(cx: &Cx, id: impl Into<SharedString>, face: Div, f: impl Fn(&mut State) + 'static) -> Stateful<Div> {
    let id = id.into();
    action(cx, id.clone(), div().flex_none().child(face).measure(id, cx), f)
}

pub(super) fn header(s: &State, cx: &Cx) -> (String, Div, Div) {
    let running = s.server["state"] == "running";
    let model = s.model();
    let asleep = list(&s.frame["models"]).iter().any(|v| v["id"] == model && v["asleep"] == true);
    let (status, color) = match text(&s.server["state"]) {
        "running" if asleep => ("Sleeping", WARN),
        "running" => ("Running", GREEN),
        "starting" => ("Starting", WARN),
        "failed" => ("Failed", RED),
        "stopping" => ("Stopping", WARN),
        _ => ("Stopped", SOFT),
    };
    let title = if running && !model.is_empty() {
        subtitle(s).split(" · ").next().unwrap_or(model).to_owned()
    } else if running {
        "No model loaded".into()
    } else {
        "Basalt Engine".into()
    };
    let version = text(&s.engine["active"]);
    let meta = row().gap(px(8.)).child(steps::status_hexagon(color, 9., 10.)).child(label(status, 13., color)).when(
        !version.is_empty(),
        |d| {
            d.child(div().w(px(1.)).h(px(12.)).mx(px(3.)).bg(rgb(0x38393e))).child(pages::tab_link(
                cx,
                "active-version",
                format!("Basalt {version}"),
                ServerTab::Versions,
            ))
        },
    );
    let mut tools = row().flex_none().gap(px(10.)).flex_wrap().measure("engine-actions", cx);
    if running {
        let op = |key: &'static str, title: &'static str| {
            page_action(
                cx,
                format!("engine-{key}"),
                label(title, 14., INK)
                    .font_family("BasaltMedium")
                    .px(px(14.))
                    .line_height(px(34.))
                    .rounded(px(7.))
                    .hover(|d| d.bg(rgb(0x303135))),
                move |s| s.ask_engine(key),
            )
        };
        let mut group = row().rounded(px(8.)).border_1().border_color(rgb(0x343539)).bg(rgb(0x202125));
        group = if model.is_empty() {
            group.child(op("load", "Load model"))
        } else {
            group
                .child(if asleep { op("wake", "Wake") } else { op("sleep", "Sleep") })
                .child(div().w(px(1.)).h(px(14.)).bg(rgb(0x414246)))
                .child(op("unload", "Unload"))
        };
        tools = tools.child(group).child(page_action(
            cx,
            "engine-stop",
            pages::tool("Stop engine", None).text_color(rgb(0xf29a87)).bg(rgb(0x312322)).border_color(rgb(0x573733)),
            |s| s.ask_engine("stop"),
        ));
    }
    (title, meta, tools)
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
    pub(super) fn engine_confirmation(&self, cx: &Cx) -> Div {
        let (title, description, verb) = match text(&self.s.data("engine-confirm")["op"]) {
            "sleep" => (
                "Put the model to sleep?",
                "This frees VRAM. The model wakes on the next request, which may take a little longer.",
                "Sleep",
            ),
            "unload" => (
                "Unload the model?",
                "The engine stays running. Chats will wait until you load a model again.",
                "Unload",
            ),
            _ => ("Stop the engine?", "This interrupts active requests and unloads the model.", "Stop engine"),
        };
        action_dialog(
            prompt_card().measure("engine-confirmation", cx),
            dialog_body().child(dialog_heading(title)).child(dialog_summary(description)),
            dialog_actions()
                .child(self.dialog_action(cx, "operation-cancel", dialog_cancel(), false, |s| s.modal = None))
                .child(self.dialog_action(cx, "operation-accept", dialog_accept(verb), true, State::confirm_engine)),
            cx,
        )
    }
    pub(super) fn switch_dialog(&self, cx: &Cx) -> Div {
        let s = &self.s;
        let tag = text(s.data("switch-tag"));
        let copy = s.data("fit-version")["kind"] == "unreadable";
        let yes = if copy { "Keep a copy and switch" } else { "Switch" };
        action_dialog(
            dialog_card().measure("switch-dialog", cx),
            dialog_body()
                .child(dialog_heading(format!("Switch to Basalt {tag}?")).measure("switch-heading", cx))
                .child(dialog_summary(s.switch_info()).measure("switch-summary", cx)),
            dialog_actions()
                .child(self.dialog_action(cx, "switch-cancel", dialog_cancel(), false, |s| s.modal = None))
                .child(self.dialog_action(cx, "switch-confirm", dialog_accept(yes), true, State::confirm_switch)),
            cx,
        )
    }

    pub fn engine(&self, width: f32, window: &Window, cx: &Cx) -> Div {
        let s = &self.s;
        match s.tab() {
            ServerTab::Versions => {
                let step = |id: &'static str, word: &'static str, delta: i64| {
                    let current = s.setting_value("settings-keep") as i64;
                    let next = (current + delta).clamp(0, 50);
                    let can =
                        next != current && s.data("settings-busy") != true && s.data("/m/v1/settings").is_object();
                    let face = label(word, 17., if can { INK } else { DIM })
                        .text_center()
                        .line_height(px(32.))
                        .w(px(28.))
                        .rounded(px(5.));
                    if can {
                        action(cx, id, face.hover(|d| d.bg(rgb(HOVER))), move |s| {
                            s.fields.insert("settings-keep", next.to_string());
                            s.cache.insert("typing-settings-keep".into(), json!(true));
                            s.commit_setting("settings-keep");
                        })
                        .into_any_element()
                    } else {
                        face.into_any_element()
                    }
                };
                let controls = row()
                    .rounded(px(7.))
                    .bg(rgb(SELECTED))
                    .child(step("keep-minus", "−", -1))
                    .child(self.setting_number("settings-keep", 44., cx))
                    .child(step("keep-plus", "+", 1));
                col()
                    .gap(px(18.))
                    .child(versions::versions(s, cx))
                    .child(line("Previous versions", "Keep these installed for quick switching.").child(controls))
            }
            ServerTab::Config => self.settings_editor(window, cx),
            ServerTab::Hardware => hardware::detail(s, width, cx),
            ServerTab::Log => self.log_view(width, window, cx),
            ServerTab::Requests => readouts::activity(s, width, false, cx),
            _ => {
                let mut body = col().gap(px(24.));
                if s.server["state"] != "running" {
                    body = body.child(status(s, cx))
                } else if s.frame.is_object() {
                    body = body.child(readouts::summary(s, width, cx))
                } else {
                    body = body.child(fact("Waiting for engine data…", SOFT))
                }
                let half = hardware::column_width(width);
                let pair = div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .gap(px(40.))
                    .flex_none()
                    .child(hardware::overview(s, cx).w(px(half)))
                    .child(readouts::activity(s, half, true, cx).w(px(half)));
                body.child(pair).child(hardware::footer(s, cx))
            }
        }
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

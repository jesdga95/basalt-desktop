pub(super) use self::core::Power;
use super::{pages::line, shell::*, *};
use basalt_desktop::engine::StartWith;
mod chart;
mod core;
mod experts;
mod hardware;
mod log;
mod models;
mod readouts;
pub(super) use hardware::{memory, system, vram};
pub(super) use log::Log;
#[cfg(test)]
pub(super) use models::ModelCopied;
pub(super) use models::{display_name, model_status, pack_name, status_color};
pub(super) use readouts::{request_info, slot_info};
mod versions;
const INK: u32 = 0xe9eaec;
const DIM: u32 = 0x84878e;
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
/// The checks that need a look. What the engine does well without is none of them.
pub(super) fn issues(checks: &[V]) -> usize {
    checks.iter().filter(|v| v["level"] != "ok" && v["optional"] != true).count()
}

pub(super) fn check_link(s: &State, narrow: bool, cx: &Cx) -> Stateful<Div> {
    let checks = list(&s.data("/m/v1/engine/doctor")["lines"]);
    let issues = issues(checks);
    let updating = s.manager_updating() == Some("updating");
    let (title, color) = if updating {
        ("Updating Manager", DIM)
    } else if s.data("doctor-error").is_string() {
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
            .child(if updating {
                steps::pulsing_hexagon(WARN, 10., 11.)
            } else {
                steps::status_hexagon(color).into_any_element()
            })
            .child(label(if narrow { "Checks" } else { title }, 13., SOFT))
            .child(icon("chev").text_color(rgb(DIM)).size(px(14.))),
        |s| s.modal = Some("engine-checks".into()),
    )
}

/// A check's advice without the page of the engine's docs it names, and that page's address.
fn advice(fix: &str) -> (String, Option<String>) {
    let found = fix.split_once(" (docs/").and_then(|(before, rest)| Some((before, rest.split_once(')')?)));
    match found {
        Some((before, (page, after))) => {
            (format!("{before}{after}"), Some(format!("https://github.com/jesdga95/basalt/blob/main/docs/{page}")))
        }
        None => (fix.to_owned(), None),
    }
}

pub(super) fn checks(s: &State, window: &Window, cx: &Cx) -> Div {
    let checks = list(&s.data("/m/v1/engine/doctor")["lines"]);
    let updating = s.manager_updating() == Some("updating");
    let empty =
        if updating { "The Manager is updating. The checks run again after it." } else { "No check results yet" };
    let limit = (length(window.viewport_size().height) * 0.85 - 136.).max(80.);
    let results = scroll("checks-list")
        .flex_initial()
        .max_h(px(limit))
        .w_full()
        .measure("engine-checks", cx)
        .when(checks.is_empty(), |d| d.child(fact(empty, SOFT)))
        .children(checks.iter().enumerate().map(|(i, v)| {
            let color = match text(&v["level"]) {
                "ok" => GREEN,
                _ if v["optional"] == true => DIM,
                "warn" => WARN,
                _ => RED,
            };
            let what = text(&v["what"]);
            let name = v["label"].as_str().filter(|x| !x.is_empty()).map(str::to_owned).unwrap_or_else(|| {
                let mut chars = what.chars();
                chars.next().map(|first| format!("{}{}", first.to_uppercase(), chars.as_str())).unwrap_or_default()
            });
            let (fix, page) = advice(text(&v["fix"]));
            let detail = SharedString::from(text(&v["detail"]).to_owned());
            info_row()
                .measure(format!("engine-check-{i}"), cx)
                .id(("check", i))
                .child(steps::status_hexagon(color))
                .child(
                    col()
                        .flex_1()
                        .min_w_0()
                        .child(label(name, 14., INK).line_height(px(21.7)).font_family("BasaltMedium"))
                        .when(!fix.is_empty(), |d| d.child(label(fix, 13., SOFT).line_height(px(20.15))))
                        .when_some(page, |d, page| {
                            d.child(
                                row().child(
                                    label("Open the guide", 13., INK)
                                        .id(("check-docs", i))
                                        .debug_selector(move || format!("check-docs-{i}"))
                                        .cursor_pointer()
                                        .underline()
                                        .on_click(move |_, _, cx| cx.open_url(&page)),
                                ),
                            )
                        }),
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
        .when_some(s.data("doctor-error").as_str().filter(|_| !updating), |d, msg| {
            d.child(label(msg.to_owned(), 13., RED).truncate())
        })
        .child(footer);
    dialog_layer(card)
}

fn page_action(cx: &Cx, id: impl Into<SharedString>, face: Div, f: impl Fn(&mut State) + 'static) -> Stateful<Div> {
    let id = id.into();
    action(cx, id.clone(), div().flex_none().child(face).measure(id, cx), f)
}

/// The engine's state as a page tells it: its power, and what a running engine is doing with its models.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum EngineState {
    Power(Power),
    Loading,
    NothingLoaded,
}

impl EngineState {
    pub(super) fn read(s: &State) -> Self {
        match Power::read(s) {
            Power::Running if models::loading(s) => Self::Loading,
            Power::Running if s.nothing_loaded() => Self::NothingLoaded,
            power => Self::Power(power),
        }
    }

    /// The state in a word, and the colour of its hex.
    pub(super) fn status(self) -> (&'static str, u32) {
        match self {
            Self::Loading => ("Loading", WARN),
            Self::NothingLoaded => ("No model loaded", SOFT),
            Self::Power(power) => power.status(),
        }
    }
}

/// What the header adds to a stopped engine's state: the model its start brings up.
fn starts_with(s: &State, power: Power) -> Option<String> {
    if !matches!(power, Power::Stopped | Power::Failed) {
        return None;
    }
    let (StartWith::Chosen(alias) | StartWith::First(alias)) = s.start_with()?;
    Some(format!("· starts with {}", display_name(s, &alias, "")))
}

pub(super) fn header(s: &State, _width: f32, cx: &Cx) -> (String, Div, Div) {
    let power = Power::read(s);
    let (status, color) = match EngineState::read(s) {
        EngineState::NothingLoaded => ("No model loaded. Choose one below.", SOFT),
        state => state.status(),
    };
    let note = starts_with(s, power);
    // the note gives way to the version, rather than pushing it onto a line of its own
    let wrap = note.is_none();
    let state = row().min_w_0().gap(px(8.)).child(label(status, 13., color).flex_none()).when_some(note, |d, note| {
        d.child(label(note, 13., SOFT).min_w_0().truncate().measure("engine-starts-with", cx))
    });
    let version = text(&s.engine["active"]);
    let meta = row().when(wrap, |d| d.flex_wrap()).gap(px(8.)).child(steps::status_hexagon(color)).child(state).when(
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
    let tools = col()
        .flex_none()
        .w(px(84.))
        .items_center()
        .gap(px(5.))
        .measure("engine-actions", cx)
        .child(power.button(s, cx))
        .child(power.caption(s, cx));
    ("Basalt Engine".into(), meta, tools)
}

impl Desktop {
    pub(super) fn engine_confirmation(&self, cx: &Cx) -> Div {
        let (title, description, verb) = models::question(&self.s);
        action_dialog(
            prompt_card().measure("engine-confirmation", cx),
            dialog_body().child(dialog_heading(title)).child(dialog_summary(description)),
            dialog_actions()
                .child(self.dialog_action(cx, "operation-cancel", dialog_cancel(), false, |s| s.modal = None))
                .child(if self.s.confirm_held() {
                    dialog_disabled(verb).debug_selector(|| "operation-held".into()).into_any_element()
                } else {
                    self.dialog_action(cx, "operation-accept", dialog_accept(verb), true, State::confirm_engine)
                        .into_any_element()
                }),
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
            ServerTab::Log => self.log_view(cx),
            ServerTab::Requests => readouts::activity(s, width, false, cx),
            _ => {
                let mut body = col().gap(px(24.));
                let power = Power::read(s);
                if power == Power::Running {
                    body = body.child(if s.frame.is_object() {
                        pages::card().px(px(20.)).pt(px(18.)).pb(px(14.)).child(readouts::summary(s, width - 40., cx))
                    } else {
                        fact("Waiting for engine data…", SOFT)
                    });
                }
                if power != Power::Running || s.frame.is_object() {
                    body = body.child(models::overview(s, power, cx));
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
    use super::{Power, State, advice, issues, json, starts_with};

    #[test]
    fn an_optional_part_that_is_missing_is_no_problem_and_its_guide_is_a_link() {
        let video = json!({"level":"warn","optional":true});
        assert_eq!(issues(&[json!({"level":"ok"}), video.clone()]), 0);
        assert_eq!(issues(&[json!({"level":"warn"}), json!({"level":"error"}), video]), 2);
        let (fix, page) =
            advice("Install FFmpeg 9 to read video (docs/platforms.md#ffmpeg-for-video); images work without it");
        assert_eq!(fix, "Install FFmpeg 9 to read video; images work without it");
        assert!(page.unwrap().ends_with("/docs/platforms.md#ffmpeg-for-video"));
        assert_eq!(
            advice("Free space (or choose another folder)"),
            ("Free space (or choose another folder)".into(), None)
        );
    }

    #[test]
    fn a_stopped_engine_says_which_model_its_start_brings_up() {
        let mut s = State::default();
        let config = |server: &str| {
            json!({"text":format!(r#"{{{server}"models":[
                {{"alias":"qwen4","model":"/m/Qwen4-35B-A3B-NVFP4.basalt"}},
                {{"alias":"mine","model":"/m/Mine-Tune-NVFP4.basalt"}}]}}"#)})
        };
        assert_eq!(starts_with(&s, Power::Stopped), None, "no model configured");
        s.config = config("");
        for power in [Power::Stopped, Power::Failed] {
            assert_eq!(starts_with(&s, power).as_deref(), Some("· starts with Qwen4 35B A3B"));
        }
        for power in [Power::Running, Power::Starting, Power::Stopping, Power::Unknown] {
            assert_eq!(starts_with(&s, power), None);
        }
        s.choose_model("mine");
        assert_eq!(starts_with(&s, Power::Stopped).as_deref(), Some("· starts with Mine Tune"));
        s.config = config(r#""server":{"lazy":true},"#);
        assert_eq!(starts_with(&s, Power::Stopped).as_deref(), Some("· starts with Mine Tune"));
        s.cache.remove("chosen-model");
        assert_eq!(starts_with(&s, Power::Stopped), None, "a lazy engine loads nothing by itself");
    }
}

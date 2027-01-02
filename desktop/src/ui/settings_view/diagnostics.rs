//! The clipboard gets only the fields displayed in the report. Keep logs and machine identifiers out.
use super::{
    engine_view::{EngineState, Power},
    *,
};

fn version_number(value: &V) -> Option<String> {
    let raw = text(value);
    let digits = raw.strip_prefix('v').unwrap_or(raw);
    (digits.len() <= 32 && digits.split('.').all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())))
        .then(|| raw.to_owned())
}

/// What the page shows and Copy report copies, in the same words.
struct Facts {
    desktop: String,
    connection: &'static str,
    manager: Option<String>,
    agent: Option<String>,
    engine: Option<String>,
    /// None when nothing says what the engine does now.
    state: Option<EngineState>,
    driver: Option<String>,
    cuda: Option<String>,
    ram: Option<String>,
    /// The room left in the models folder.
    disk: Option<String>,
    unfinished: Option<usize>,
    /// Each card's memory, when the server has listed its cards.
    gpus: Option<Vec<String>>,
}

fn unknown() -> String {
    "Unknown".into()
}
fn shown(value: &Option<String>) -> String {
    value.clone().unwrap_or_else(unknown)
}
fn state_shown(state: Option<EngineState>) -> (&'static str, u32) {
    state.map_or(("Unknown", SOFT), EngineState::status)
}
fn downloads_shown(count: Option<usize>) -> String {
    match count {
        None => unknown(),
        Some(0) => "None".into(),
        Some(n) => n.to_string(),
    }
}

fn read(s: &State) -> Facts {
    let machine = s.data("/m/v1/machine");
    Facts {
        desktop: format!("{} · {}", env!("CARGO_PKG_VERSION"), platform()),
        connection: if s.connected { "Connected" } else { "Disconnected" },
        manager: version_number(&s.data("/m/v1/hello")["version"]),
        agent: version_number(&s.data("/a/v1/hello")["version"]),
        engine: version_number(&s.engine["active"]),
        // what the engine did before the connection dropped says nothing about it now
        state: Some(EngineState::read(s)).filter(|state| s.connected && *state != EngineState::Power(Power::Unknown)),
        driver: version_number(&machine["driver"]),
        cuda: version_number(&machine["cuda"]),
        ram: machine["ram_mib"].as_f64().map(|n| format!("{:.0} GB", n / 1024.)),
        disk: model_disk(s)["free_mib"].as_f64().map(|n| file_size(n * 1048576.)),
        unfinished: (!s.models.is_null()).then(|| s.unfinished().0),
        gpus: s.hardware["gpus"]
            .as_array()
            .map(|cards| cards.iter().map(|g| engine_view::memory(&g["used_mib"], &g["vram_mib"])).collect()),
    }
}

fn report(s: &State) -> Vec<(String, String)> {
    let f = read(s);
    let mut fields: Vec<(String, String)> = [
        ("Desktop", f.desktop),
        ("Manager connection", f.connection.into()),
        ("Manager version", shown(&f.manager)),
        ("Agent version", shown(&f.agent)),
        ("Engine version", shown(&f.engine)),
        ("Engine state", state_shown(f.state).0.into()),
        ("Driver", shown(&f.driver)),
        ("CUDA", shown(&f.cuda)),
        ("System memory", shown(&f.ram)),
        ("Free model storage", shown(&f.disk)),
        ("Unfinished downloads", downloads_shown(f.unfinished)),
        ("Detected GPUs", f.gpus.as_ref().map_or_else(unknown, |v| v.len().to_string())),
    ]
    .map(|(name, value)| (name.to_owned(), value))
    .into();
    for (i, memory) in f.gpus.into_iter().flatten().enumerate() {
        fields.push((format!("GPU {} memory", i + 1), memory));
    }
    fields
}

pub(in super::super) fn copy_button(s: &State, cx: &Cx) -> Stateful<Div> {
    let summary = report(s).iter().map(|(k, v)| format!("{k}  {v}")).collect::<Vec<_>>().join("\n");
    pages::tool("Copy report", Some("copy")).measure("copy-report", cx).id("copy-report").cursor_pointer().on_click(
        cx.listener(move |ui, _, _, cx| {
            ui.copy_text(summary.clone(), "Report copied.", cx);
        }),
    )
}

/// Where the top card's button leads.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Lead {
    Connections,
    Log,
    Checks,
}

/// The top card: the worst thing the page knows of.
#[derive(Debug, PartialEq)]
struct Summary {
    title: &'static str,
    detail: String,
    /// The colour of the hex before the title. "All good" has none.
    mark: Option<u32>,
    /// The hex pulses while something is on its way.
    pulses: bool,
    lead: Option<Lead>,
}

fn summary(s: &State) -> Summary {
    let say = |title, detail: &str, mark, lead| Summary { title, detail: detail.into(), mark, pulses: false, lead };
    let pulsing = |top: Summary| Summary { pulses: true, ..top };
    let stale = "Hardware and engine details may be out of date.";
    if s.manager_updating() == Some("updating") {
        return pulsing(say("Updating Manager", stale, Some(WARN), None));
    }
    if !s.connected {
        return say("Manager not connected", stale, Some(RED), Some(Lead::Connections));
    }
    let state = EngineState::read(s);
    let color = state.status().1;
    if state == EngineState::Power(Power::Failed) {
        let detail = "Check the last log lines for the cause.";
        return say("The engine failed to start", detail, Some(RED), Some(Lead::Log));
    }
    if s.server["state"] == "running" && list(&s.frame["models"]).iter().any(|m| m["status"]["value"] == "failed") {
        return say("A model did not load", "The engine log says why.", Some(RED), Some(Lead::Log));
    }
    let doctor = s.data("/m/v1/engine/doctor");
    if let Some(error) = s.data("doctor-error").as_str() {
        return say("Check failed", error, Some(WARN), Some(Lead::Checks));
    }
    match engine_view::issues(list(&doctor["lines"])) {
        0 => {}
        1 => return say("Check engine", "1 check needs a look.", Some(WARN), Some(Lead::Checks)),
        n => return say("Check engine", &format!("{n} checks need a look."), Some(WARN), Some(Lead::Checks)),
    }
    let machine = s.data("/m/v1/machine");
    if let Some(problem) = list(&machine["problems"]).first() {
        return say("Check server", text(problem), Some(RED), Some(Lead::Connections));
    }
    let unread = [doctor, machine, s.data("/m/v1/hello"), s.data("/a/v1/hello"), &s.engine, &s.hardware, &s.models]
        .iter()
        .any(|v| v.is_null());
    let reading = "Reading the server's details.";
    match state {
        EngineState::Power(Power::Stopped) => say("Engine stopped", "Start it on the Engine page.", Some(color), None),
        EngineState::Power(Power::Starting) => {
            pulsing(say("Engine starting", "It is not ready yet.", Some(color), None))
        }
        EngineState::Power(Power::Stopping) => say("Engine stopping", "It is shutting down.", Some(color), None),
        EngineState::Loading => say("Loading a model", "It is not ready yet.", Some(color), None),
        EngineState::Power(Power::Unknown) => say("Checking", reading, Some(color), None),
        _ if unread => say("Checking", reading, Some(SOFT), None),
        EngineState::NothingLoaded => say("No model loaded", "Load one on the Engine page.", Some(color), None),
        _ => say("All good", "Nothing needs your attention.", None, None),
    }
}

/// The top card: what is wrong, if anything, beside the Manager's and the engine's states.
fn status_card(s: &State, f: &Facts, wide: bool, cx: &Cx) -> Div {
    let top = summary(s);
    let words = col()
        .min_w_0()
        .when(wide, |d| d.flex_1())
        .child(
            row()
                .gap(px(10.))
                .when_some(top.mark, |d, color| {
                    d.child(if top.pulses {
                        steps::pulsing_hexagon(color, 10., 11.)
                    } else {
                        steps::status_hexagon(color).into_any_element()
                    })
                })
                .child(
                    label(top.title, 22., INK).font_family("BasaltSemibold").line_height(px(28.)).min_w_0().truncate(),
                ),
        )
        .child(label(top.detail, 13., SOFT).line_height(px(20.15)).measure("diagnostic-detail", cx));
    let state = |word: &'static str, color: u32, detail: String| {
        col()
            .flex_none()
            .when(wide, |d| d.items_end())
            .child(
                row()
                    .gap(px(8.))
                    .child(steps::status_hexagon(color))
                    .child(pages::line_name(word).text_color(rgb(color))),
            )
            .child(pages::line_detail(detail))
    };
    let named = |what: &str, version: &Option<String>| match version {
        Some(version) => format!("{what} {version}"),
        None => format!("{what} version unknown"),
    };
    let connection = if s.connected { GREEN } else { RED };
    let (engine, color) = state_shown(f.state);
    let states = row()
        .flex_none()
        .gap(px(32.))
        .child(state(f.connection, connection, named("Manager", &f.manager)).measure("diagnostic-manager", cx))
        .child(state(engine, color, named("Engine", &f.engine)).measure("diagnostic-engine", cx));
    let button = top.lead.map(|lead| {
        let (word, go): (_, fn(&mut State)) = match lead {
            Lead::Connections => ("Connections", |s| s.open_tab(ServerTab::Connections)),
            Lead::Log => ("Engine log", |s| s.open_tab(ServerTab::Log)),
            Lead::Checks => ("Checks", |s| s.modal = Some("engine-checks".into())),
        };
        action(cx, "diagnostic-fix", face(word).measure("diagnostic-fix", cx), go)
    });
    let body = if wide { row().gap(px(32.)) } else { col().items_start().gap(px(14.)) };
    pages::card().measure("diagnostic-status", cx).child(body.p(px(20.)).child(words).child(states).children(button))
}

/// A section's title, with the way to the page that says more at its right.
fn titled(cx: &Cx, name: &'static str, count: Option<usize>, link: (&'static str, &'static str, ServerTab)) -> Div {
    let (id, word, tab) = link;
    row()
        .w_full()
        .flex_none()
        .gap(px(8.))
        .mb(px(10.))
        .child(pages::section_title(name))
        .when_some(count, |d, n| d.child(label(n.to_string(), 13., DIM)))
        .child(div().flex_1())
        .child(pages::tab_link(cx, id, word, tab))
}

fn graphics(s: &State, f: &Facts, width: f32, wide: bool, cx: &Cx) -> Div {
    let cards = list(&s.hardware["gpus"]);
    // one card has the row to itself, more stand in pairs
    let each = if wide && cards.len() > 1 { (width - 40.) * 0.5 } else { width };
    let body = match &f.gpus {
        None => empty(unknown()),
        Some(v) if v.is_empty() => empty("No graphics cards reported."),
        Some(_) => div().flex().flex_wrap().flex_none().w_full().gap(px(if wide { 40. } else { 12. })).children(
            cards.iter().enumerate().map(|(i, g)| {
                let (name, meter) = engine_view::vram(g);
                pages::card()
                    .w(px(each))
                    .p(px(20.))
                    .gap(px(10.))
                    .measure(format!("diagnostic-gpu-{i}"), cx)
                    .child(name)
                    .child(meter)
            }),
        ),
    };
    let count = f.gpus.as_ref().map(Vec::len).filter(|n| *n > 0);
    let link = ("diagnostic-hardware", "Hardware", ServerTab::Hardware);
    col().w_full().flex_none().child(titled(cx, "Graphics cards", count, link)).child(body)
}

pub(super) fn page(s: &State, width: f32, cx: &Cx) -> Div {
    let f = read(s);
    // the width at which the Connections tab puts its two columns side by side
    let wide = width >= 755.;
    let facts = |name: &'static str| pages::card().px(px(20.)).py(px(10.)).measure(name, cx);
    let software =
        col().min_w_0().child(titled(cx, "Software", None, ("diagnostic-log", "Engine log", ServerTab::Log))).child(
            facts("diagnostic-software")
                .child(fact("Basalt Desktop", f.desktop.clone()))
                .child(fact("Agent", shown(&f.agent)))
                .child(fact("Graphics driver", format!("{} · CUDA {}", shown(&f.driver), shown(&f.cuda)))),
        );
    let free = f.disk.as_ref().map_or_else(unknown, |free| format!("{free} free"));
    let storage = col()
        .min_w_0()
        .child(titled(cx, "Memory and storage", None, ("diagnostic-downloads", "Downloads", ServerTab::Downloads)))
        .child(
            facts("diagnostic-storage")
                .child(fact("System memory", shown(&f.ram)))
                .child(fact("Models folder", free))
                .child(fact("Unfinished downloads", downloads_shown(f.unfinished))),
        );
    let columns = if wide {
        div().flex().items_start().gap(px(40.)).child(software.flex_1()).child(storage.flex_1())
    } else {
        col().gap(px(30.)).child(software).child(storage)
    };
    col()
        .flex_none()
        .child(status_card(s, &f, wide, cx))
        .child(graphics(s, &f, width, wide, cx).mt(px(30.)))
        .child(columns.w_full().flex_none().mt(px(30.)))
        .child(
            label("Only what is on this page is copied. Logs, paths and chat content stay private.", 13., DIM)
                .line_height(px(20.15))
                .mt(px(16.)),
        )
}

#[cfg(test)]
pub(super) mod tests {
    use super::{Lead, State, report, summary};
    use serde_json::json;

    /// A connected server that has answered everything, with a running engine and two cards.
    pub(in super::super) fn fine() -> State {
        let mut s = State::default();
        s.connected = true;
        s.cache.insert("/m/v1/hello".into(), json!({"version":"0.2.0"}));
        s.cache.insert("/a/v1/hello".into(), json!({"version":"0.2.0"}));
        s.cache.insert("/m/v1/machine".into(), json!({"driver":"620.85.02","cuda":"13.5","ram_mib":124115}));
        s.cache.insert("/m/v1/engine/doctor".into(), json!({"lines":[{"level":"ok"}]}));
        s.engine = json!({"active":"v0.12.0"});
        s.server = json!({"state":"running"});
        s.models = json!({"local":[]});
        s.hardware = json!({
            "disk":{"free_mib":381793,"total_mib":953344},
            "gpus":[
                {"name":"NVIDIA GeForce RTX 5090","used_mib":21162,"vram_mib":32607},
                {"name":"NVIDIA GeForce RTX 5060 Ti","used_mib":2,"vram_mib":16311}
            ]
        });
        s
    }

    fn lines(s: &State) -> Vec<String> {
        report(s).into_iter().map(|(k, v)| format!("{k}: {v}")).collect()
    }

    #[test]
    fn report_uses_the_units_of_the_page() {
        let desktop = format!("Desktop: {} · {}", env!("CARGO_PKG_VERSION"), super::platform());
        assert_eq!(
            lines(&fine()),
            [
                desktop.as_str(),
                "Manager connection: Connected",
                "Manager version: 0.2.0",
                "Agent version: 0.2.0",
                "Engine version: v0.12.0",
                "Engine state: Running",
                "Driver: 620.85.02",
                "CUDA: 13.5",
                "System memory: 121 GB",
                "Free model storage: 400 GB",
                "Unfinished downloads: None",
                "Detected GPUs: 2",
                "GPU 1 memory: 20.7 / 32 GB",
                "GPU 2 memory: 0.0 / 16 GB",
            ]
        );
    }

    #[test]
    fn report_counts_unfinished_downloads_and_an_empty_card_list() {
        let mut s = fine();
        s.transfers.active.insert("a".into(), json!({"file":"a.basalt","state":"running"}));
        s.hardware["gpus"] = json!([]);
        let lines = lines(&s);
        assert!(lines.contains(&"Unfinished downloads: 1".to_owned()), "{lines:?}");
        assert_eq!(lines.last().unwrap(), "Detected GPUs: 0");
    }

    #[test]
    fn the_tab_reads_again_when_the_manager_comes_back() {
        let mut s = fine();
        s.page = super::Page::Settings;
        s.server_tab = super::ServerTab::Diagnostics;
        s.connected = false;
        s.receive(json!({"event":"stream:status","data":{"state":"open"}}));
        for route in ["/m/v1/hello", "/m/v1/machine", "/m/v1/engine/doctor"] {
            assert!(s.outbox.iter().any(|v| v["args"][1] == route), "{route}");
        }
    }

    #[test]
    fn what_is_not_known_is_not_made_up() {
        let s = State::default();
        let lines = lines(&s);
        assert_eq!(lines[1], "Manager connection: Disconnected");
        for line in &lines[2..] {
            assert!(line.ends_with(": Unknown"), "{line}");
        }
        assert_eq!(lines.len(), 12);
    }

    #[test]
    fn report_excludes_identifiers_logs_and_untrusted_strings() {
        let mut s = State::default();
        s.cache.insert("/m/v1/hello".into(), json!({"version":"0.3.1","name":"private","fingerprint":"private"}));
        s.cache
            .insert("/m/v1/machine".into(), json!({"driver":"570.01","cuda":"12.8\nprivate","problems":["private"]}));
        s.engine = json!({"active":"v1.2.3","path":"private"});
        s.server = json!({"state":"failed","log":"private"});
        s.hardware = json!({"gpus":[{"name":"private","used_mib":42,"vram_mib":1000}],"disk":{"mount":"private"}});
        let fields: std::collections::HashMap<_, _> = report(&s).into_iter().collect();
        assert!(!format!("{fields:?}").contains("private"));
        assert_eq!(fields["GPU 1 memory"], "0.0 / 1 GB");
        assert_eq!(fields["Manager version"], "0.3.1");
        assert_eq!(fields["CUDA"], "Unknown");
        assert_eq!(fields["Engine version"], "v1.2.3");
        assert_eq!(fields["Unfinished downloads"], "Unknown");
    }

    fn top(s: &State) -> (&'static str, Option<Lead>) {
        let top = summary(s);
        (top.title, top.lead)
    }

    #[test]
    fn the_top_card_says_the_worst_thing_first() {
        let mut s = fine();
        assert_eq!(top(&s), ("All good", None));
        assert_eq!(summary(&s).mark, None);

        s.frame = json!({"models":[{"id":"a","status":{"value":"unloaded"}}]});
        assert_eq!(top(&s), ("No model loaded", None));
        s.frame = json!({"models":[{"id":"a","status":{"value":"loading"}}]});
        assert_eq!(top(&s), ("Loading a model", None));
        s.server = json!({"state":"starting"});
        assert_eq!(top(&s), ("Engine starting", None));
        s.server = json!({"state":"stopping"});
        assert_eq!(top(&s), ("Engine stopping", None));
        s.server = json!({"state":"stopped"});
        assert_eq!(top(&s), ("Engine stopped", None));

        s.cache.insert("/m/v1/machine".into(), json!({"problems":["The driver is too old."]}));
        assert_eq!(top(&s), ("Check server", Some(Lead::Connections)));
        assert_eq!(summary(&s).detail, "The driver is too old.");
        let checks = json!({"lines":[{"level":"warn"},{"level":"error"},{"level":"warn","optional":true}]});
        s.cache.insert("/m/v1/engine/doctor".into(), checks);
        assert_eq!(top(&s), ("Check engine", Some(Lead::Checks)));
        assert_eq!(summary(&s).detail, "2 checks need a look.");
        s.cache.insert("doctor-error".into(), json!("The engine did not answer."));
        assert_eq!(top(&s), ("Check failed", Some(Lead::Checks)));

        s.server = json!({"state":"running"});
        s.frame = json!({"models":[{"id":"a","status":{"value":"failed"}}]});
        assert_eq!(top(&s), ("A model did not load", Some(Lead::Log)));
        s.server = json!({"state":"failed"});
        assert_eq!(top(&s), ("The engine failed to start", Some(Lead::Log)));
        s.connected = false;
        assert_eq!(top(&s), ("Manager not connected", Some(Lead::Connections)));
    }

    #[test]
    fn all_good_waits_for_every_answer() {
        let mut s = State::default();
        s.connected = true;
        assert_eq!(top(&s).0, "Checking");
        for route in ["/m/v1/hello", "/a/v1/hello", "/m/v1/machine", "/m/v1/engine/doctor"] {
            let mut s = fine();
            s.cache.remove(route);
            assert_eq!(top(&s).0, "Checking", "{route}");
        }
        let mut s = fine();
        s.hardware = json!(null);
        assert_eq!(top(&s).0, "Checking");
    }
}

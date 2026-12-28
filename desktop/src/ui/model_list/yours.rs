//! The rows of Your Models: one config entry each, with its state, its step while it loads, and what can be done to it.
use super::*;
use basalt_desktop::model_rows::{ModelRow, Standing, Step};

/// The models that can be run here, as the rows of the list.
pub(super) fn rows(s: &State) -> Vec<Model<'_>> {
    let q = s.field("search").trim().to_lowercase();
    let catalog = list(&s.models["catalog"]["models"]);
    let mut rows: Vec<Model> = s
        .model_rows()
        .into_iter()
        .map(|entry| {
            let local = list(&s.models["local"]).iter().find(|p| p["path"] == entry.path.as_str());
            let model = local.map(|p| text(&p["model"])).filter(|id| !id.is_empty());
            Model {
                catalog: model.and_then(|id| catalog.iter().find(|m| m["id"] == id)),
                local,
                loaded: entry.standing == Standing::Loaded,
                title: engine_view::display_name(s, &entry.alias, &entry.path),
                entry: Some(entry),
                ..Default::default()
            }
        })
        .collect();
    rows.retain(|r| q.is_empty() || r.matches(&q));
    rows
}

/// A model that is loaded or on its way goes first in the list.
pub(super) fn leads(r: &Model) -> bool {
    r.entry.as_ref().is_some_and(|e| matches!(e.standing, Standing::Loaded | Standing::Coming(_)))
}

/// A row's state in words and its colour. An unloaded model has none: its fit says what loading it would do.
pub(super) fn state_word(s: &State, entry: &ModelRow) -> Option<(String, u32)> {
    Some(match &entry.standing {
        Standing::Loaded => ("Loaded".into(), GREEN),
        Standing::Asleep => ("Asleep".into(), WARN),
        Standing::Failed(_) => ("Did not load".into(), RED),
        Standing::Missing => ("File missing".into(), RED),
        Standing::Unloaded => return None,
        Standing::Coming(step) => (
            match step {
                Step::Measuring => "Measuring fit".into(),
                Step::StartingEngine => "Starting engine".into(),
                Step::RestartingEngine => "Restarting engine".into(),
                Step::Waiting => "Waiting for a reply".into(),
                Step::Switching(from) => format!("Switching from {}", engine_view::display_name(s, from, "")),
                Step::Loading(Some(percent)) => format!("Loading {percent}%"),
                Step::Loading(None) => "Loading".into(),
            },
            WARN,
        ),
    })
}

/// What a row adds under its details: why its model did not load, or the file its entry looks for.
pub(super) fn message(entry: &ModelRow) -> Option<String> {
    match &entry.standing {
        Standing::Failed(reason) if !reason.is_empty() => Some(reason.clone()),
        Standing::Missing => Some(format!("{} is not on this machine.", entry.path)),
        _ => None,
    }
}

/// The action a row leads with, as a word in a frame.
fn lead(
    cx: &Cx,
    i: usize,
    kind: &'static str,
    title: &'static str,
    run: impl Fn(&mut State) + 'static,
) -> Stateful<Div> {
    let face = label(title, 13., INK)
        .px(px(11.))
        .line_height(px(28.))
        .rounded(px(6.))
        .border_1()
        .border_color(rgb(0x333539))
        .hover(|d| d.bg(rgb(CARD)));
    action(cx, SharedString::from(format!("model-{kind}-{i}")), face, run)
        .debug_selector(move || format!("{kind}-{i}"))
        .on_click(|_, _, cx| cx.stop_propagation())
}

impl Desktop {
    pub(super) fn entry_actions(&self, i: usize, r: &Model, entry: &ModelRow, cx: &Cx) -> Div {
        let mut acts =
            row().measure(format!("model-actions-{i}"), cx).justify_end().flex_none().gap(px(3.)).min_w(px(ACTIONS));
        let load = |title| {
            let row = entry.clone();
            lead(cx, i, "load", title, move |s| s.load_row(&row))
        };
        let alias = entry.alias.clone();
        acts = match &entry.standing {
            Standing::Loaded => acts
                .child({
                    let alias = alias.clone();
                    lead(cx, i, "chat", "Chat", move |s| s.chat_with(&alias))
                })
                .child(row_button(cx, i, "bench", "bench", format!("Benchmark {}", r.name()), State::open_benchmark))
                .child(row_button(cx, i, "unload", "stop", format!("Unload {}", r.name()), move |s| {
                    s.ask_engine_for("unload", Some(&alias))
                })),
            Standing::Asleep => {
                acts.child(lead(cx, i, "wake", "Wake", move |s| s.ask_engine_for("wake", Some(&alias))))
            }
            Standing::Coming(_) => acts.child(
                label("Loading…", 13., DIM).px(px(11.)).line_height(px(30.)).measure(format!("model-loading-{i}"), cx),
            ),
            Standing::Failed(_) => {
                acts.child(lead(cx, i, "log", "Open log", |s| s.open_tab(ServerTab::Log))).child(load("Load"))
            }
            Standing::Unloaded => acts.child(load("Load")),
            Standing::Missing => acts,
        };
        if let Some(id) = Some(r.id()).filter(|id| !id.is_empty() && r.local.is_some()) {
            let model = id.to_owned();
            acts = acts.child(row_button(cx, i, "gear", "sliders", format!("Settings for {}", r.name()), move |s| {
                s.open_model(&model)
            }));
        }
        acts
    }
}

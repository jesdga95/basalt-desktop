use super::*;
use basalt_desktop::entry::config;
use std::sync::LazyLock;

struct Model {
    id: String,
    name: String,
    status: &'static str,
}

/// The pack file behind a model: the path the caller knows, else the one the engine launched under that alias, else
/// the one the config gives it.
fn pack_file(s: &State, id: &str, file: &str) -> String {
    if !file.is_empty() {
        return file.to_owned();
    }
    if let Some(path) = s.server["launched_packs"][id.to_ascii_lowercase()].as_str() {
        return path.to_owned();
    }
    config(text(&s.config["text"]))
        .ok()
        .and_then(|cfg| {
            list(&cfg["models"])
                .iter()
                .find(|m| text(&m["alias"]).eq_ignore_ascii_case(id))
                .map(|m| text(&m["model"]).to_owned())
        })
        .unwrap_or_default()
}

/// The name a model shows in the app: its pack's, or its alias when another model of the config shows the same one.
pub(in super::super) fn display_name(s: &State, id: &str, file: &str) -> String {
    let name = pack_name(s, id, file);
    let shared = !id.is_empty()
        && config(text(&s.config["text"])).is_ok_and(|cfg| {
            list(&cfg["models"]).iter().any(|m| {
                let alias = text(&m["alias"]);
                !alias.eq_ignore_ascii_case(id) && pack_name(s, alias, text(&m["model"])) == name
            })
        });
    if shared { id.to_owned() } else { name }
}

/// The name of a pack, the one the Models page shows: the catalog's, else the one in the pack's own header, else its
/// file name without the pack suffix.
pub(in super::super) fn pack_name(s: &State, id: &str, file: &str) -> String {
    let file = pack_file(s, id, file);
    let name = file.rsplit(['/', '\\']).next().unwrap_or_default();
    let catalog =
        |id: &str| list(&s.models["catalog"]["models"]).iter().find(|m| m["id"] == id).and_then(|m| m["name"].as_str());
    let mut same = list(&s.models["local"]).iter().filter(|p| !name.is_empty() && p["file"] == name);
    let pack = list(&s.models["local"]).iter().find(|p| !file.is_empty() && p["path"] == file.as_str()).or_else(|| {
        let first = same.next();
        first.filter(|_| same.next().is_none())
    });
    if let Some(p) = pack {
        if let Some(n) = p["model"].as_str().and_then(catalog) {
            return n.into();
        }
        if let Some(n) = p["name"].as_str().filter(|n| !n.is_empty()) {
            return n.into();
        }
    }
    if let Some(n) = s.pack_model(name).and_then(|m| m["name"].as_str()) {
        return n.into();
    }
    static PACK: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"(?i)[-_.](nvfp4|mxfp\d|fp\d+|bf16|f16|i?q\d\w*)([-_.].*)?$").unwrap());
    let base = if name.is_empty() { id } else { name };
    let base = base.strip_suffix(".basalt").unwrap_or(base);
    PACK.replace(base, "").split(['-', '_']).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ")
}

/// What the engine confirmation asks: its title, what happens, and the word on its button.
pub(super) fn question(s: &State) -> (String, String, &'static str) {
    let request = s.data("engine-confirm");
    let model = request["target"].as_str().unwrap_or("the model");
    // the engine refuses both while it answers: the dialog says so and waits, in place of a refusal after the click
    let held = |then: &str| {
        let name = request["target"].as_str().map_or_else(|| "The model".into(), |id| display_name(s, id, ""));
        format!("{name} is answering a request. It can be {then} when the reply ends.")
    };
    match text(&request["op"]) {
        "load" => {
            let name = display_name(s, model, "");
            let current =
                list(&request["loaded"]).iter().map(|id| display_name(s, text(id), "")).collect::<Vec<_>>().join(", ");
            let risky = s.pack_fails_fit(&pack_file(s, model, ""));
            let warning =
                if risky { "This pack doesn’t fit the measured layout. Check Model settings first. " } else { "" };
            let wait = if s.answering() { " Wait for the reply to finish." } else { "" };
            (
                format!("Load {name}?"),
                format!(
                    "{warning}This may unload {current}. If the switch leaves the engine empty, Basalt tries to restore a single active model.{wait}"
                ),
                if risky { "Load anyway" } else { "Load" },
            )
        }
        "sleep" if s.answering() => (format!("Put {model} to sleep?"), held("put to sleep"), "Sleep"),
        "unload" if s.answering() => (format!("Unload {model}?"), held("unloaded"), "Unload"),
        "sleep" => (
            format!("Put {model} to sleep?"),
            "This frees VRAM. The model wakes on the next request, which may take a little longer.".into(),
            "Sleep",
        ),
        "unload" => (
            format!("Unload {model}?"),
            "The engine stays running. This model will need to load again before it can respond.".into(),
            "Unload",
        ),
        "restart" => {
            let running = text(&request["model"]);
            let effect = if running.is_empty() {
                "This interrupts active requests.".into()
            } else {
                format!("This unloads {} and interrupts active requests.", display_name(s, running, ""))
            };
            (format!("Restart the engine with {}?", text(&request["name"])), effect, "Restart")
        }
        _ => {
            ("Stop the engine?".into(), "This interrupts active requests and unloads all models.".into(), "Stop engine")
        }
    }
}

fn failure_hint(s: &State, id: &str) -> String {
    let reason = list(&s.frame["models"])
        .iter()
        .find(|m| m["id"] == id)
        .map(|m| text(&m["status"]["error"]))
        .unwrap_or_default();
    if reason.contains("--max-context") || reason.contains("out of memory") || reason.contains("MiB short") {
        "Not enough memory. Lower the context or change KV precision in Model settings, then load again.".into()
    } else if reason.is_empty() {
        "Open the Engine log to see why this model did not load.".into()
    } else {
        reason.to_owned()
    }
}

/// A running engine's model state in words, as the Engine page and the composer's model menu show it.
pub(in super::super) fn model_status(m: &V) -> &'static str {
    match text(&m["status"]["value"]) {
        "loaded" if m["asleep"] == true => "Asleep",
        "loaded" => "Loaded",
        "loading" => "Loading",
        "failed" => "Failed",
        "unloaded" => "Unloaded",
        _ => "Checking",
    }
}

/// The colour of a model state's hex.
pub(in super::super) fn status_color(status: &str) -> u32 {
    match status {
        "Loaded" => GREEN,
        "Failed" => RED,
        "Starting" | "Stopping" | "Loading" | "Asleep" => WARN,
        _ => SOFT,
    }
}

fn rows_for(s: &State, power: Power) -> Vec<Model> {
    let mut rows = Vec::new();
    if power == Power::Running {
        for m in list(&s.frame["models"]) {
            let id = text(&m["id"]);
            if id.is_empty() {
                continue;
            }
            let status = match model_status(m) {
                "Unloaded" if s.loading_model().eq_ignore_ascii_case(id) => "Loading",
                status => status,
            };
            rows.push(Model { id: id.into(), name: display_name(s, id, ""), status });
        }
        if rows.is_empty() && !s.model().is_empty() {
            rows.push(Model {
                id: String::new(),
                name: display_name(s, s.model(), text(&s.frame["engine"]["model"])),
                status: "Loaded",
            });
        }
    }
    if rows.is_empty()
        && let Ok(cfg) = config(text(&s.config["text"]))
    {
        for m in list(&cfg["models"]) {
            let file = text(&m["model"]);
            if file.is_empty() {
                continue;
            }
            let name = display_name(s, text(&m["alias"]), file);
            let status = match power {
                Power::Running => "Unloaded",
                Power::Starting => "Starting",
                Power::Stopping => "Stopping",
                _ => "Configured",
            };
            rows.push(Model { id: String::new(), name, status });
        }
    }
    rows
}

pub(super) fn overview(s: &State, power: Power, cx: &Cx) -> Div {
    let models = rows_for(s, power);
    let mut body = rows().measure("engine-status", cx);
    if power == Power::Failed {
        let msg = s.server["error"].as_str().filter(|m| !m.is_empty()).unwrap_or("The engine stopped with an error.");
        body = body.child(label(msg.to_owned(), 14., RED).mb(px(10.)));
    }
    if models.is_empty() {
        return body.child(match power {
            Power::Stopped | Power::Failed => {
                line("No model configured", "Choose a model on the Models page to get started.")
            }
            Power::Running => fact("No model loaded", SOFT),
            _ => fact(power.status().0, SOFT),
        });
    }
    let heading = |count: usize| {
        row().gap(px(9.)).child(pages::section_title("Models")).child(label(count.to_string(), 12., SOFT))
    };
    // the models of the config, each with what the Models page offers for it
    let mut entries: Vec<_> = s.model_rows().into_iter().filter(|r| r.configured).collect();
    entries.sort_by_key(|r| !s.leads(&r.alias));
    if !entries.is_empty() {
        return body.child(heading(entries.len())).children(entries.into_iter().enumerate().map(|(i, entry)| {
            let name = pack_name(s, &entry.alias, &entry.path);
            let alias = Some(entry.alias.clone()).filter(|a| !a.is_empty() && *a != name);
            let title = col()
                .min_w_0()
                .flex_1()
                .child(
                    row()
                        .min_w_0()
                        .gap(px(9.))
                        .child(pages::line_name(name.clone()).min_w_0())
                        .children(alias.map(|a| label(a, 13., SOFT).flex_none())),
                )
                .children(model_list::message(&entry).map(|why| {
                    label(why, 13., SOFT).line_height(px(20.15)).min_w_0().measure(format!("engine-message-{i}"), cx)
                }));
            // an unloaded model says nothing: its Load does
            let state = model_list::state_word(s, &entry).map(|(word, color)| {
                row().flex_none().gap(px(7.)).child(steps::status_hexagon(color)).child(label(word, 13., color))
            });
            info_row().items_center().measure(format!("engine-model-{i}"), cx).child(title).children(state).child(
                row()
                    .flex_none()
                    .justify_end()
                    .gap(px(3.))
                    .min_w(px(150.))
                    .children(model_list::buttons(cx, i, &entry, &name)),
            )
        }));
    }
    body.child(heading(models.len())).children(models.into_iter().enumerate().map(|(i, m)| {
        let color = status_color(m.status);
        let row = info_row()
            .measure(format!("engine-model-{i}"), cx)
            .child(pages::line_name(m.name).min_w_0().flex_1())
            .child(row().gap(px(7.)).child(steps::status_hexagon(color)).child(label(m.status, 13., color)));
        if m.status == "Failed" {
            let hint = SharedString::from(failure_hint(s, &m.id));
            row.id(("failed-model", i)).tooltip(move |_, cx| cx.new(|_| Tip(hint.clone())).into()).into_any_element()
        } else {
            row.into_any_element()
        }
    }))
}

/// The model row whose name was just copied, and the timer that puts its indicator back.
#[derive(Default)]
pub(in super::super) struct ModelCopied {
    pub(in super::super) id: Option<String>,
    _timer: Option<Task<()>>,
}
impl Global for ModelCopied {}

fn copy_name(cx: &Cx, index: usize, name: String, value: String) -> Stateful<Div> {
    let copied = cx.try_global::<ModelCopied>().is_some_and(|c| c.id.as_deref() == Some(value.as_str()));
    let badge = icon(if copied { "check" } else { "copy" })
        .size(px(13.))
        .text_color(rgb(if copied { GREEN } else { DIM }))
        .when(!copied, |d| d.opacity(0.).group_hover("engine-model-copy", |d| d.opacity(1.)));
    row()
        .group("engine-model-copy")
        .flex_1()
        .min_w_0()
        .h(px(32.))
        .px(px(6.))
        .gap(px(6.))
        .rounded(px(6.))
        .child(label(name, 13., INK).font_family("BasaltMedium").line_height(px(20.15)).min_w_0().truncate())
        .child(badge)
        .when(copied, |d| {
            d.child(
                label("Copied", 12., GREEN)
                    .line_height(px(18.6))
                    .flex_none()
                    .measure(format!("engine-copied-{index}"), cx),
            )
        })
        .measure(format!("engine-copy-{index}"), cx)
        .id(("engine-copy", index))
        .cursor_pointer()
        .tooltip(|_, cx| cx.new(|_| Tip("Copy the name the API uses".into())).into())
        .on_click(cx.listener(move |_, _, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(value.clone()));
            let delay = cx.background_executor().timer(std::time::Duration::from_millis(1500));
            let mine = value.clone();
            let timer = cx.spawn(async move |this, cx| {
                delay.await;
                let _ = this.update(cx, |_, cx| {
                    if cx.try_global::<ModelCopied>().is_some_and(|c| c.id.as_deref() == Some(mine.as_str())) {
                        cx.global_mut::<ModelCopied>().id = None;
                    }
                    cx.notify();
                });
            });
            cx.set_global(ModelCopied { id: Some(value.clone()), _timer: Some(timer) });
            cx.notify();
        }))
}

fn operation(cx: &Cx, index: usize, id: &str, op: &'static str, title: &'static str) -> Stateful<Div> {
    let key = if index == 0 { format!("engine-{op}") } else { format!("engine-{op}-{index}") };
    let target = (!id.is_empty()).then(|| id.to_owned());
    let face = label(title, 13., INK).px(px(9.)).line_height(px(32.)).rounded(px(6.)).hover(|d| d.bg(rgb(0x303135)));
    page_action(cx, key, face, move |s| match (op, target.as_deref()) {
        ("load", Some(id)) => s.load_model(id),
        _ => {
            s.modal = None;
            s.ask_engine_for(op, target.as_deref());
        }
    })
}

/// Caption words for a running engine: how many models it holds.
pub(super) fn models_caption(count: usize) -> String {
    match count {
        0 => "No models".into(),
        1 => "1 model".into(),
        n => format!("{n} models"),
    }
}

/// The action keys a model row offers, by its status.
pub(super) fn row_actions(status: &str) -> &'static [&'static str] {
    match status {
        "Loaded" => &["sleep", "unload"],
        "Asleep" => &["wake", "unload"],
        "Unloaded" | "Failed" => &["load"],
        _ => &[],
    }
}

/// A model is being loaded: the engine says so, or it was just asked.
pub(super) fn loading(s: &State) -> bool {
    list(&s.frame["models"]).iter().any(|m| model_status(m) == "Loading") || !s.loading_model().is_empty()
}

/// The caption under the running mark: "N MODELS" with a dropdown listing every model and its actions.
pub(super) fn controls(s: &State, cx: &Cx) -> Div {
    let open = s.modal.as_deref() == Some("engine-model-menu");
    if !open && !s.frame.is_object() {
        return super::core::caption("Running");
    }
    let count = list(&s.frame["models"]).iter().filter(|m| !text(&m["id"]).is_empty()).count();
    let count = if count == 0 && !s.model().is_empty() { 1 } else { count };
    let word = if loading(s) { "Loading".to_owned() } else { models_caption(count) };
    let trigger =
        row().gap(px(5.)).pt(px(3.)).h(px(17.)).child(super::core::caption_text(&word)).child(fields_view::chevron());
    let trigger = overlays::menu_trigger(cx, "engine-model-toggle", trigger, open, |s| {
        s.modal = Some("engine-model-menu".into())
    })
    .debug_selector(|| "engine-model-toggle".into());
    let root = div().relative().flex_none().child(trigger);
    if !open {
        return root;
    }
    let models = rows_for(s, Power::Running);
    let items = scroll("engine-model-items")
        .flex_initial()
        .w_full()
        .max_h(px(600.))
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .when(models.is_empty(), |d| d.child(fact("No model loaded", SOFT).p(px(10.))))
        .children(models.into_iter().enumerate().map(|(i, m)| {
            let op = |key, title| operation(cx, i, &m.id, key, title);
            let value = if m.id.is_empty() { m.name.clone() } else { m.id.clone() };
            let color = status_color(m.status);
            let hex = div().flex_none().ml(px(6.)).child(if m.status == "Loading" {
                steps::pulsing_hexagon(color, 10., 11.)
            } else {
                steps::status_hexagon(color).into_any_element()
            });
            let line = row().flex_none().py(px(5.)).pl(px(4.)).gap(px(4.)).items_center().child(hex).child(copy_name(
                cx,
                i,
                m.name.clone(),
                value,
            ));
            let actions = row_actions(m.status);
            let line = line.when(m.status == "Failed", |d| {
                let hint = SharedString::from(failure_hint(s, &m.id));
                d.child(
                    label("Failed", 13., RED)
                        .id(("load-failure", i))
                        .tooltip(move |_, cx| cx.new(|_| Tip(hint.clone())).into()),
                )
            });
            if actions.is_empty() {
                let word = if m.status == "Loading" { "Loading…" } else { m.status };
                return line.child(label(word, 13., color).mr(px(8.)));
            }
            actions.iter().fold(line, |line, key| {
                let title = match *key {
                    "sleep" => "Sleep",
                    "wake" => "Wake",
                    "unload" => "Unload",
                    _ => "Load",
                };
                line.child(op(key, title))
            })
        }));
    let menu = overlays::popover(div().child(items), cx).w(px(344.)).measure("engine-model-menu", cx);
    root.child(div().absolute().top(px(31.)).right_0().child(deferred(
        anchored().anchor(Anchor::TopRight).snap_to_window_with_margin(Edges::all(px(8.))).child(menu),
    )))
}

#[cfg(test)]
mod tests {
    use super::{Power, State, display_name, json, models_caption, question, row_actions, rows_for};

    #[test]
    fn a_switch_names_both_models_and_warns_about_the_measured_pack() {
        let mut s = State::default();
        s.server = json!({"state":"running","launched_packs":{"target":"/m/b.basalt"}});
        s.models = json!({"local":[{"path":"/m/b.basalt","file":"b.basalt","model":"b","name":"Large"}]});
        s.frame = json!({"models":[{"id":"current","status":{"value":"loaded"}},
            {"id":"target","status":{"value":"failed","error":"--max-context 65536 needs 3435 MiB"}}]});
        s.load_model("target");
        assert_eq!(question(&s).2, "Load");
        s.plans.answers.insert("b".into(), json!({"memory":{"verdict":"no"}}));
        let (title, effect, button) = question(&s);
        assert!(title.contains("Large") && effect.contains("current") && effect.contains("doesn’t fit"));
        assert_eq!(button, "Load anyway");
        assert!(super::failure_hint(&s, "target").contains("Lower the context"));
    }

    /// A model the running engine does not know needs a restart: the dialog says that it starts again, and with what.
    #[test]
    fn a_restart_for_another_model_names_it_and_the_one_it_unloads() {
        let mut s = State::default();
        s.config = json!({"text":r#"{"models":[{"alias":"qwen4","model":"/m/Qwen4-35B-A3B-NVFP4.basalt"}]}"#});
        s.cache.insert(
            "engine-confirm".into(),
            json!({"op":"restart","name":"Inkling 2 Mini","model":"qwen4","target":null}),
        );
        let (title, effect, verb) = question(&s);
        assert_eq!(title, "Restart the engine with Inkling 2 Mini?");
        assert_eq!(effect, "This unloads Qwen4 35B A3B and interrupts active requests.");
        assert_eq!(verb, "Restart");
        s.cache.get_mut("engine-confirm").unwrap()["model"] = json!("");
        assert_eq!(question(&s).1, "This interrupts active requests.");
        s.cache.insert("engine-confirm".into(), json!({"op":"stop","model":"qwen4","target":null}));
        assert_eq!(question(&s).0, "Stop the engine?");
    }

    /// While the engine answers it refuses to unload or sleep: the dialog says so before the click, with the model's name.
    #[test]
    fn unload_and_sleep_say_that_the_model_is_answering() {
        let mut s = State::default();
        s.config = json!({"text":r#"{"models":[{"alias":"qwen4","model":"/m/Qwen4-35B-A3B-NVFP4.basalt"}]}"#});
        s.frame = json!({"slots":[{"state":"idle"},{"is_processing":true}]});
        for (op, effect) in [
            ("unload", "Qwen4 35B A3B is answering a request. It can be unloaded when the reply ends."),
            ("sleep", "Qwen4 35B A3B is answering a request. It can be put to sleep when the reply ends."),
        ] {
            s.cache.insert("engine-confirm".into(), json!({"op":op,"model":"qwen4","target":"qwen4"}));
            assert_eq!(question(&s).1, effect);
        }
        s.frame = json!({"slots":[{"state":"idle"}]});
        assert!(question(&s).1.starts_with("This frees VRAM."));
    }

    #[test]
    fn caption_counts_models() {
        assert_eq!(models_caption(0), "No models");
        assert_eq!(models_caption(1), "1 model");
        assert_eq!(models_caption(2), "2 models");
    }
    #[test]
    fn menu_rows_offer_actions_by_model_state() {
        assert_eq!(row_actions("Loaded"), ["sleep", "unload"]);
        assert_eq!(row_actions("Asleep"), ["wake", "unload"]);
        assert_eq!(row_actions("Unloaded"), ["load"]);
        assert_eq!(row_actions("Failed"), ["load"]);
        assert!(row_actions("Loading").is_empty());
    }

    #[test]
    fn names_follow_the_pack_not_a_family_prefix() {
        let mut s = State::default();
        s.models = json!({"catalog":{"models":[
            {"id":"Qwen3.8-Flash-Next","name":"Qwen3.8 Flash-Next"},
            {"id":"Qwen3.8-27B","name":"Qwen3.8 27B"},
            {"id":"Gemma-4-26B-A4B","name":"Gemma 4 26B A4B"},
            {"id":"Gemma-4-12B","name":"Gemma 4 12B"}]},
            "local":[
            {"path":"/m/Qwen3.8-27B-QUASAR-NVFP4.basalt","file":"Qwen3.8-27B-QUASAR-NVFP4.basalt","model":"Qwen3.8-27B"},
            {"path":"/m/Gemma-4-12B-it-F8.basalt","file":"Gemma-4-12B-it-F8.basalt","model":"Gemma-4-12B"},
            {"path":"/m/Mine.basalt","file":"Mine.basalt","name":"My Tune"}]});
        s.config = json!({"text":r#"{"models":[
            {"alias":"qwen3","model":"/m/Qwen3.8-27B-QUASAR-NVFP4.basalt"},
            {"alias":"gemma","model":"/m/Gemma-4-12B-it-F8.basalt"},
            {"alias":"mine","model":"/m/Mine.basalt"},
            {"alias":"other","model":"/m/Other-Tune-NVFP4.basalt"}]}"#});
        assert_eq!(display_name(&s, "qwen3", ""), "Qwen3.8 27B");
        assert_eq!(display_name(&s, "gemma", ""), "Gemma 4 12B");
        assert_eq!(display_name(&s, "mine", ""), "My Tune");
        assert_eq!(display_name(&s, "other", ""), "Other Tune");
        s.server = json!({"launched_packs":{"gemma":"/m/Swapped-In-NVFP4.basalt"}});
        assert_eq!(display_name(&s, "gemma", ""), "Swapped In");
        assert_eq!(display_name(&s, "unknown-alias", ""), "unknown alias");
    }
    #[test]
    fn models_that_would_show_the_same_name_show_their_aliases() {
        let mut s = State::default();
        s.config = json!({"text":r#"{"models":[
            {"alias":"fast","model":"/m/Tune-NVFP4.basalt","gpu-mode":"tensor"},
            {"alias":"images","model":"/m/Tune-NVFP4.basalt","vision":"dynamic"},
            {"alias":"other","model":"/m/Other-NVFP4.basalt"}]}"#});
        let names = |s: &State, power| rows_for(s, power).into_iter().map(|m| m.name).collect::<Vec<_>>();
        assert_eq!(names(&s, Power::Stopped), ["fast", "images", "Other"]);
        s.frame = json!({"models":[{"id":"fast"},{"id":"images"},{"id":"other"}]});
        assert_eq!(names(&s, Power::Running), ["fast", "images", "Other"]);
    }
    #[test]
    fn configured_models_and_live_models_are_separate_from_the_heading() {
        let mut s = State::default();
        s.models = json!({"catalog":{"models":[{"id":"Qwen4-35B-A3B","name":"Qwen4 35B A3B"}]}});
        s.config = json!({"text":r#"{"models":[{"model":"Qwen4-35B-A3B.basalt"},{"model":"/models/Local-Pack-NVFP4.basalt"}]}"#});
        let configured = rows_for(&s, Power::Stopped);
        assert_eq!(configured[0].name, "Qwen4 35B A3B");
        assert_eq!(configured[1].name, "Local Pack");
        s.frame = json!({"models":[{"id":"qwen4","status":{"value":"loaded"}},{"id":"demo","status":{"value":"loaded"},"asleep":true}]});
        let live = rows_for(&s, Power::Running);
        assert_eq!(live[0].status, "Loaded");
        assert_eq!(live[1].status, "Asleep");
        assert_eq!(live[1].id, "demo");
    }
}

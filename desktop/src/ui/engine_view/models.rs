use super::*;

struct Model {
    id: String,
    name: String,
    status: &'static str,
}

/// What the engine confirmation asks: its title, what happens, and the word on its button.
pub(super) fn question(s: &State) -> (String, String, &'static str) {
    let request = s.data("engine-confirm");
    let model = request["target"].as_str().unwrap_or("the model");
    // the engine refuses both while it answers: the dialog says so and waits, in place of a refusal after the click
    let held = |then: &str| {
        let name = request["target"].as_str().map_or_else(|| "The model".into(), |id| s.display_name(id, ""));
        format!("{name} is answering a request. It can be {then} when the reply ends.")
    };
    match text(&request["op"]) {
        "load" => {
            let name = s.display_name(model, "");
            let mut loaded: Vec<_> = list(&request["loaded"]).iter().map(text).collect();
            if loaded.is_empty() {
                loaded = s.loaded_aliases();
            }
            let current = loaded.iter().map(|id| s.display_name(id, "")).collect::<Vec<_>>().join(" and ");
            let path = s.pack_file(model, "");
            let risky = s.pack_fails_fit(&path);
            let warning = match s.pack_fits_on_more(&path) {
                Some(cards) => format!(
                    "{name} is set to 1 GPU, where it doesn’t fit. It fits on {cards}: choose them in Model settings first. "
                ),
                None if risky => "This pack doesn’t fit the measured layout. Check Model settings first. ".into(),
                None if s.pack_fit_pending(&path) => format!("Basalt hasn’t checked yet whether {name} fits. "),
                None => String::new(),
            };
            let effect = if current.is_empty() && s.answering() {
                format!("A chat is still waiting for its reply. When it is done, you can switch to {name}.")
            } else if current.is_empty() {
                "No other model is loaded.".into()
            } else if s.answering() {
                format!("{current} is still answering. When it is done, you can switch to {name}.")
            } else if s.keeps_several() {
                format!("This may unload {current}.")
            } else {
                format!("This unloads {current}.")
            };
            let back = comes_back(s, &name);
            (format!("Load {name}?"), format!("{warning}{effect}{back}"), if risky { "Load anyway" } else { "Load" })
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
        // from Model settings, which are open under it
        "settings" => {
            let name = s.display_name(text(&s.editor.original["alias"]), text(&s.editor.original["model"]));
            let warning = match s.settings_fit_on() {
                Some(cards) => format!("{name} is set to 1 GPU, where it doesn’t fit. It fits on {cards}."),
                None => format!("{name} doesn’t fit with these settings."),
            };
            let running = text(&request["model"]);
            let effect = if running.is_empty() {
                String::new()
            } else if s.edits_loaded_model() {
                " It is loaded now, and this ends it and interrupts active requests.".into()
            } else {
                let back = comes_back(s, &name);
                format!(" This unloads {} and interrupts active requests.{back}", s.display_name(running, ""))
            };
            (format!("Restart with {name}?"), format!("{warning}{effect}"), "Restart anyway")
        }
        "restart" => {
            let (running, name) = (text(&request["model"]), text(&request["name"]));
            let effect = if running.is_empty() {
                "This interrupts active requests.".into()
            } else {
                let back = comes_back(s, name);
                format!("This unloads {} and interrupts active requests.{back}", s.display_name(running, ""))
            };
            (format!("Restart the engine with {name}?"), effect, "Restart")
        }
        _ => {
            ("Stop the engine?".into(), "This interrupts active requests and unloads all models.".into(), "Stop engine")
        }
    }
}

/// What happens to the model that is loaded when `name`, which takes its place, does not load. Empty when nothing is
/// brought back.
fn comes_back(s: &State, name: &str) -> String {
    let Some(before) = s.sole_model() else { return String::new() };
    format!(" If {name} does not load, {} comes back.", s.display_name(&before, ""))
}

/// Why the model `id` did not load, and what to do about it, in words.
pub(in super::super) fn failure_hint(s: &State, id: &str) -> String {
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

/// The models the running engine lists, or the one it runs when it lists none.
fn live_rows(s: &State) -> Vec<Model> {
    let mut rows = Vec::new();
    for m in list(&s.frame["models"]) {
        let id = text(&m["id"]);
        if id.is_empty() {
            continue;
        }
        let status = match model_status(m) {
            "Unloaded" if s.loading_model().eq_ignore_ascii_case(id) => "Loading",
            "Failed" if s.old_failure(id) => "Unloaded",
            status => status,
        };
        rows.push(Model { id: id.into(), name: s.display_name(id, ""), status });
    }
    if rows.is_empty() && !s.model().is_empty() {
        rows.push(Model {
            id: String::new(),
            name: s.display_name(s.model(), text(&s.frame["engine"]["model"])),
            status: "Loaded",
        });
    }
    rows
}

pub(super) fn overview(s: &State, power: Power, cx: &Cx) -> Div {
    let mut body = rows().measure("engine-status", cx);
    if power == Power::Failed {
        let msg = s.server["error"].as_str().filter(|m| !m.is_empty()).unwrap_or("The engine stopped with an error.");
        body = body.child(label(msg.to_owned(), 14., RED).mb(px(10.)));
    }
    let heading = |count: usize| {
        row().gap(px(9.)).child(pages::section_title("Models")).child(label(count.to_string(), 12., SOFT))
    };
    // the models of the config, each with what the Models page offers for it
    let mut entries: Vec<_> = s.model_rows().into_iter().filter(|r| r.configured).collect();
    entries.sort_by_key(|r| !s.leads(&r.alias));
    if !entries.is_empty() {
        return body.child(heading(entries.len())).children(entries.into_iter().enumerate().map(|(i, entry)| {
            let name = s.pack_name(&entry.alias, &entry.path);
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
                .child(
                    pages::pack_line(("engine-model-file", i), &entry.path, "")
                        .measure(format!("engine-model-file-{i}"), cx),
                )
                .children(model_list::message(s, &entry).map(|why| {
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
    // an engine that runs models the config does not list: what it says of them, and nothing to press
    let models = if power == Power::Running { live_rows(s) } else { Vec::new() };
    if models.is_empty() {
        return body.child(match power {
            Power::Stopped | Power::Failed => {
                line("No model configured", "Choose a model on the Models page to get started.")
            }
            Power::Running => fact("No model loaded", SOFT),
            _ => fact(power.status().0, SOFT),
        });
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
    let trigger = overlays::menu_trigger(cx, "engine-model-toggle", trigger, open, |s| s.open_model_menu())
        .debug_selector(|| "engine-model-toggle".into());
    let root = div().relative().flex_none().child(trigger);
    if !open {
        return root;
    }
    // the model that was loaded when the menu was opened is first; no row moves while it is read
    let mut models = live_rows(s);
    models.sort_by_key(|m| !s.leads_menu(&m.id));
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
    use super::{State, json, live_rows, models_caption, question, row_actions};

    #[test]
    fn a_switch_names_both_models_and_warns_about_the_measured_pack() {
        let mut s = State::default();
        s.server = json!({"state":"running","launched_packs":{"target":"/m/b.basalt"}});
        s.models = json!({"local":[{"path":"/m/b.basalt","file":"b.basalt","model":"b","name":"Large"}]});
        s.frame = json!({"models":[{"id":"current","status":{"value":"loaded"}},
            {"id":"target","status":{"value":"failed","error":"--max-context 65536 needs 3435 MiB"}}]});
        s.load_model("target");
        assert_eq!(question(&s).2, "Load");
        assert!(!question(&s).1.contains("checked"), "no check is running");
        s.plans.checking = Some("a".into());
        let (_, effect, button) = question(&s);
        assert!(effect.starts_with("Basalt hasn’t checked yet whether Large fits. This unloads current."), "{effect}");
        assert_eq!(button, "Load");
        s.plans.answers.insert("b".into(), json!({"memory":{"verdict":"fits"}}));
        assert!(question(&s).1.starts_with("This unloads current."), "checked, and it fits");
        s.plans.answers.insert("b".into(), json!({"memory":{"verdict":"no"}}));
        let (title, effect, button) = question(&s);
        assert!(title.contains("Large") && effect.contains("current") && effect.contains("doesn’t fit"));
        assert_eq!(button, "Load anyway");
        s.plans.answers.get_mut("b").unwrap()["across"] = json!({"memory":{"verdict":"fits","cards":[{},{}]}});
        assert!(question(&s).1.starts_with("Large is set to 1 GPU, where it doesn’t fit. It fits on 2: "));
        assert!(super::failure_hint(&s, "target").contains("Lower the context"));
    }

    /// The question says what happens to the model that is loaded, and only promises what the app does.
    #[test]
    fn a_switch_says_what_goes_what_waits_and_what_comes_back() {
        let asked = |config: &str, models: super::V, busy: bool| {
            let mut s = State::default();
            s.server = json!({"state":"running"});
            s.config = json!({"text":config});
            s.frame = json!({"models":models,"slots":[{"is_processing":busy}]});
            s.load_model("inkling");
            question(&s).1
        };
        let one = json!([{"id":"qwen4","status":{"value":"loaded"}},{"id":"inkling","status":{"value":"unloaded"}}]);
        let mut asleep = one.clone();
        asleep[0]["asleep"] = json!(true);
        let mut two = one.clone();
        two.as_array_mut().unwrap().push(json!({"id":"gemma","status":{"value":"loaded"}}));
        let several = r#"{"server":{"max-loaded-models":2},"models":[]}"#;
        assert_eq!(asked("", one.clone(), false), "This unloads qwen4. If inkling does not load, qwen4 comes back.");
        assert_eq!(
            asked("", one.clone(), true),
            "qwen4 is still answering. When it is done, you can switch to inkling. If inkling does not load, qwen4 comes back."
        );
        assert_eq!(asked("", asleep, false), "This unloads qwen4.");
        assert!(asked(several, one, false).starts_with("This may unload qwen4. "));
        assert_eq!(asked(several, two, false), "This may unload qwen4 and gemma.");
    }

    #[test]
    fn a_restart_with_settings_that_do_not_fit_says_why_and_what_comes_back() {
        let mut s = State::default();
        s.server = json!({"state":"running"});
        s.hardware = json!({"gpus":[{"index":0},{"index":1}]});
        s.frame =
            json!({"models":[{"id":"qwen4","status":{"value":"loaded"}},{"id":"big","status":{"value":"unloaded"}}]});
        s.editor.id = "big".into();
        s.editor.original = json!({"alias":"big"});
        s.editor.draft = json!({"gpu":"0"});
        s.editor.plan = json!({"memory":{"verdict":"no","cards":[{}]}});
        s.cache.insert("engine-confirm".into(), json!({"op":"settings","target":null,"model":"qwen4"}));
        let (title, effect, verb) = question(&s);
        assert_eq!((title.as_str(), verb), ("Restart with big?", "Restart anyway"));
        assert_eq!(
            effect,
            "big doesn’t fit with these settings. This unloads qwen4 and interrupts active requests. If big does not load, qwen4 comes back."
        );
        s.plans.answers.insert(
            "big".into(),
            json!({"memory":{"verdict":"no","cards":[{}]},
            "across":{"memory":{"verdict":"fits","cards":[{},{}]}}}),
        );
        assert!(
            question(&s).1.starts_with("big is set to 1 GPU, where it doesn’t fit. It fits on 2. This unloads qwen4")
        );
        s.editor.original = json!({"alias":"qwen4"});
        assert!(!question(&s).1.contains("comes back"), "the model whose settings changed cannot take its own place");
    }

    #[test]
    fn a_switch_asked_while_the_model_of_a_chat_loads_waits_for_the_chat() {
        let mut s = State::default();
        s.server = json!({"state":"running"});
        let models = |qwen4: &str| {
            json!({"slots":[{"is_processing":true}],"models":[{"id":"qwen4","status":{"value":qwen4}},
                {"id":"inkling","status":{"value":"unloaded"}}]})
        };
        s.frame = models("loading");
        s.load_model("inkling");
        assert_eq!(
            question(&s).1,
            "A chat is still waiting for its reply. When it is done, you can switch to inkling."
        );
        s.frame = models("loaded");
        assert!(question(&s).1.starts_with("qwen4 is still answering. When it is done, you can switch to inkling."));
        s.frame["slots"] = json!([]);
        assert_eq!(question(&s).1, "This unloads qwen4. If inkling does not load, qwen4 comes back.");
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
        s.frame = json!({"models":[{"id":"qwen4","status":{"value":"loaded"}}]});
        assert!(question(&s).1.ends_with(" If Inkling 2 Mini does not load, Qwen4 35B A3B comes back."));
        s.frame = json!({});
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
        assert_eq!(s.display_name("qwen3", ""), "Qwen3.8 27B");
        assert_eq!(s.display_name("gemma", ""), "Gemma 4 12B");
        assert_eq!(s.display_name("mine", ""), "My Tune");
        assert_eq!(s.display_name("other", ""), "Other Tune");
        s.server = json!({"launched_packs":{"gemma":"/m/Swapped-In-NVFP4.basalt"}});
        assert_eq!(s.display_name("gemma", ""), "Swapped In");
        assert_eq!(s.display_name("unknown-alias", ""), "unknown alias");
    }
    #[test]
    fn models_that_would_show_the_same_name_show_their_aliases() {
        let mut s = State::default();
        s.config = json!({"text":r#"{"models":[
            {"alias":"fast","model":"/m/Tune-NVFP4.basalt","gpu-mode":"tensor"},
            {"alias":"images","model":"/m/Tune-NVFP4.basalt","vision":"dynamic"},
            {"alias":"other","model":"/m/Other-NVFP4.basalt"}]}"#});
        assert_eq!(["fast", "images", "other"].map(|alias| s.display_name(alias, "")), ["fast", "images", "Other"]);
        s.frame = json!({"models":[{"id":"fast"},{"id":"images"},{"id":"other"}]});
        let names = live_rows(&s).into_iter().map(|m| m.name).collect::<Vec<_>>();
        assert_eq!(names, ["fast", "images", "Other"]);
    }
    #[test]
    fn an_entry_without_an_alias_is_named_by_its_pack_and_live_models_say_their_state() {
        let mut s = State::default();
        s.models = json!({"catalog":{"models":[{"id":"Qwen4-35B-A3B","name":"Qwen4 35B A3B"}]}});
        s.config = json!({"text":r#"{"models":[{"model":"Qwen4-35B-A3B.basalt"},{"model":"/models/Local-Pack-NVFP4.basalt"}]}"#});
        assert_eq!(s.display_name("", "Qwen4-35B-A3B.basalt"), "Qwen4 35B A3B");
        assert_eq!(s.display_name("", "/models/Local-Pack-NVFP4.basalt"), "Local Pack");
        assert!(live_rows(&s).is_empty());
        s.frame = json!({"models":[{"id":"qwen4","status":{"value":"loaded"}},{"id":"demo","status":{"value":"loaded"},"asleep":true}]});
        let live = live_rows(&s);
        assert_eq!(live[0].status, "Loaded");
        assert_eq!(live[1].status, "Asleep");
        assert_eq!(live[1].id, "demo");
    }
}

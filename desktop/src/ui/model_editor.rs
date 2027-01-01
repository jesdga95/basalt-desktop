use super::{fields_view::*, shell::*, *};
use basalt_desktop::{fit::context, model_settings::Then};

fn caption(name: &'static str) -> Div {
    word(name, 12.5, SOFT).mb(px(8.)).flex_none()
}
fn quick(s: &State, max: u64, cx: &Cx) -> Div {
    let current = s.field("model-context").trim().parse::<u64>().ok();
    row().h(px(24.)).mt(px(8.)).gap(px(16.)).measure("ms-quick", cx).children(
        [131072, 262144, 524288, 1048576].into_iter().filter(|n| max == 0 || *n <= max).map(|n| {
            let on = current == Some(n);
            action(
                cx,
                SharedString::from(format!("ms-quick-{n}")),
                row()
                    .h_full()
                    .gap(px(7.))
                    .text_color(rgb(if on { FG } else { SOFT }))
                    .text_size(px(13.))
                    .line_height(px(20.15))
                    .hover(|d| d.text_color(rgb(FG)))
                    .when(on, |d| d.font_family("BasaltMedium").child(steps::status_hexagon(ACCENT)))
                    .when(!on, |d| d.child(steps::outline_hexagon(10., 11.)))
                    .child(context(n as f64)),
                move |s| s.choose_setting("max-context", &n.to_string()),
            )
        }),
    )
}
fn control_field(s: &State, cx: &Cx, name: &'static str, field: Select) -> Div {
    col().flex_none().child(caption(name)).child(field.field(s, cx, false, State::choose_setting))
}
fn select(s: &State, cx: &Cx, key: &'static str, id: &'static str, title: &'static str, items: Vec<Choice>) -> Div {
    let c = items.iter().find(|c| c.picked).unwrap_or(&items[0]);
    control_field(s, cx, title, Select { key, id, display: c.label.clone(), hint: c.hint.clone(), items })
}
fn kv_hint(name: &str) -> &'static str {
    match name {
        "fp16" => "Full precision",
        "int8" => "Near-lossless",
        "nvfp4" => "Smallest",
        "k8v4" | "fp8" => "Compact",
        "k8v5" => "Balanced",
        "f32" => "Largest",
        _ => "",
    }
}
fn fields(s: &State, gap: Pixels, cx: &Cx) -> Div {
    let e = &s.editor;
    let mut out = col().gap(gap).flex_none();
    let current = text(&e.original["kv"]);
    let model =
        list(&s.frame["models"]).iter().find(|v| text(&v["id"]).eq_ignore_ascii_case(text(&e.original["alias"])));
    let kv = model.map(|v| &v["kv"]).filter(|k| k.is_object()).unwrap_or(&e.kv);
    if kv.is_object() || !current.is_empty() || model.is_none_or(|v| v["status"]["value"] == "starting") {
        let mut names: Vec<_> = list(&kv["supported"]).iter().map(text).collect();
        if !current.is_empty() && !names.contains(&current) {
            names.push(current)
        }
        let mut items = vec![Choice::new(
            "",
            "Default",
            kv["default"].as_str().unwrap_or("Engine default"),
            text(&e.draft["kv"]).is_empty(),
        )];
        for k in names {
            let hint = if list(&kv["experimental"]).iter().any(|x| x == k) { "Experimental" } else { kv_hint(k) };
            items.push(Choice::new(k, k, hint, e.draft["kv"] == k));
        }
        out = out.child(select(s, cx, "kv", "ms-kv", "KV cache", items));
    }
    if e.supports_concurrency() {
        let n = e.draft["max-running"].as_u64().unwrap_or_default();
        let mut items = vec![Choice::new("", "Default", "One request", n == 0)];
        for count in [1, 2, 4] {
            let hint = if count == 1 { "One request" } else { "Uses more memory" };
            items.push(Choice::new(count.to_string(), count.to_string(), hint, n == count));
        }
        if !items.iter().any(|item| item.picked) {
            let mut custom = Choice::new(n.to_string(), n.to_string(), "From config", true);
            custom.disabled = true;
            items.push(custom);
        }
        out = out.child(select(s, cx, "max-running", "ms-running", "Requests at once", items));
    }
    let vision = &e.draft["vision"];
    if list(&s.catalog(&e.id)["input"]).iter().any(|v| v == "image" || v == "video") || !vision.is_null() {
        let enabled = !vision.is_null() && vision != "off";
        let hint = if enabled { "On" } else { "Off" };
        out = out.child(action(
            cx,
            "ms-vision",
            row()
                .w_full()
                .justify_between()
                .flex_none()
                .child(
                    row()
                        .gap(px(10.))
                        .child(word("Vision", 15., FG).font_family("BasaltMedium"))
                        .child(word(hint, 12.5, DIM)),
                )
                .child(toggle_switch(enabled, false)),
            move |s| s.choose_setting("vision", if enabled { "off" } else { "dynamic" }),
        ));
    }
    if e.pool {
        let full = e.draft["kv-pool"] == "full";
        out = out.child(action(
            cx,
            "ms-pool",
            row()
                .w_full()
                .justify_between()
                .py(px(2.))
                .flex_none()
                .child(row().gap(px(10.)).child(word("Preallocate", 15., FG).font_family("BasaltMedium")).child(word(
                    if full { "Full context held" } else { "Grows as used" },
                    12.5,
                    DIM,
                )))
                .child(toggle_switch(full, false)),
            move |s| s.choose_setting("kv-pool", if full { "" } else { "full" }),
        ));
    }
    let cards = list(&s.hardware["gpus"]);
    if cards.len() > 1 {
        let picked = s.selected_cards();
        let mut sum = 0.;
        let gb = |v: f64| format!("{} GB", (v / 1024.).round() as u64);
        let items: Vec<_> = cards
            .iter()
            .map(|g| {
                let id = g["index"].to_string();
                let name = text(&g["name"]).trim_start_matches("NVIDIA ").trim_start_matches("GeForce ");
                let display =
                    if cards.len() > 2 { format!("{id} · {}", name.trim_start_matches("RTX ")) } else { name.into() };
                let on = picked.contains(&id);
                let total = number(&g["vram_mib"]);
                if on {
                    sum += total
                }
                Choice::new(id, display, gb(total), on)
            })
            .collect();
        let display = if picked.len() == cards.len() && cards.len() > 2 {
            format!("All {} cards", cards.len())
        } else if picked.len() > 2 {
            format!("{} cards", picked.len())
        } else {
            items.iter().filter(|c| c.picked).map(|c| c.label.as_str()).collect::<Vec<_>>().join(" + ")
        };
        out = out.child(control_field(
            s,
            cx,
            "Cards",
            Select { key: "gpu", id: "ms-gpu", display, hint: gb(sum), items },
        ));
        if picked.len() > 1 {
            let dense = s.catalog(&e.id)["type"] == "dense"
                || (s.catalog(&e.id)["type"].is_null() && e.plan["memory"]["experts"]["total"] == 0);
            let hint = if dense {
                "Prompt help"
            } else if s.catalog(&e.id)["type"] == "moe" || e.plan["memory"].is_object() {
                "Expert overflow"
            } else {
                "Peer card"
            };
            let items = [("peer", "Peer", hint), ("split", "Split", "Layers divided")]
                .into_iter()
                .map(|(k, name, hint)| {
                    let why = e.mode_problem(k, picked.len());
                    let mut choice = Choice::new(k, name, why.as_deref().unwrap_or(hint), e.draft["gpu-mode"] == k);
                    choice.disabled = why.is_some();
                    choice
                })
                .collect();
            out = out.child(select(s, cx, "gpu-mode", "ms-mode", "Card mode", items))
        }
    }
    if e.ple {
        let ram = e.draft["ple-io"] == "ram";
        out = out.child(select(
            s,
            cx,
            "ple-io",
            "ms-ple",
            "N-gram table",
            vec![Choice::new("", "From the SSD", "Default", !ram), Choice::new("ram", "In RAM", "Faster reads", ram)],
        ))
    }
    out
}
/// A model's name for a button or a status, cut where a long one would push the others out.
fn short_name(s: &State, alias: &str, file: &str) -> String {
    const LONGEST: usize = 24;
    let name = engine_view::display_name(s, alias, file);
    if name.chars().count() <= LONGEST {
        return name;
    }
    format!("{}…", name.chars().take(LONGEST - 1).collect::<String>().trim_end())
}
fn restart_with(s: &State, alias: &str, file: &str) -> String {
    format!("Restart with {}", short_name(s, alias, file))
}
/// What the engine runs, as seen from the settings of one model.
fn status(s: &State) -> String {
    if !s.editor.running {
        "Stopped".into()
    } else if s.edits_loaded_model() {
        "Running".into()
    } else if s.nothing_loaded() {
        "No model loaded".into()
    } else if s.model().is_empty() {
        "Engine running".into()
    } else {
        format!("{} is running", short_name(s, s.model(), ""))
    }
}
impl Desktop {
    pub(super) fn alias_picker(&self, cx: &Cx) -> Div {
        let choice = self.s.data("pack-alias");
        let title = if choice["edit"].is_string() { "Choose an alias to edit" } else { "Choose an alias to load" };
        let options = scroll("pack-aliases").max_h(px(320.)).gap(px(6.)).children(
            list(&choice["aliases"]).iter().enumerate().map(|(i, alias)| {
                let alias = text(alias).to_owned();
                let face = row()
                    .p(px(10.))
                    .rounded(px(6.))
                    .hover(|d| d.bg(rgb(HOVER)))
                    .child(label(alias.clone(), 14., FG).truncate());
                action(cx, ("pack-alias", i), face, move |s| s.pick_pack_alias(&alias))
            }),
        );
        self.detail_dialog((title.into(), col().child(options)), cx)
    }

    pub(super) fn model_editor(&self, window: &Window, cx: &Cx) -> Div {
        let s = &self.s;
        let e = &s.editor;
        let m = s.catalog(&e.id);
        let max = m["maxContext"].as_u64().unwrap_or_default();
        let title = m["name"].as_str().unwrap_or(&e.id).to_owned();
        let head = row()
            .items_start()
            .justify_between()
            .pt(px(22.))
            .px(px(24.))
            .flex_none()
            .measure("ms-head", cx)
            .child(
                col().gap(px(4.)).child(dialog_heading(title)).child(
                    word(format!("Alias · {}", text(&e.original["alias"])), 12.5, SOFT)
                        .font_family("Geist Mono")
                        .line_height(px(20.15))
                        .truncate(),
                ),
            )
            .child(
                row()
                    .pt(px(2.))
                    .gap(px(7.))
                    .child(steps::status_hexagon(if e.running && !s.nothing_loaded() { GREEN } else { 0x6c6f76 }))
                    .child(word(status(s), 13., SOFT)),
            );
        let ctx = row()
            .w_full()
            .h(px(36.))
            .px(px(12.))
            .bg(rgb(FIELD))
            .rounded(px(8.))
            .justify_between()
            .measure("ms-context", cx)
            .child(div().w(px(150.)).child(self.inputs["model-context"].clone()))
            .when(max > 0, |d| d.child(word(format!("Max {}", context(max as f64)), 12.5, DIM)));
        let gap = px(if window.viewport_size().height < px(740.) { 14. } else { 22. });
        let form = col()
            .w(px(350.))
            .flex_none()
            .pt(px(2.))
            .gap(gap)
            .measure("ms-form", cx)
            .child(col().flex_none().child(caption("Context")).child(ctx).child(quick(s, max, cx)))
            .child(fields(s, gap, cx))
            .when(e.existing, |d| {
                d.child(
                    col()
                        .flex_none()
                        .child(caption("Duplicate with a new alias (optional)"))
                        .child(self.field("model-copy")),
                )
            });
        let plan = self.settings_plan(cx);
        let body = div().flex().flex_row().w_full().gap(px(22.)).flex_none().child(form).child(plan);
        let body = col().id("ms-scroll").min_h_0().overflow_y_scroll().px(px(24.)).py(gap).child(body);
        let invalid = !e.valid;
        let save = if e.existing && !s.field("model-copy").trim().is_empty() {
            if e.running { "Save copy and restart".into() } else { "Save copy".into() }
        } else if !e.running {
            "Save".into()
        } else if s.edits_loaded_model() {
            "Save and restart".into()
        } else {
            restart_with(s, text(&e.original["alias"]), text(&e.original["model"]))
        };
        let ready = !invalid && !e.saving;
        let footer = dialog_footer()
            .px(px(24.))
            .pb(px(24.))
            .child(word(s.error.clone(), 12.5, RED).min_w_0().flex_1())
            .child(self.dialog_action(cx, "ms-cancel", dialog_cancel(), false, State::close_model))
            .when(ready && e.running, |d| {
                let only = dialog_cancel_style("Save only").measure("ms-save-only", cx);
                d.child(action(cx, "ms-save-only", only, |s| s.save_model_then(Then::Nothing)))
            })
            .when(!ready, |d| d.child(dialog_disabled(if e.saving { "Saving…".into() } else { save.clone() })))
            .when(ready, |d| d.child(self.dialog_action(cx, "ms-save", dialog_accept(save), true, State::save_model)));
        let card = dialog_frame(940.)
            .measure("ms-dialog", cx)
            .when(s.data("field-menu").is_null(), |d| {
                d.on_mouse_down_out(cx.listener(|ui, _, w, cx| {
                    ui.s.close_model();
                    ui.sync(w, cx)
                }))
            })
            .child(head)
            .child(body)
            .child(footer);
        dialog_layer(card)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Page, json, window_tests::window};
    use super::{restart_with, status};
    use gpui::{TestAppContext, px, size};

    #[gpui::test]
    fn concurrent_requests_can_be_selected_in_the_dialog(cx: &mut TestAppContext) {
        let (view, win) = window(cx, Page::Models);
        win.update(|w, app| {
            view.update(app, |ui, cx| {
                ui.s.models = json!({"local":[{"model":"tiny","path":"/tiny"}],"catalog":{"models":[{"id":"tiny"}]}});
                ui.s.config = json!({"text":"{}"});
                ui.s.open_model("tiny");
                ui.sync(w, cx)
            })
        });
        for key in ["ms-running", "ms-running-choice-2"] {
            win.run_until_parked();
            let at = win.debug_bounds(key).unwrap().center();
            win.simulate_click(at, Default::default());
        }
        win.update(|_, app| assert_eq!(view.read(app).s.editor.draft["max-running"], 2));
    }
    #[gpui::test]
    fn the_buttons_say_what_a_save_does_to_the_engine(cx: &mut TestAppContext) {
        let (view, win) = window(cx, Page::Models);
        win.simulate_resize(size(px(960.), px(640.)));
        let name = "A model with a name as long as they come";
        for (state, loaded, only, says) in [
            ("stopped", "", false, "Stopped"),
            ("running", "edited", true, "Running"),
            ("running", "other", true, "other is running"),
            ("running", "", true, "No model loaded"),
        ] {
            win.update(|w, app| {
                view.update(app, |ui, cx| {
                    let s = &mut ui.s;
                    s.close_model();
                    s.server = json!({"state":state});
                    s.models = json!({"local":[{"model":"m","path":"/m"},{"model":"o","path":"/o"}],
                        "catalog":{"models":[{"id":"m","name":name},{"id":"o","name":name}]}});
                    let entries = json!([{"model":"/m","alias":"edited"},{"model":"/o","alias":"other"}]);
                    s.config = json!({"text":json!({"models":entries}).to_string()});
                    let value = |id| if id == loaded { "loaded" } else { "unloaded" };
                    s.frame = json!({"models":[{"id":"edited","status":{"value":value("edited")}},
                        {"id":"other","status":{"value":value("other")}}]});
                    s.open_model("m");
                    ui.sync(w, cx);
                    assert_eq!(status(&ui.s), says);
                    assert!(restart_with(&ui.s, name, "").chars().count() <= 37);
                })
            });
            win.run_until_parked();
            let at = format!("{state}, {loaded:?} loaded");
            assert_eq!(win.debug_bounds("ms-save-only").is_some(), only, "{at}");
            let (dialog, save) = (win.debug_bounds("ms-dialog").unwrap(), win.debug_bounds("ms-save").unwrap());
            let cancel = win.debug_bounds("ms-cancel").unwrap();
            assert!(cancel.left() > dialog.left() && save.right() < dialog.right(), "{at}");
        }
    }
}

use super::{shell::*, *};
use basalt_desktop::fit::context;
fn choices(cx: &Cx, key: &'static str, title: &str, items: Vec<(String, String, bool)>) -> Div {
    col().gap(px(5.)).flex_none().child(label(title.to_owned(), 13., SOFT)).child(
        row().flex_wrap().gap(px(5.)).children(items.into_iter().enumerate().map(|(i, (value, name, on))| {
            action(
                cx,
                (key, i),
                label(name, 14., if on { ACCENT } else { FG })
                    .px(px(8.))
                    .py(px(5.))
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(if on { ACCENT } else { LINE }))
                    .hover(|d| d.bg(rgb(HOVER))),
                move |s| s.choose_setting(key, &value),
            )
        })),
    )
}
impl Desktop {
    pub fn model_editor(&self, cx: &Cx) -> (String, Div) {
        let s = &self.s;
        let e = &s.editor;
        let m = s.catalog(&e.id);
        let max = m["maxContext"].as_u64().unwrap_or_default();
        let title = m["name"].as_str().unwrap_or(&e.id).to_owned();
        let mut quick = vec![("".into(), "Default".into(), s.field("model-context").is_empty())];
        let mut values = vec![8192, 32768, 65536, 131072, 262144];
        if max > 0 {
            values.retain(|n| *n < max);
            values.push(max)
        }
        for n in values {
            quick.push((n.to_string(), context(n as f64), s.field("model-context") == n.to_string()))
        }
        let mut form = scroll("model-form")
            .gap(px(12.))
            .pr(px(10.))
            .child(label("basalt_config.json", 13., SOFT))
            .child(label("Context", 14., FG))
            .child(self.field("model-context"))
            .child(choices(cx, "max-context", "Quick values", quick));
        let current = text(&e.original["kv"]);
        let row_model =
            list(&s.frame["models"]).iter().find(|r| text(&r["id"]).eq_ignore_ascii_case(text(&e.original["alias"])));
        let kv = row_model.map(|r| &r["kv"]).filter(|v| v.is_object()).unwrap_or(&e.kv);
        if kv.is_object() || !current.is_empty() || row_model.is_none_or(|r| r["status"]["value"] == "starting") {
            let mut names: Vec<_> = list(&kv["supported"]).iter().map(text).collect();
            if !current.is_empty() && !names.contains(&current) {
                names.push(current)
            }
            let default = kv["default"].as_str().map_or("Default".into(), |k| format!("Default ({k})"));
            let mut opts = vec![("".into(), default, text(&e.draft["kv"]).is_empty())];
            for k in names {
                let name = if list(&kv["experimental"]).iter().any(|v| v == k) {
                    format!("{k} · Experimental")
                } else {
                    k.into()
                };
                opts.push((k.into(), name, e.draft["kv"] == k))
            }
            form = form.child(choices(cx, "kv", "KV cache", opts));
        }
        let pair = |key: &'static str, title: &str, a: (&str, &str), b: (&str, &str)| {
            choices(
                cx,
                key,
                title,
                [a, b].into_iter().map(|(v, n)| (v.into(), n.into(), text(&e.draft[key]) == v)).collect(),
            )
        };
        if e.pool {
            form = form.child(pair("kv-pool", "Preallocate", ("", "Grows as used"), ("full", "Full context held")))
        }
        let gpus = list(&s.hardware["gpus"]);
        if gpus.len() > 1 {
            let picked = s.selected_cards();
            form = form.child(choices(
                cx,
                "gpu",
                "Cards",
                gpus.iter()
                    .map(|g| {
                        let id = g["index"].to_string();
                        let name = format!(
                            "{id} · {} · {:.0} GB",
                            text(&g["name"]).trim_start_matches("NVIDIA "),
                            number(&g["vram_mib"]) / 1024.
                        );
                        let on = picked.contains(&id);
                        (id, name, on)
                    })
                    .collect(),
            ));
            if picked.len() > 1 {
                form = form.child(pair("gpu-mode", "Card mode", ("peer", "Peer"), ("split", "Split")))
            }
        }
        if e.ple {
            form = form.child(pair("ple-io", "N-gram table", ("", "From the SSD"), ("ram", "In RAM")))
        }
        let panel = if e.plan.is_null() {
            col().child(label(
                if s.error.is_empty() { "Measuring on your hardware" } else { "Check the settings" },
                14.,
                SOFT,
            ))
        } else {
            Self::plan_panel(&e.plan)
        };
        let mut footer = row().justify_end().gap(px(10.));
        if e.saving {
            footer = footer.child(label("Saving…", 14., SOFT))
        } else {
            footer = footer.child(button(cx, "Cancel", State::close_model)).child(button(
                cx,
                if e.running { "Save and restart" } else { "Save" },
                State::save_model,
            ))
        }
        (
            title,
            col()
                .min_h_0()
                .gap(px(14.))
                .child(
                    row()
                        .items_start()
                        .min_h_0()
                        .h(px(422.))
                        .gap(px(16.))
                        .child(form)
                        .child(panel.flex_1().min_w_0().h_full()),
                )
                .child(footer),
        )
    }
}

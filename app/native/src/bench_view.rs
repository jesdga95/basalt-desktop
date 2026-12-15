use super::{shell::*, *};

fn rate(value: f64, prefill: bool) -> String {
    if prefill {
        return grouped(value);
    }
    let tenths = (value * 10.).round() as u64;
    format!("{}.{}", grouped((tenths / 10) as f64), tenths % 10)
}

impl Desktop {
    pub(super) fn bench_dialog(&self, mode: &str, cx: &Cx) -> Div {
        let rig = &self.s.bench.result;
        let model = text(&rig["model"]);
        let gpu = text(&rig["gpu"]);
        let (title, summary) = match mode {
            "bench-confirm" => (
                "Run the benchmark?",
                format!(
                    "Four measures on {model}: conversation, structured JSON, prose and a 16K-token prompt, the same as the server dashboard's. It takes about a minute, and the engine answers nothing else meanwhile."
                ),
            ),
            "bench-failed" => (self.s.bench.failure_title.unwrap_or("The benchmark stopped"), self.s.error.clone()),
            "bench-check" => ("Benchmark", "Checking the engine…".into()),
            _ if gpu.is_empty() => ("Benchmark", model.to_owned()),
            _ => ("Benchmark", format!("{model} · {gpu}")),
        };
        let confirming = matches!(mode, "bench-confirm" | "bench-failed");
        let card = dialog_card()
            .measure("bench-dialog", cx)
            .child(dialog_heading(title).when(confirming, |d| d.mr(px(12.))).measure("bench-heading", cx))
            .child(label(summary, 14., SOFT).line_height(px(21.7)).measure("bench-summary", cx));
        let cancel = self.dialog_action(cx, "bench-cancel", dialog_cancel(), false, State::close_benchmark);
        let mut actions = dialog_actions().child(cancel);
        if confirming {
            let run = mode == "bench-confirm";
            let accept = dialog_accept(if run { "Run it" } else { "OK" });
            actions = actions.child(self.dialog_action(cx, "bench-confirm", accept, true, move |s| {
                if run { s.run_benchmark() } else { s.close_benchmark() }
            }));
        }
        if mode == "bench-result" {
            actions = actions.child(action(cx, "again-card", page_button("Run again", FG), State::prepare_benchmark));
        }
        dialog_layer(
            card.when(matches!(mode, "bench-running" | "bench-result"), |d| d.child(self.bench_steps(cx)))
                .child(actions),
        )
    }

    fn bench_steps(&self, cx: &Cx) -> Div {
        let bench = &self.s.bench;
        let mut current = true;
        col().gap(px(6.)).mt(px(8.)).children(list(&bench.result["steps"]).iter().enumerate().map(|(i, step)| {
            let id = text(&step["id"]);
            let mut metric =
                row().font_family("BasaltMedium").text_size(px(14.)).line_height(px(21.7)).text_color(rgb(0xe9eaec));
            if let Some(tps) = bench.result["rows"][id]["tps"].as_f64() {
                metric = metric
                    .child(rate(tps, id == "prefill"))
                    .child(label(" tok/s", 13., 0x74777e).line_height(px(21.7)));
            } else if current {
                current = false;
                let elapsed = bench.started.map_or(0., |t| t.elapsed().as_secs_f32());
                metric = metric.child(format!("{elapsed:.1} s"));
            }
            row()
                .justify_between()
                .bg(rgb(0x1e1f23))
                .px(px(14.))
                .py(px(10.))
                .rounded(px(8.))
                .child(label(text(&step["label"]).to_owned(), 14., SOFT).line_height(px(21.7)))
                .child(metric)
                .measure(format!("bench-step-{i}"), cx)
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::{Page, TestAppContext, json, rate};
    #[test]
    fn benchmark_rates_match_dashboard_precision() {
        assert_eq!(rate(83., false), "83.0");
        assert_eq!(rate(1234.56, false), "1,234.6");
        assert_eq!(rate(16781.5, true), "16,782");
    }
    #[gpui::test]
    fn benchmark_confirmation_routes_keyboard_to_the_focused_action(cx: &mut TestAppContext) {
        let (view, win) = super::super::window_tests::window(cx, Page::Models);
        for cancel in [true, false] {
            win.update(|w, app| {
                view.update(app, |ui, cx| {
                    ui.s.modal = Some("bench-confirm".into());
                    ui.s.bench.result = json!({"model":"demo"});
                    ui.s.outbox.clear();
                    ui.sync(w, cx)
                })
            });
            win.run_until_parked();
            if cancel {
                win.simulate_keystrokes("tab");
            }
            win.simulate_keystrokes("enter");
            win.update(|_, app| {
                let s = &view.read(app).s;
                if cancel {
                    assert!(s.modal.is_none());
                    assert!(!s.outbox.iter().any(|r| r["channel"] == "benchmark:plan"));
                } else {
                    assert_eq!(s.modal.as_deref(), Some("bench-check"));
                    assert_eq!(s.outbox.len(), 1);
                    assert_eq!(s.outbox[0]["channel"], "benchmark:plan");
                }
            });
        }
    }
}

use super::{pages::line, shell::*, *};
impl Desktop {
    pub fn bench_dialog(&self, mode: &str, cx: &Cx) -> (String, Div) {
        let r = &self.s.bench.result;
        let mut body = section();
        if mode == "bench-check" {
            return ("Benchmark".into(), body.child(label("Checking the engine…", 14., SOFT)));
        }
        if mode == "bench-failed" {
            return ("The benchmark stopped".into(), body.child(row().child(button(cx, "OK", State::close_benchmark))));
        }
        body = body.child(label(text(&r["model"]).to_owned(), 18., FG));
        for key in ["gpu", "cpu", "build"] {
            if let Some(v) = r[key].as_str().filter(|v| !v.is_empty()) {
                body = body.child(label(v.to_owned(), 14., SOFT))
            }
        }
        if mode == "bench-confirm" {
            return ("Run the benchmark?".into(),body.child(label("Four measures run in order on this model. They cover conversation, structured JSON, prose and a 16K-token prompt. Let the engine work alone during the run.",14.,SOFT))
                .child(row().justify_end().gap(px(10.)).child(button(cx,"Cancel",State::close_benchmark)).child(button(cx,"Run it",State::run_benchmark))));
        }
        let mut active = true;
        for step in list(&r["steps"]) {
            let id = text(&step["id"]);
            let result = &r["rows"][id];
            let (detail, speed) = if let Some(rate) = result["tps"].as_f64() {
                let n = number(&result["n"]);
                let mut detail = format!("{n} tokens");
                if result["est"] == true {
                    detail.push_str(" · Estimated")
                }
                if let Some(acc) = result["acc"].as_f64() {
                    detail.push_str(&format!(" · {acc:.1}% accepted"))
                }
                (detail, if id == "prefill" { format!("{rate:.0} tok/s") } else { format!("{rate:.1} tok/s") })
            } else if active {
                active = false;
                let secs = self.s.bench.started.map_or(0, |t| t.elapsed().as_secs());
                ("Measuring".into(), format!("{secs} s"))
            } else {
                ("Waiting".into(), String::new())
            };
            body = body.child(line(text(&step["label"]).to_owned(), detail).child(label(speed, 15., FG)));
        }
        let footer = if mode == "bench-result" {
            button(cx, "Run again", State::prepare_benchmark)
        } else {
            button(cx, "Cancel", State::close_benchmark)
        };
        ("Benchmark".into(), body.child(row().justify_end().child(footer)))
    }
}

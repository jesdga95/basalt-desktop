use crate::state::{Page, State, list, number, text};
use serde_json::{Value, json};

pub fn inputs(types: &Value) -> String {
    let words = list(types)
        .iter()
        .map(|v| match text(v) {
            "text" => "Text",
            "image" => "images",
            other => other,
        })
        .collect::<Vec<_>>();
    match words.split_last() {
        None => String::new(),
        Some((last, [])) => last.to_string(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
    }
}

pub struct Recommendation {
    pub title: String,
    pub short: String,
    pub headline: String,
    pub lead: String,
    pub facts: String,
    pub size: String,
    /// What the size is made of, when it is more than the model: "34.4 GB model, 0.9 GB engine and libraries".
    pub parts: String,
    pub installed: bool,
}
impl State {
    pub fn recommendation(&self) -> Recommendation {
        let choice = self.setup.choice();
        let id = text(&choice["model"]);
        let catalog = self.catalog(id);
        let title = catalog["name"].as_str().unwrap_or(id).to_owned();
        let alias = crate::entry::short_alias(id);
        let short = if alias == "qwen4" { "Qwen4".to_owned() } else { title.clone() };
        let card = self.setup.card();
        let speed = choice["speed_tps"]
            .as_f64()
            .filter(|n| *n > 0.)
            .map(|n| format!(" at up to {n} tok/s"))
            .unwrap_or_default();
        let gpus = list(&self.setup.machine["gpus"]);
        let multi = gpus.len() > 1;
        let selected = text(&choice["entry"]["gpu"]).split(',').count();
        let together = selected > 1;
        let headline = if multi {
            let same = gpus.iter().all(|g| g["name"] == gpus[0]["name"]);
            let hardware = if same { format!("{card} cards") } else { "GPUs".to_owned() };
            let subject = if selected == gpus.len() {
                "Your".to_owned()
            } else if together {
                format!("{selected} of your")
            } else {
                "One of your".to_owned()
            };
            format!("{subject} {} {hardware} can run {short}{speed}.", gpus.len())
        } else {
            format!("Your {card} can run {short}{speed}.")
        };
        let lead = if self.setup_pack().is_some() {
            format!(
                "{short} is already downloaded, so one click gets the engine and NVIDIA's libraries, each file checked."
            )
        } else if multi {
            if together {
                "This setup uses your GPUs together. You can check other GPU layouts in Models after setup.".to_owned()
            } else {
                format!("This setup uses one {card}. You can check which models fit across GPUs in Models after setup.")
            }
        } else {
            let subject =
                if self.setup.pick == 0 { "The fastest model that fits".to_owned() } else { format!("{short} fits") };
            format!(
                "{subject} your {card}. One click gets the engine, NVIDIA's libraries and the model, each file checked."
            )
        };
        let ctx = &choice["entry"]["max-context"];
        let context = ctx
            .as_f64()
            .or_else(|| text(ctx).parse().ok())
            .filter(|n| *n > 0.)
            .unwrap_or_else(|| number(&catalog["maxContext"]));
        let vision = &choice["entry"]["vision"];
        let media = list(&catalog["input"]).iter().any(|v| v == "image" || v == "video");
        let mut facts = vec![if media && (vision.is_null() || vision == "off") {
            "Text (Vision optional)".to_owned()
        } else {
            inputs(&catalog["input"])
        }];
        if context > 0. {
            facts.push(format!("{} context", crate::fit::context(context)))
        }
        if choice["fit"] == "ram" {
            facts.push("experts in RAM".into())
        }
        let (model_bytes, engine_bytes, library_bytes) = self.download_parts();
        let bytes = model_bytes + engine_bytes + library_bytes;
        let rest = engine_bytes + library_bytes;
        let parts = if !self.setup.ready || rest <= 0. {
            String::new()
        } else if model_bytes > 0. {
            format!("{} model + {} engine", crate::state::bytes(model_bytes), crate::state::bytes(rest))
        } else {
            "engine".into()
        };
        let installed = self.setup.ready && bytes == 0.;
        let size = if !self.setup.ready {
            "...".into()
        } else if installed {
            "Already downloaded".into()
        } else {
            format!("{:.1} GB", bytes / 1e9)
        };
        Recommendation {
            title,
            short,
            headline,
            lead,
            facts: facts.into_iter().filter(|f| !f.is_empty()).collect::<Vec<_>>().join(" · "),
            size,
            parts,
            installed,
        }
    }
    pub fn needs_recheck(&self) -> bool {
        self.page == Page::Welcome && !self.setup.busy && !self.setup.rechecking && self.blocker().is_some()
    }
    pub fn recheck(&mut self) {
        if !self.needs_recheck() {
            return;
        }
        self.setup.rechecking = true;
        self.request("manager:request", json!(["GET", "/m/v1/machine"]), |s, r| {
            s.setup.rechecking = false;
            if !s.needs_recheck() {
                return;
            }
            match r {
                Ok(machine) => {
                    s.setup.machine = machine;
                    s.error.clear();
                    if s.blocker().is_none() {
                        s.inspect_machine()
                    }
                }
                Err(e) => s.error = e,
            }
        });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stale_pack_errors_do_not_replace_new_selection() {
        let mut s = State::default();
        s.models = json!({"catalog":{"models":[{"id":"one","repo":"first"},{"id":"two","repo":"second"}]}});
        s.setup.choices = json!({"setups":[{"model":"one","file":"one.basalt"},{"model":"two","file":"two.basalt"}]});
        s.choose(0);
        s.choose(1);
        s.receive(json!({"id":2,"reply":{"ok":true,"value":[{"file":"two.basalt","size":5000000000_u64}]}}));
        s.receive(json!({"id":1,"reply":{"ok":false,"error":"Old selection"}}));
        assert_eq!(s.recommendation().size, "5.0 GB");
        assert!(s.error.is_empty());
    }
    #[test]
    fn local_pack_reuses_title_and_reports_no_download() {
        let mut s = State::default();
        s.setup.machine = json!({"gpus":[{"index":0,"name":"NVIDIA GeForce RTX 5090"}]});
        s.models = json!({"catalog":{"models":[{"id":"qwen4-35b","name":"Qwen4 35B","input":["text","image","video"],"maxContext":8192}]},"local":[{"model":"qwen4-35b","file":"q.basalt"}]});
        s.setup.choices = json!({"setups":[{"model":"qwen4-35b","file":"q.basalt","speed_tps":123,"fit":"ram",
            "entry":{"max-context":"65536"}}]});
        s.choose(0);
        let r = s.recommendation();
        assert_eq!(r.headline, "Your RTX 5090 can run Qwen4 at up to 123 tok/s.");
        assert_eq!(r.title, "Qwen4 35B");
        assert_eq!(r.facts, "Text (Vision optional) · 64K context · experts in RAM");
        s.setup.choices["setups"][0]["entry"]["vision"] = json!("dynamic");
        assert_eq!(s.recommendation().facts, "Text, images and video · 64K context · experts in RAM");
        assert!(r.installed);
        assert!(s.outbox.is_empty());
    }
    #[test]
    fn the_download_figure_says_what_it_adds_up() {
        let mut s = State::default();
        s.setup.machine = json!({"os":"linux","arch":"x64","gpus":[{"index":0,"name":"NVIDIA GeForce RTX 5090"}]});
        s.models = json!({"catalog":{"models":[{"id":"q","name":"Q","maxContext":1048576}]}});
        s.setup.choices = json!({"setups":[{"model":"q","file":"q-NVFP4.basalt","entry":{"max-context":262144}}]});
        s.setup.release = json!({"pick":{"size":100_000_000u64}});
        s.setup.files = json!([{"file":"v/q-NVFP4.basalt","size":34_400_000_000u64}]);
        s.setup.ready = true;
        let (model, engine, libraries) = s.download_parts();
        assert_eq!((model, engine, libraries), (34_400_000_000., 100_000_000., s.setup.cuda_bytes()));
        let r = s.recommendation();
        assert_eq!(r.size, crate::state::bytes(model + engine + libraries));
        assert_eq!(r.parts, format!("34.4 GB model + {} engine", crate::state::bytes(engine + libraries)));
        assert_eq!(r.facts, "256K context", "the context of the setup, not the model's maximum");
        s.engine = json!({"cuda":true});
        s.setup.release = json!({"pick":{"size":0}});
        s.setup.files = json!([]);
        assert_eq!(s.recommendation().parts, "", "only the model: nothing to add up");
    }
    #[test]
    fn welcome_counts_the_cards_and_names_the_ones_a_setup_uses() {
        let mut s = State::default();
        s.setup.machine = json!({"gpus":[{"index":0,"name":"NVIDIA GeForce RTX 5060 Ti"},{"index":1,"name":"NVIDIA GeForce RTX 5060 Ti"}]});
        s.setup.choices = json!({"setups":[{"model":"demo","entry":{"gpu":"0"}}]});
        assert_eq!(s.recommendation().headline, "One of your 2 RTX 5060 Ti cards can run demo.");
        s.setup.choices["setups"][0]["entry"] = json!({"gpu":"0,1","gpu-mode":"peer"});
        s.setup.machine["gpus"][1]["name"] = json!("RTX 5090");
        assert_eq!(s.recommendation().headline, "Your 2 GPUs can run demo.");
    }

    #[test]
    fn recheck_is_single_flight_and_does_not_steal_navigation() {
        let mut s = State::default();
        s.go(Page::Welcome);
        s.setup.machine = json!({"gpus":[]});
        s.recheck();
        s.recheck();
        assert_eq!(s.outbox.len(), 1);
        s.go(Page::Chat);
        s.receive(json!({"id":1,"reply":{"ok":true,"value":{"gpus":[{}]}}}));
        assert_eq!(s.page, Page::Chat);
        assert!(!s.setup.rechecking);
    }
}

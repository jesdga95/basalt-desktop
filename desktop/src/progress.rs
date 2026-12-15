// Present the Manager's independent download lanes without guessing progress from elapsed time.
use crate::{
    onboarding::Setup,
    state::{State, list, number, text},
};
use serde_json::Value;

#[derive(Debug, PartialEq)]
pub struct Part {
    pub label: String,
    pub detail: String,
    pub fraction: f32,
    pub done: bool,
    pub waiting: bool,
    pub loading: bool,
}

impl Part {
    fn transfer(lane: &Value) -> Self {
        let label = text(&lane["label"]);
        let label = if label.starts_with("CUDA") { format!("NVIDIA {label}") } else { label.to_owned() };
        let done = lane["state"] == "done";
        let damaged = lane["damaged"] == true;
        let verifying = lane["state"] == "verifying";
        let total = number(&lane["total"]);
        let count = number(&lane["done"]);
        let fraction = if damaged {
            0.
        } else if done {
            1.
        } else if total > 0. {
            (count / total).clamp(0., 1.) as f32
        } else {
            0.
        };
        let detail = if damaged {
            "Verification failed".into()
        } else if verifying {
            "Verifying".into()
        } else if lane["state"] == "failed" {
            "Failed".into()
        } else if done {
            if lane["detail"] == "Already installed" { "Already installed".into() } else { "Done".into() }
        } else {
            match text(&lane["step"]) {
                "unpack" => "Unpacking".into(),
                "python" => "Setting up Python".into(),
                _ => {
                    let digits = if total < 1e9 { 2 } else { 1 };
                    format!("{:.*} of {:.*} GB", digits, count / 1e9, digits, total / 1e9)
                }
            }
        };
        Self { label, detail, fraction, done, waiting: false, loading: verifying }
    }
}

impl Setup {
    pub fn loading(&self) -> bool {
        let p = &self.progress;
        p["engine_only"] != true && p["state"] == "running" && matches!(text(&p["step"]), "config" | "start" | "load")
    }
    pub fn parts(&self) -> Vec<Part> {
        let mut parts = list(&self.progress["lanes"]).iter().map(Part::transfer).collect::<Vec<_>>();
        if self.progress["engine_only"] != true {
            let done = self.progress["state"] == "done";
            let loading = self.loading();
            parts.push(Part {
                label: format!("Load into the {}", self.card()),
                detail: if done {
                    "Done"
                } else if loading {
                    "Loading"
                } else {
                    "Next"
                }
                .into(),
                fraction: if done { 1. } else { 0. },
                done,
                waiting: !loading && !done,
                loading,
            });
        }
        parts
    }
}
impl State {
    pub fn location(&self) -> String {
        if self.machine["kind"] == "local" { "this PC".into() } else { format!("“{}”", self.name()) }
    }
    pub fn progress_copy(&self) -> (String, String) {
        let p = &self.setup.progress;
        let location = self.location();
        if p["state"] != "done" {
            let help = if self.machine["kind"] == "local" {
                "If you close Basalt, downloads pick up where they stopped next time.".into()
            } else {
                format!("You can close this window. Setup keeps going on {location}.")
            };
            return (format!("Setting up {location}."), help);
        }
        if p["engine_only"] == true {
            let installed = if p["already"] == true {
                "The engine and NVIDIA's libraries were already installed, so nothing was downloaded."
            } else {
                "The engine and NVIDIA's libraries are installed and checked."
            };
            return (
                format!("The engine is ready on {location}."),
                format!("{installed} Add a folder with your packs or download a model on the Models page."),
            );
        }
        (
            format!("Basalt is set up on {location}."),
            format!(
                "Everything is downloaded, checked and loaded into the {}. Continue when you are ready.",
                self.setup.card()
            ),
        )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn small_and_large_downloads_have_independent_units_and_bounds() {
        let mut setup = Setup::default();
        setup.progress = json!({"state":"running","step":"fetch","lanes":[
            {"label":"CUDA libraries","done":640000000,"total":840000000},
            {"label":"Model","done":13000000000_u64,"total":12000000000_u64},
            {"label":"Engine","step":"python","total":0}
        ]});
        let parts = setup.parts();
        assert_eq!(parts[0].label, "NVIDIA CUDA libraries");
        assert_eq!(parts[0].detail, "0.64 of 0.84 GB");
        assert_eq!(parts[1].detail, "13.0 of 12.0 GB");
        assert_eq!(parts[1].fraction, 1.);
        assert_eq!(parts[2].detail, "Setting up Python");
        assert_eq!(parts[2].fraction, 0.);
        assert!(parts[3].waiting);
        setup.progress["step"] = json!("load");
        assert!(setup.parts()[3].loading);
        setup.progress["state"] = json!("done");
        assert!(setup.parts()[3].done);
    }
    #[test]
    fn a_full_download_still_needs_verification() {
        let mut lane = json!({"state":"verifying","done":100,"total":100});
        let part = Part::transfer(&lane);
        assert!(part.loading && !part.done);
        assert_eq!(part.detail, "Verifying");
        lane["state"] = json!("failed");
        lane["damaged"] = json!(true);
        let part = Part::transfer(&lane);
        assert_eq!(part.fraction, 0.);
        assert_eq!(part.detail, "Verification failed");
        assert!(!part.done && !part.loading);
    }
    #[test]
    fn already_installed_engine_has_no_model_step() {
        let mut s = State::default();
        s.machine = json!({"kind":"local"});
        s.setup.progress = json!({"state":"done","already":true,"engine_only":true,"lanes":[{"state":"done","detail":"Already installed"}]});
        let parts = s.setup.parts();
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].detail, "Already installed");
        assert!(s.progress_copy().1.contains("nothing was downloaded"));
        assert!(s.progress_copy().0.ends_with("this PC."));
    }
}

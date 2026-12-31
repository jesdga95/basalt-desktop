use crate::{
    entry::{apply_entry, config},
    state::*,
};
use basalt_common::context;
use serde_json::{Value as V, json};

/// What a running engine does once a model's settings are saved.
#[derive(Clone, Copy, PartialEq)]
pub enum Then {
    /// It goes on as it is, and reads the settings when it next starts.
    Nothing,
    /// It starts again with the model whose settings were saved.
    StartEdited,
}
#[derive(Default)]
pub struct Editor {
    pub id: String,
    pub original: V,
    pack: V,
    pub draft: V,
    pub plan: V,
    pub kv: V,
    pub pool: bool,
    pub ple: bool,
    pub running: bool,
    pub saving: bool,
    pub valid: bool,
    pub pending_since: Option<std::time::Instant>,
    pub peer_max: usize,
    pub unsupported: Vec<String>,
    tested: Vec<ModelFix>,
    learned: bool,
    existing: bool,
    /// A new entry drafted before its pack had a plan: the first preview sets the context that fits.
    fill: bool,
}
impl Editor {
    /// GLM and ERNIE have a single slot and reject the flag. Imported packs have no catalog family.
    pub fn supports_concurrency(&self) -> bool {
        let family = self.id.split('-').next().unwrap_or_default();
        !family.is_empty() && !family.eq_ignore_ascii_case("glm") && !family.eq_ignore_ascii_case("ernie")
    }
    pub(crate) fn invalidate_preview(&mut self) {
        self.plan = V::Null;
        self.pending_since = None;
        self.tested.clear();
        self.peer_max = 0;
        self.unsupported.clear();
        self.learned = false;
    }

    pub fn mode_problem(&self, mode: &str, count: usize) -> Option<String> {
        if mode == "peer" && self.peer_max > 0 && count > self.peer_max {
            Some(format!("Max {} cards", self.peer_max))
        } else if self.unsupported.iter().any(|v| v == mode) {
            Some(format!("{} not supported", if mode == "peer" { "Peer" } else { "Split" }))
        } else {
            None
        }
    }
    fn observe_mode(&mut self, plan: &V) {
        let error = text(&plan["error"]);
        if let Some(reason) = error.strip_prefix("gpu-mode ")
            && let Some((mode, detail)) = reason.split_once(": ")
        {
            if detail.contains("does not run it") && !self.unsupported.iter().any(|m| m == mode) {
                self.unsupported.push(mode.to_owned());
            }
            if mode == "peer"
                && let Some((_, tail)) = detail.split_once(" takes at most ")
                && let Some(n) = tail.split_whitespace().next().and_then(|n| n.parse().ok())
            {
                self.peer_max = n;
            }
        }
    }
    fn observe(&mut self, plan: &V) {
        self.observe_mode(plan);
        if plan["kv"].is_object() {
            self.kv = plan["kv"].clone()
        }
        self.pool |=
            list(&plan["memory"]["cards"]).iter().any(|c| number(&c["kv"]["full"]) > number(&c["kv"]["bytes"]));
        self.ple |= !text(&plan["memory"]["host"]["ple_mode"]).is_empty();
    }
    fn merge(&self, source: &str) -> Result<String, String> {
        let cfg = config(source)?;
        let matching: Vec<_> = list(&cfg["models"])
            .iter()
            .filter(|m| m["alias"] == self.original["alias"] || m["model"] == self.original["model"])
            .collect();
        if (self.existing && matching != [&self.original]) || (!self.existing && !matching.is_empty()) {
            return Err("The model entry changed. Reopen settings before saving.".into());
        }
        apply_entry(source, &self.draft)
    }
}
#[derive(Clone)]
pub struct ModelFix {
    pub label: String,
    pub changes: V,
}

impl State {
    pub fn model_fixes(&self) -> Vec<ModelFix> {
        let m = &self.editor.plan["memory"];
        let mut fixes = self.editor.tested.clone();
        let ctx = number(&m["context"]);
        let kv = text(&m["kv"]);
        // an entry with no context runs at the engine's default: offer the one that fits
        if self.editor.draft["max-context"].is_null()
            && matches!(text(&m["verdict"]), "fits" | "ram")
            && let Some(n) = self.fitted_context()
            && n as f64 > ctx
        {
            fixes.push(ModelFix {
                label: format!("Use {} context", crate::fit::context(n as f64)),
                changes: json!({"max-context":n}),
            });
        }
        if m["verdict"] == "no" {
            let limits = &m["largest_context"];
            let n = context::longest(m, kv, (ctx as u64).saturating_sub(1));
            if n >= crate::fit::DEFAULT_CONTEXT {
                fixes.push(ModelFix {
                    label: format!("Use {} context", crate::fit::context(n as f64)),
                    changes: json!({"max-context":n}),
                });
            }
            for name in list(&self.editor.kv["supported"]).iter().map(text) {
                if !name.is_empty() && name != kv && ctx > 0. && number(&limits[name]["starts"]) >= ctx {
                    fixes.push(ModelFix { label: format!("Switch KV to {name}"), changes: json!({"kv":name}) });
                }
            }
        }
        fixes.truncate(3);
        fixes
    }

    /// How many cards would hold the model whose settings are open, when the one they choose is too small for it: from the
    /// alternatives measured here, or from its row in the list.
    pub fn settings_fit_on(&self) -> Option<usize> {
        if !crate::fit::rejected(&self.editor.plan) || self.selected_cards().len() != 1 {
            return None;
        }
        let cards = |fix: &ModelFix| text(&fix.changes["gpu"]).split(',').count();
        let measured = self.editor.tested.iter().map(cards).find(|&n| n > 1);
        measured.or_else(|| self.plans.answers.get(&self.editor.id).and_then(crate::fit::fits_on_more))
    }

    /// The context the preview's plan gives an entry that names none (`context::fitting`), at most the model's limit.
    fn fitted_context(&self) -> Option<u64> {
        let m = &self.editor.plan["memory"];
        let limit = self.catalog(&self.editor.id)["maxContext"].as_u64().filter(|&n| n > 0).unwrap_or(u64::MAX);
        Some(context::fitting(m, m["kv"].as_str()?, limit)).filter(|&n| n > 0)
    }

    pub fn apply_model_fix(&mut self, changes: &V) {
        if self.modal.as_deref() != Some("model-settings")
            || self.editor.saving
            || self.editor.pending_since.is_some()
            || !self.model_fixes().iter().any(|f| f.changes == *changes)
        {
            return;
        }
        if let Some(n) = changes["max-context"].as_u64() {
            self.fields.insert("model-context", n.to_string());
        }
        self.editor.draft.as_object_mut().unwrap().extend(changes.as_object().unwrap().clone());
        self.preview_model();
    }

    // Ask the planner about alternatives before offering them. Probes never load a model.
    fn followup_plans(&self) -> std::collections::VecDeque<ModelFix> {
        let mut work = std::collections::VecDeque::new();
        let e = &self.editor;
        let mut cards = list(&self.hardware["gpus"]).to_vec();
        if cards.len() < 2 || !e.plan["update"].is_null() {
            return work;
        }
        let picked = self.selected_cards();
        let modes = ["peer", "split"];
        let mut add = |label: String, changes: V| work.push_back(ModelFix { label, changes });
        if crate::fit::rejected(&e.plan) || text(&e.plan["error"]).starts_with("gpu-mode ") {
            cards.sort_by_key(|g| std::cmp::Reverse(g["vram_mib"].as_u64().unwrap_or_default()));
            let name = |g: &V| text(&g["name"]).trim_start_matches("NVIDIA ").trim_start_matches("GeForce ").to_owned();
            if picked.len() == 1 && cards[0]["index"].as_u64() != picked[0].parse::<u64>().ok() {
                add(format!("Use the {}", name(&cards[0])), json!({"gpu":cards[0]["index"].to_string()}));
            }
            let current = text(&e.draft["gpu-mode"]);
            if let Some(extra) = cards.iter().find(|g| !picked.contains(&g["index"].to_string()))
                && let Some(mode) = [current, "peer", "split"]
                    .into_iter()
                    .find(|m| !m.is_empty() && e.mode_problem(m, picked.len() + 1).is_none())
            {
                let mut ids = picked.clone();
                ids.push(extra["index"].to_string());
                ids.sort_by_key(|n| n.parse::<u32>().ok());
                add(format!("Add the {}", name(extra)), json!({"gpu":ids.join(","),"gpu-mode":mode}));
            }
            if picked.len() > 1 {
                for mode in modes {
                    if mode != current && e.mode_problem(mode, picked.len()).is_none() {
                        add(
                            if mode == "peer" { "Run them as peers" } else { "Run them as split" }.into(),
                            json!({"gpu-mode":mode}),
                        );
                    }
                }
            }
        }
        if !e.learned {
            let ids = list(&self.hardware["gpus"]).iter().map(|g| g["index"].to_string()).collect::<Vec<_>>();
            for mode in modes {
                add(String::new(), json!({"gpu":ids[..2].join(","),"gpu-mode":mode}));
            }
            if ids.len() > 2 && e.peer_max == 0 {
                add(String::new(), json!({"gpu":ids.join(","),"gpu-mode":"peer"}));
            }
        }
        work
    }
    fn run_followup(&mut self, mut work: std::collections::VecDeque<ModelFix>) {
        let Some(probe) = work.pop_front() else {
            self.editor.learned = true;
            let count = self.selected_cards().len();
            let mode = text(&self.editor.draft["gpu-mode"]);
            if count > 1
                && self.editor.mode_problem(mode, count).is_some()
                && ["peer", "split"].into_iter().any(|k| self.editor.mode_problem(k, count).is_none())
            {
                self.preview_model();
            }
            return;
        };
        let serial = self.plans.serial;
        self.plans.pending = true;
        let mut entry = self.editor.draft.clone();
        entry.as_object_mut().unwrap().extend(probe.changes.as_object().unwrap().clone());
        let body = json!({"model":self.editor.id,"entry":entry,"pack":self.editor.pack});
        self.request("manager:request", json!(["POST", "/m/v1/models/fit", body, serial]), move |s, r| {
            if s.plans.serial != serial || s.modal.as_deref() != Some("model-settings") {
                return;
            }
            s.plans.pending = false;
            if let Ok(plan) = r {
                s.editor.observe_mode(&plan);
                if !probe.label.is_empty() && matches!(text(&plan["memory"]["verdict"]), "fits" | "ram") {
                    s.editor.tested.push(probe);
                }
            }
            s.run_followup(work);
        });
    }
    pub fn queue_model_preview(&mut self) -> Option<u64> {
        if self.modal.as_deref() != Some("model-settings") || self.editor.saving {
            return None;
        }
        self.stop_plans();
        self.editor.valid = self.validate_context();
        self.editor.pending_since = self.editor.valid.then(std::time::Instant::now);
        self.editor.valid.then_some(self.plans.serial)
    }
    pub fn preview_if_current(&mut self, rev: u64) {
        if self.plans.serial == rev {
            self.preview_model()
        }
    }
}

impl State {
    pub fn open_model(&mut self, id: &str) {
        let Some(p) = self.local_pack(id) else { return };
        let Some(source) = self.config["text"].as_str() else {
            self.error = "Wait for the model config to load.".into();
            return;
        };
        let cfg = match config(source) {
            Ok(c) => c,
            Err(e) => {
                self.error = e;
                return;
            }
        };
        let mut entries = list(&cfg["models"]).iter().filter(|e| self.inventory_path(e) == p["path"].as_str());
        let existing = entries.next();
        if entries.next().is_some() {
            self.error = "This file has multiple aliases. Edit the intended alias in Engine > Config.".into();
            return;
        }
        let original = match existing {
            Some(e) => e.clone(),
            None => match self.new_pack_draft(source, p).and_then(|s| config(&s)) {
                Ok(c) => c["models"][list(&cfg["models"]).len()].clone(),
                Err(e) => {
                    self.error = e;
                    return;
                }
            },
        };
        let mut editor = Editor {
            id: id.into(),
            pack: p["path"].clone(),
            existing: existing.is_some(),
            fill: existing.is_none() && self.unplanned(p),
            running: self.server["state"] == "running",
            pool: original["kv-pool"] == "full",
            ple: !original["ple-io"].is_null(),
            draft: original.clone(),
            original,
            ..Default::default()
        };
        if let Some(plan) = self.pack_plan(p) {
            editor.observe(plan);
            if !plan["update"].is_null() {
                editor.plan = plan.clone()
            }
        }
        let ctx = editor.original["max-context"].as_u64().map(|n| n.to_string()).unwrap_or_default();
        self.fields.insert("model-context", ctx);
        self.cache.remove("field-menu");
        self.editor = editor;
        self.modal = Some("model-settings".into());
        self.focus = Some("model-context");
        self.preview_model();
    }
    pub fn close_model(&mut self) {
        if self.editor.saving {
            return;
        }
        self.stop_plans();
        self.cache.remove("field-menu");
        self.modal = None;
        self.error.clear();
        self.editor = Default::default();
        self.plan_models();
    }
    pub fn selected_cards(&self) -> Vec<String> {
        let gpu = &self.editor.draft["gpu"];
        let all = || list(&self.hardware["gpus"]).iter().map(|g| g["index"].to_string());
        if gpu == "all" {
            return all().collect();
        }
        if let Some(n) = gpu.as_u64() {
            return vec![n.to_string()];
        }
        if text(gpu).is_empty() {
            return all().take(1).collect();
        }
        text(gpu).split(',').map(str::to_owned).collect()
    }
    pub fn choose_setting(&mut self, key: &str, value: &str) {
        if self.editor.saving || self.modal.as_deref() != Some("model-settings") {
            return;
        }
        match key {
            "gpu" => {
                let mut picked = self.selected_cards();
                let before = picked.len();
                if picked.iter().any(|x| x == value) {
                    if before <= 1 {
                        return;
                    }
                    picked.retain(|x| x != value);
                } else {
                    picked.push(value.into())
                }
                let ids: Vec<_> = list(&self.hardware["gpus"])
                    .iter()
                    .map(|g| g["index"].to_string())
                    .filter(|v| picked.contains(v))
                    .collect();
                if ids.is_empty() {
                    return;
                }
                self.editor.draft["gpu"] = json!(ids.join(","));
                if ids.len() == 1 {
                    self.editor.draft["gpu-mode"] = V::Null
                } else if before <= 1 {
                    let kind = text(&self.catalog(&self.editor.id)["type"]);
                    let dense =
                        kind == "dense" || (kind.is_empty() && self.editor.plan["memory"]["experts"]["total"] == 0);
                    self.editor.draft["gpu-mode"] = json!(if dense { "split" } else { "peer" });
                }
            }
            "max-context" => {
                self.fields.insert("model-context", value.into());
            }
            "max-running" if self.editor.supports_concurrency() => {
                self.editor.draft[key] = match value {
                    "" => V::Null,
                    "1" => json!(1),
                    "2" => json!(2),
                    "4" => json!(4),
                    _ => return,
                };
            }
            "kv-pool" if value.is_empty() && self.editor.original[key] != "full" => {
                self.editor.draft[key] = self.editor.original[key].clone()
            }
            "vision" if matches!(value, "off" | "dynamic") => self.editor.draft[key] = json!(value),
            "kv" | "gpu-mode" | "ple-io" | "kv-pool" => {
                self.editor.draft[key] = if value.is_empty() { V::Null } else { json!(value) }
            }
            _ => return,
        }
        self.preview_model();
    }
    pub fn preview_model(&mut self) {
        if self.modal.as_deref() != Some("model-settings") || self.editor.saving {
            return;
        }
        self.stop_plans();
        self.editor.pending_since = None;
        self.editor.valid = self.validate_context();
        if !self.editor.valid {
            return;
        }
        if self.ambiguous_legacy_pack(&self.editor.id) {
            self.editor.plan = json!({"update":"Update the Manager to check a specific model file."});
            return;
        }
        if self.editor.draft["gpu"] == "all" {
            self.editor.draft["gpu"] = json!(self.selected_cards().join(","))
        }
        if self.selected_cards().len() > 1 {
            let key = "gpu-mode";
            let count = self.selected_cards().len();
            let current = text(&self.editor.draft[key]);
            if current.is_empty() || self.editor.mode_problem(current, count).is_some() {
                let dense = self.catalog(&self.editor.id)["type"] == "dense"
                    || self.editor.plan["memory"]["experts"]["total"] == 0;
                let modes = if dense { ["split", "peer"] } else { ["peer", "split"] };
                if let Some(mode) = modes.into_iter().find(|k| self.editor.mode_problem(k, count).is_none()) {
                    self.editor.draft[key] = json!(mode);
                }
            }
        }
        self.editor.pending_since = Some(std::time::Instant::now());
        let serial = self.plans.serial;
        self.plans.pending = true;
        let body = json!({"model":self.editor.id,"entry":self.editor.draft,"pack":self.editor.pack});
        self.request("manager:request", json!(["POST", "/m/v1/models/fit", body, serial]), move |s, r| {
            if s.plans.serial != serial || s.modal.as_deref() != Some("model-settings") {
                return;
            }
            s.plans.pending = false;
            let plan = r.unwrap_or_else(|e| json!({"error":e}));
            s.editor.pending_since = None;
            s.editor.observe(&plan);
            s.editor.plan = plan;
            s.editor.tested.clear();
            if std::mem::take(&mut s.editor.fill)
                && let Some(n) = s.fitted_context()
                && s.editor.draft["max-context"] != n
            {
                s.fields.insert("model-context", n.to_string());
                s.preview_model();
                return;
            }
            s.run_followup(s.followup_plans());
        });
    }
    fn validate_context(&mut self) -> bool {
        self.error.clear();
        let raw = self.field("model-context").trim();
        let max = self.catalog(&self.editor.id)["maxContext"].as_u64().unwrap_or_default();
        self.editor.draft["max-context"] = if raw.is_empty() {
            V::Null
        } else {
            match raw.parse::<u64>() {
                Ok(n) if max > 0 && n > max => {
                    let name = self.catalog(&self.editor.id)["name"].as_str().unwrap_or("This model");
                    self.error = format!("{name} reads at most {} tokens.", crate::fit::grouped(max as f64));
                    return false;
                }
                Ok(n) if n >= 1024 => json!(n),
                _ => {
                    self.error = "The context length is a whole number of at least 1,024 tokens.".into();
                    return false;
                }
            }
        };
        true
    }
    /// Whether the settings in front are those of the model that is loaded now.
    pub fn edits_loaded_model(&self) -> bool {
        text(&self.editor.original["alias"]).eq_ignore_ascii_case(self.model())
    }
    /// Save, and start a running engine again with this model.
    pub fn save_model(&mut self) {
        let e = &self.editor;
        let measured = e.running && !e.saving && e.pending_since.is_none();
        if self.modal.as_deref() == Some("model-settings") && measured && crate::fit::rejected(&e.plan) {
            // the settings stay open under the question
            self.stop_plans();
            let request = json!({"op":"settings","target":null,"model":self.model(),"state":self.server["state"]});
            self.cache.insert("engine-confirm".into(), request);
            self.modal = Some("engine-confirm".into());
            return;
        }
        self.save_model_then(Then::StartEdited)
    }
    pub fn save_model_then(&mut self, then: Then) {
        if self.modal.as_deref() != Some("model-settings") || self.editor.saving || !self.validate_context() {
            return;
        }
        self.stop_plans();
        self.editor.pending_since = None;
        self.editor.saving = true;
        self.request("manager:request", json!(["GET", "/m/v1/config"]), move |s, r| {
            if s.modal.as_deref() != Some("model-settings") || !s.editor.saving {
                return;
            }
            let revision = r.as_ref().map(|v| v["revision"].clone()).unwrap_or_default();
            let draft = r.and_then(|v| s.editor.merge(v["text"].as_str().ok_or("The config could not be read.")?));
            let source = match draft {
                Ok(t) => t,
                Err(e) => {
                    s.editor.saving = false;
                    s.error = e;
                    return;
                }
            };
            let running = s.editor.running;
            if running != (s.server["state"] == "running") {
                s.editor.saving = false;
                s.error = "The engine state changed. Reopen settings before saving.".into();
                return;
            }
            let make: crate::server::settings_config::Remake =
                std::rc::Rc::new(|s: &State, source: &str| s.editor.merge(source));
            let done = move |s: &mut State, source: String, reply: &V| {
                s.editor.saving = false;
                s.stop_plans();
                s.modal = None;
                s.config_written(source, reply);
                s.plans.answers.remove(&s.editor.id);
                let same = s.edits_loaded_model();
                let edited = text(&s.editor.original["alias"]).to_owned();
                s.editor = Default::default();
                s.notice = "Saved model settings.".into();
                s.refresh_models();
                match then {
                    _ if !running => {}
                    Then::Nothing => {
                        s.notice = "Saved. The engine uses these settings after its next restart.".into();
                    }
                    Then::StartEdited => {
                        if !same {
                            // the open chat goes along: asking the model before it would load that one again
                            s.choose_model(&edited);
                            s.chat.picked.clear();
                        }
                        s.restart_engine(&edited);
                    }
                }
            };
            s.put_change_or(revision, source, make, done, |s| s.editor.saving = false);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn editor() -> State {
        let mut s = State::default();
        s.page = Page::Models;
        s.models = json!({"local":[{"model":"tiny","path":"/tiny"}],"catalog":{"models":[{"id":"tiny","type":"dense","maxContext":8192}]}});
        s.hardware = json!({"gpus":[{"index":0},{"index":2}]});
        s.config =
            json!({"text":json!({"models":[{"model":"/tiny","alias":"custom","kv":"fp16","kv-pool":42}]}).to_string()});
        s.open_model("tiny");
        s
    }
    #[test]
    fn settings_too_large_for_one_card_say_when_more_would_hold_the_model() {
        let mut s = editor();
        s.editor.draft["gpu"] = json!("0");
        s.editor.plan = json!({"memory":{"verdict":"no","cards":[{}]}});
        assert_eq!(s.settings_fit_on(), None, "nothing measured says so yet");
        s.plans.answers.insert(
            "tiny".into(),
            json!({"memory":{"verdict":"no","cards":[{}]},
            "across":{"memory":{"verdict":"fits","cards":[{},{}]}}}),
        );
        assert_eq!(s.settings_fit_on(), Some(2), "its row knows");
        s.plans.answers.clear();
        s.editor.tested = vec![
            ModelFix { label: "Use the other".into(), changes: json!({"gpu":"2"}) },
            ModelFix { label: "Add the other".into(), changes: json!({"gpu":"0,2","gpu-mode":"split"}) },
        ];
        assert_eq!(s.settings_fit_on(), Some(2), "or an alternative measured here");
        s.editor.plan["memory"]["verdict"] = json!("fits");
        assert_eq!(s.settings_fit_on(), None);
        s.editor.plan["memory"]["verdict"] = json!("no");
        s.editor.draft["gpu"] = json!("0,2");
        assert_eq!(s.settings_fit_on(), None, "they are chosen already");
    }
    #[test]
    fn settings_that_do_not_fit_are_asked_about_before_the_restart_and_cancel_goes_back_to_them() {
        let mut s = editor();
        s.server = json!({"state":"running"});
        s.editor.running = true;
        s.choose_setting("max-context", "4096");
        reply(&mut s, json!({"memory":{"verdict":"no","context":4096}}));
        s.save_model();
        assert_eq!(s.modal.as_deref(), Some("engine-confirm"));
        assert!(!s.editor.saving);
        s.cancel_engine();
        assert_eq!(s.modal.as_deref(), Some("model-settings"));
        assert_eq!(s.editor.draft["max-context"], 4096, "the changes are still there");
        s.save_model();
        s.confirm_engine();
        assert!(s.editor.saving, "saved once it is answered");
        assert_eq!(s.outbox.last().unwrap()["args"], json!(["GET", "/m/v1/config"]));
        // what fits is saved without a question
        let mut s = editor();
        s.server = json!({"state":"running"});
        s.editor.running = true;
        reply(&mut s, json!({"memory":{"verdict":"fits","context":8192}}));
        s.save_model();
        assert!(s.editor.saving);
    }
    #[test]
    fn concurrent_requests_are_numbers_in_the_plan_and_the_saved_entry() {
        let mut s = editor();
        assert!(s.editor.draft.get("max-running").is_none());
        for value in [1, 2, 4] {
            s.choose_setting("max-running", &value.to_string());
            let plan = &s.outbox.last().unwrap()["args"][2]["entry"];
            assert_eq!(plan["max-running"], value);
            let saved = s.editor.merge(text(&s.config["text"])).unwrap();
            assert_eq!(config(&saved).unwrap()["models"][0]["max-running"], value);
        }
        s.choose_setting("max-running", "");
        let saved = s.editor.merge(text(&s.config["text"])).unwrap();
        assert!(config(&saved).unwrap()["models"][0].get("max-running").is_none());
        for id in ["GLM-5.3-Flash", "ERNIE-5.5-Flash", ""] {
            s.editor.id = id.into();
            assert!(!s.editor.supports_concurrency());
            s.choose_setting("max-running", "2");
            assert!(s.editor.draft["max-running"].is_null());
        }
    }
    fn reply(s: &mut State, value: V) {
        let id = s.outbox.last().unwrap()["id"].clone();
        s.receive(json!({"id":id,"reply":{"ok":true,"value":value}}))
    }
    #[test]
    fn opening_an_unconfigured_pack_keeps_the_confirmed_split() {
        let mut s = State::default();
        let pack = json!({"model":"demo","path":"/demo"});
        s.models = json!({"local":[pack],"catalog":{"models":[{"id":"demo","type":"dense"}]}});
        s.config = json!({"text":"{}"});
        s.hardware = json!({"gpus":[{"index":0},{"index":2}]});
        s.setup.choices = json!({"setups":[{"model":"demo","fit":"no","entry":{}}]});
        s.plans.answers.insert(
            "demo".into(),
            json!({
                "memory":{"verdict":"fits","context":65536},
                "entry":{"gpu":"0,2","gpu-mode":"split","max-context":65536}
            }),
        );
        s.open_model("demo");
        assert_eq!(s.selected_cards(), ["0", "2"]);
        assert_eq!(s.editor.draft["gpu-mode"], "split");
        assert_eq!(s.editor.draft["max-context"], 65536);
        assert_eq!(s.outbox.last().unwrap()["args"][2]["entry"]["gpu"], "0,2");
    }
    #[test]
    fn fresh_entries_use_a_measured_plan_and_vision_is_editable() {
        let mut s = State::default();
        let pack = json!({"path":"/demo","model":"demo"});
        s.models =
            json!({"local":[pack],"catalog":{"models":[{"id":"demo","input":["text","image"],"maxContext":1048576}]}});
        s.config = json!({"text":"{}"});
        s.plans.answers.insert(
            "demo".into(),
            json!({"memory":{"verdict":"ram","context":524288},"entry":{"kv":"int8","max-context":524288}}),
        );
        s.open_model("demo");
        assert_eq!(s.editor.draft["max-context"], 524288);
        assert_eq!(s.editor.draft["kv"], "int8");
        s.choose_setting("vision", "dynamic");
        assert_eq!(s.editor.draft["vision"], "dynamic");
        s.choose_setting("vision", "off");
        assert_eq!(s.editor.draft["vision"], "off");

        let other = json!({"model":"demo","path":"/other"});
        let added = config(&s.new_pack_draft("", &other).unwrap()).unwrap();
        assert_eq!(added["models"][0]["max-context"], 8192);
        assert!(added["models"][0]["kv"].is_null());
        let saved = json!({"models":[{"alias":"old","model":"/demo","max-context":4096,"vision":1}]});
        assert_eq!(config(&s.new_pack_draft(&saved.to_string(), &pack).unwrap()).unwrap(), saved);
    }
    #[test]
    fn shared_file_cannot_silently_edit_the_first_alias() {
        let mut s = State::default();
        s.models = json!({"configured":{"models/m.basalt":"/models/m.basalt"},"local":[{"model":"m","path":"/models/m.basalt"}]});
        s.config = json!({"text":json!({"models":[{"alias":"a","model":"models/m.basalt"},{"alias":"b","model":"/models/m.basalt"}]}).to_string()});
        s.open_model("m");
        s.save_model();
        assert!(s.error.contains("multiple aliases"));
        assert!(s.outbox.is_empty());
    }

    #[test]
    fn only_the_latest_valid_typed_context_is_measured() {
        let mut s = editor();
        s.fields.insert("model-context", "2048".into());
        let stale = s.queue_model_preview().unwrap();
        s.fields.insert("model-context", "4096".into());
        let current = s.queue_model_preview().unwrap();
        let n = s.outbox.len();
        s.preview_if_current(stale);
        assert_eq!(s.outbox.len(), n);
        s.preview_if_current(current);
        assert_eq!(s.outbox.last().unwrap()["args"][2]["entry"]["max-context"], 4096);
        s.fields.insert("model-context", "9".into());
        assert!(s.queue_model_preview().is_none());
        assert!(!s.editor.valid);
    }
    #[test]
    fn card_limit_is_learned_without_loading_and_old_probes_are_discarded() {
        let mut s = editor();
        s.hardware = json!({"gpus":[{"index":0},{"index":1},{"index":2},{"index":3}]});
        s.editor.draft["gpu"] = json!("all");
        s.choose_setting("gpu-mode", "peer");
        reply(&mut s, json!({"error":"gpu-mode peer: Fixture takes at most 2 cards"}));
        assert_eq!(s.editor.mode_problem("peer", 4).as_deref(), Some("Max 2 cards"));
        let old = s.outbox.last().unwrap()["id"].clone();
        s.choose_setting("kv", "int8");
        assert_eq!(s.editor.draft["gpu-mode"], "split");
        s.receive(json!({"id":old,"reply":{"ok":true,"value":{"error":"gpu-mode split: Fixture does not run it"}}}));
        assert!(s.editor.mode_problem("split", 4).is_none());
        assert!(s.outbox.iter().all(|v| v["channel"] == "manager:abort" || v["args"][1] == "/m/v1/models/fit"));
    }
    #[test]
    fn only_confirmed_card_fixes_and_supported_kv_are_offered() {
        let mut s = editor();
        s.hardware = json!({"gpus":[{"index":0,"name":"A"},{"index":2,"name":"B"}]});
        reply(
            &mut s,
            json!({"kv":{"supported":["fp16","int8"]},"memory":{"kv":"fp16","context":16384,"verdict":"no",
            "largest_context":{"fp16":{"starts":10000},"int8":{"starts":33000},"other":{"starts":16384}}}}),
        );
        assert_eq!(s.model_fixes().len(), 2);
        assert_eq!(s.outbox.last().unwrap()["args"][2]["entry"]["gpu"], "0,2");
        reply(&mut s, json!({"memory":{"verdict":"fits"}}));
        let fixes = s.model_fixes();
        assert_eq!(
            fixes.iter().map(|f| f.label.as_str()).collect::<Vec<_>>(),
            ["Add the B", "Use 8K context", "Switch KV to int8"]
        );
        s.apply_model_fix(&fixes[0].changes);
        assert_eq!(s.editor.draft["gpu"], "0,2");
        assert_eq!(s.outbox.last().unwrap()["args"][2]["entry"]["gpu-mode"], "peer");
    }
    #[test]
    fn stale_plans_and_invalid_lengths_do_not_replace_the_current_draft() {
        let mut s = editor();
        let id = s.outbox[0]["id"].clone();
        s.choose_setting("max-context", "4096");
        assert_eq!(s.outbox[1]["channel"], "manager:abort");
        reply(&mut s, json!({"memory":{"context":4096}}));
        s.receive(json!({"id":id,"reply":{"ok":true,"value":{"memory":{"context":100}}}}));
        assert_eq!(s.editor.plan["memory"]["context"], 4096);
        s.choose_setting("max-context", "8193");
        assert_eq!(s.error, "This model reads at most 8,192 tokens.");
        for bad in ["1023", "8193", "1.1", "tokens"] {
            s.choose_setting("max-context", bad);
            assert!(!s.error.is_empty());
            s.save_model();
            assert!(!s.editor.saving);
        }
    }
    #[test]
    fn cards_follow_hardware_order_and_mode_requires_two() {
        let mut s = editor();
        s.choose_setting("gpu", "2");
        assert_eq!(s.editor.draft["gpu"], "0,2");
        assert_eq!(s.editor.draft["gpu-mode"], "split");
        s.choose_setting("gpu", "0");
        s.choose_setting("gpu", "2");
        assert_eq!(s.editor.draft["gpu"], "2");
        assert!(s.editor.draft["gpu-mode"].is_null());
    }
    #[test]
    fn model_save_updates_the_cached_editor_without_waiting_for_a_stream_event() {
        let mut s = editor();
        s.discard_settings_draft();
        s.choose_setting("kv", "int8");
        s.save_model();
        let original = s.config.clone();
        reply(&mut s, original);
        let saved = s.outbox.last().unwrap()["args"][2]["text"].clone();
        reply(&mut s, V::Null);
        assert_eq!(s.config["text"], saved);
        assert_eq!(s.field("settings-draft"), saved.as_str().unwrap());
        assert_eq!(config(s.field("settings-draft")).unwrap()["models"][0]["kv"], "int8");
    }
    #[test]
    fn save_preserves_unrelated_settings_and_restarts_only_after_write() {
        let mut s = editor();
        s.server = json!({"state":"running"});
        s.open_model("tiny");
        s.choose_setting("kv-pool", "full");
        s.choose_setting("kv-pool", "");
        s.choose_setting("kv", "");
        s.save_model();
        let fresh = json!({"threads":6,"models":[s.editor.original,{"alias":"another","model":"elsewhere"}]});
        reply(&mut s, json!({"text":fresh.to_string()}));
        let args = &s.outbox.last().unwrap()["args"];
        assert_eq!(args[0], "PUT");
        let saved = config(text(&args[2]["text"])).unwrap();
        assert_eq!(saved["threads"], 6);
        assert_eq!(saved["models"][1], fresh["models"][1]);
        assert_eq!(saved["models"][0]["kv-pool"], 42);
        assert!(saved["models"][0].get("kv").is_none());
        reply(&mut s, V::Null);
        assert_eq!(s.outbox.last().unwrap()["args"][1], "/m/v1/server/stop");
        reply(&mut s, V::Null);
        assert_eq!(s.outbox.last().unwrap()["args"][1], "/m/v1/server/start");
    }
    #[test]
    fn a_running_engine_goes_on_or_starts_again_with_the_edited_model() {
        for (then, wanted, picked) in [(Then::Nothing, None, "other"), (Then::StartEdited, Some("custom"), "")] {
            let mut s = editor();
            s.close_model();
            let mut cfg = config(text(&s.config["text"])).unwrap();
            cfg["models"].as_array_mut().unwrap().push(json!({"model":"/other","alias":"other"}));
            s.config = json!({"text":cfg.to_string()});
            s.server = json!({"state":"running"});
            s.frame = json!({"models":[{"id":"other","status":{"value":"loaded"}},{"id":"custom","status":{"value":"unloaded"}}]});
            s.chat.picked = "other".into();
            s.open_model("tiny");
            assert!(!s.edits_loaded_model());
            s.choose_setting("kv", "int8");
            s.save_model_then(then);
            let read = s.config.clone();
            reply(&mut s, read);
            assert_eq!(s.outbox.last().unwrap()["args"][0], "PUT");
            reply(&mut s, V::Null);
            let stops = s.outbox.last().unwrap()["args"][1] == "/m/v1/server/stop";
            assert_eq!(stops, wanted.is_some());
            if stops {
                reply(&mut s, json!({"state":"stopped"}));
            } else {
                assert!(s.notice.contains("next restart"), "{}", s.notice);
            }
            assert_eq!(s.data("want-model").as_str(), wanted);
            assert_eq!(s.chat.picked, picked, "a chat does not bring the model before back");
        }
    }
    #[test]
    fn changed_entry_or_failed_write_cannot_restart() {
        let mut s = editor();
        s.save_model();
        let count = s.outbox.len();
        reply(&mut s, json!({"text":"{}"}));
        assert_eq!(s.outbox.len(), count);
        assert!(s.error.contains("changed"));
        s.close_model();
        s.server = json!({"state":"running"});
        s.open_model("tiny");
        s.save_model();
        let cfg = s.config.clone();
        reply(&mut s, cfg);
        let id = s.outbox.last().unwrap()["id"].clone();
        let count = s.outbox.len();
        s.receive(json!({"id":id,"reply":{"ok":false,"error":"write failed"}}));
        assert_eq!(s.outbox.len(), count);
        assert_eq!(s.error, "write failed");
    }
    #[test]
    fn an_entry_with_no_context_shows_the_default_and_offers_the_one_that_fits() {
        let mut s = editor();
        s.models["catalog"]["models"][0]["maxContext"] = json!(1048576);
        assert_eq!(s.field("model-context"), "", "the field shows the engine default");
        assert!(s.editor.draft["max-context"].is_null());
        reply(
            &mut s,
            json!({"memory":{"verdict":"fits","kv":"fp16","context":8192,
                "largest_context":{"fp16":{"starts":1048576,"fits":150000},"int8":{"starts":400000}}}}),
        );
        let fixes = s.model_fixes();
        assert_eq!(fixes.iter().map(|f| f.label.as_str()).collect::<Vec<_>>(), ["Use 128K context"]);
        assert_eq!(fixes[0].changes, json!({"max-context":131072}));
        // nothing is written until the person saves
        assert!(!s.outbox.iter().any(|r| r["args"][0] == "PUT"));
        s.apply_model_fix(&fixes[0].changes);
        assert_eq!(s.field("model-context"), "131072");
        assert_eq!(s.outbox.last().unwrap()["args"][2]["entry"]["max-context"], 131072);
        reply(
            &mut s,
            json!({"memory":{"verdict":"fits","kv":"fp16","context":131072,
            "largest_context":{"fp16":{"starts":200000}}}}),
        );
        assert!(s.model_fixes().is_empty(), "an entry that names its context is left as it is");
        // the model's limit caps it
        let mut s = editor();
        reply(
            &mut s,
            json!({"memory":{"verdict":"fits","kv":"fp16","context":4096,
            "largest_context":{"fp16":{"starts":200000}}}}),
        );
        assert_eq!(s.model_fixes()[0].changes, json!({"max-context":8192}));
    }
    #[test]
    fn a_new_entry_drafted_before_its_plan_takes_the_context_the_first_preview_fits() {
        let mut s = State::default();
        let pack = json!({"model":"demo","path":"/demo"});
        s.models = json!({"local":[pack],"catalog":{"models":[{"id":"demo","maxContext":1048576}]}});
        s.config = json!({"text":"{}"});
        s.open_model("demo");
        assert_eq!(s.field("model-context"), "8192");
        reply(
            &mut s,
            json!({"memory":{"verdict":"fits","kv":"int8","context":8192,
            "largest_context":{"int8":{"starts":100000}}}}),
        );
        assert_eq!(s.field("model-context"), "65536");
        assert_eq!(s.outbox.last().unwrap()["args"][2]["entry"]["max-context"], 65536);
        // once only: the person's own context stays
        reply(
            &mut s,
            json!({"memory":{"verdict":"fits","kv":"int8","context":65536,
            "largest_context":{"int8":{"starts":100000}}}}),
        );
        s.choose_setting("max-context", "16384");
        reply(
            &mut s,
            json!({"memory":{"verdict":"fits","kv":"int8","context":16384,
            "largest_context":{"int8":{"starts":100000}}}}),
        );
        assert_eq!(s.field("model-context"), "16384");
    }
    #[test]
    fn model_settings_refused_for_a_changed_file_are_made_again_on_the_file_as_it_is_now() {
        let mut s = editor();
        s.choose_setting("kv", "int8");
        s.save_model();
        let current = s.config["text"].clone();
        reply(&mut s, json!({"text":current,"revision":"r1"}));
        let put = s.outbox.last().unwrap().clone();
        assert_eq!(put["args"][2]["revision"], "r1");
        s.receive(json!({"id":put["id"],"reply":{"ok":false,"error":basalt_common::CONFIG_CHANGED}}));
        assert!(s.editor.saving && s.error.is_empty());
        let read = s.outbox.last().unwrap().clone();
        assert_eq!(read["args"], json!(["GET", "/m/v1/config"]));
        let fresh = json!({"threads":6,"models":[s.editor.original.clone()]});
        s.receive(json!({"id":read["id"],"reply":{"ok":true,"value":{"text":fresh.to_string(),"revision":"r2"}}}));
        let again = s.outbox.last().unwrap().clone();
        assert_eq!((&again["args"][0], &again["args"][2]["revision"]), (&json!("PUT"), &json!("r2")));
        let saved = config(text(&again["args"][2]["text"])).unwrap();
        assert_eq!((saved["threads"].clone(), saved["models"][0]["kv"].clone()), (6.into(), "int8".into()));
        reply(&mut s, json!({"kept":"1","revision":"r3"}));
        assert!(!s.editor.saving);
        assert_eq!(s.notice, "Saved model settings.");
    }
}

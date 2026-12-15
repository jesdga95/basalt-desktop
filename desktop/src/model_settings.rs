use crate::{
    entry::{apply_entry, config, pack_draft},
    state::*,
};
use serde_json::{Value as V, json};

#[derive(Default)]
pub struct Editor {
    pub id: String,
    pub original: V,
    pack: V,
    pid: V,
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
}
impl Editor {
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
            .filter(|m| {
                m["alias"] == self.original["alias"] || (!self.existing && m["model"] == self.original["model"])
            })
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
        if m["verdict"] == "no" {
            let ctx = number(&m["context"]);
            let kv = text(&m["kv"]);
            let limits = &m["largest_context"];
            let max = number(&limits[kv]["starts"]);
            if let Some(n) = [8192, 16384, 32768, 65536, 131072, 262144, 524288, 1048576]
                .into_iter()
                .rev()
                .find(|&n| n as f64 <= max && (n as f64) < ctx)
            {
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
        if e.plan["memory"]["verdict"] == "no" || text(&e.plan["error"]).starts_with("gpu-mode ") {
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
        let existing = list(&cfg["models"])
            .iter()
            .filter(|e| self.inventory_path(e) == p["path"].as_str())
            .min_by_key(|e| !text(&e["alias"]).eq_ignore_ascii_case(self.model()));
        let original = match existing {
            Some(e) => e.clone(),
            None => match pack_draft(source, p).and_then(|s| config(&s)) {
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
            pid: self.server["pid"].clone(),
            existing: existing.is_some(),
            running: self.server["state"] == "running",
            pool: original["kv-pool"] == "full",
            ple: !original["ple-io"].is_null(),
            draft: original.clone(),
            original,
            ..Default::default()
        };
        if let Some(plan) = self.plans.answers.get(id) {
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
            "kv-pool" if value.is_empty() && self.editor.original[key] != "full" => {
                self.editor.draft[key] = self.editor.original[key].clone()
            }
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
    pub fn save_model(&mut self) {
        if self.modal.as_deref() != Some("model-settings") || self.editor.saving || !self.validate_context() {
            return;
        }
        self.stop_plans();
        self.editor.pending_since = None;
        self.editor.saving = true;
        self.request("manager:request", json!(["GET", "/m/v1/config"]), |s, r| {
            if s.modal.as_deref() != Some("model-settings") || !s.editor.saving {
                return;
            }
            let draft = r.and_then(|v| s.editor.merge(v["text"].as_str().ok_or("The config could not be read.")?));
            let source = match draft {
                Ok(t) => t,
                Err(e) => {
                    s.editor.saving = false;
                    s.error = e;
                    return;
                }
            };
            let restart = s.editor.running;
            if restart != (s.server["state"] == "running") || (restart && s.editor.pid != s.server["pid"]) {
                s.editor.saving = false;
                s.error = "The engine state changed. Reopen settings before saving.".into();
                return;
            }
            let pid = s.editor.pid.clone();
            s.request("manager:request", json!(["PUT","/m/v1/config",{"text":source}]), move |s, r| {
                s.editor.saving = false;
                if let Err(e) = r {
                    s.error = e;
                    return;
                }
                s.stop_plans();
                s.modal = None;
                s.plans.answers.remove(&s.editor.id);
                s.editor = Default::default();
                s.notice = "Saved model settings.".into();
                s.refresh_models();
                if restart {
                    if s.server["state"] == "running"
                        && pid.is_u64()
                        && s.server["pid"] == pid
                        // Older Managers ignore expected_pid. Only the new protocol includes launch bindings.
                        && s.server.get("launched_packs").is_some()
                        && (!s.plans.waiting_frame || s.connected)
                        && !s.stream_failed
                    {
                        s.restart_engine();
                    } else {
                        s.notice =
                            "Model settings saved. The original engine could not be confirmed and was not restarted."
                                .into();
                    }
                }
            });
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
    fn reply(s: &mut State, value: V) {
        let id = s.outbox.last().unwrap()["id"].clone();
        s.receive(json!({"id":id,"reply":{"ok":true,"value":value}}))
    }
    #[test]
    fn editing_an_alias_preserves_its_relative_path_and_sibling() {
        let mut s = State::default();
        s.server = json!({"state":"running"});
        s.frame = json!({"models":[{"id":"active","status":{"value":"loaded"}}]});
        let path = r"C:\server\models\b.basalt";
        s.models = json!({"configured":{"models/b.basalt":path},"local":[{"model":"m","path":"/a"},{"model":"m","path":path}]});
        let mut cfg = json!({"models":[{"alias":"other","model":"models/b.basalt"},{"alias":"active","model":"models/b.basalt","kv":"fp16"}]});
        s.config = json!({"text":cfg.to_string()});
        s.open_model("m");
        assert_eq!(s.editor.pack, path);
        assert_eq!(s.editor.original["alias"], "active");
        s.editor.draft["kv"] = json!("int8");
        let saved = config(&s.editor.merge(&cfg.to_string()).unwrap()).unwrap();
        assert_eq!(saved["models"][0], cfg["models"][0]);
        assert_eq!(saved["models"][1]["kv"], "int8");
        assert_eq!(saved["models"][1]["model"], "models/b.basalt");
        cfg["models"][1]["kv"] = json!("nvfp4");
        assert!(s.editor.merge(&cfg.to_string()).is_err());
    }
    #[test]
    fn editor_discards_late_plans_and_does_not_restart_a_replacement_process() {
        let mut s = editor();
        let old = s.outbox.last().unwrap()["id"].clone();
        let draft = s.editor.draft.clone();
        s.receive(json!({"event":"stream:message","data":{"type":"server","state":"running","pid":7}}));
        s.receive(json!({"id":old,"reply":{"ok":true,"value":{"memory":{"verdict":"fits"}}}}));
        assert!(s.editor.plan.is_null());
        assert_eq!(s.editor.draft, draft);
        s.receive(json!({"event":"stream:message","data":{"type":"state","data":{"models":[]}}}));
        assert_ne!(s.outbox.last().unwrap()["id"], old);
        s.close_model();
        s.open_model("tiny");
        s.server["pid"] = json!(8);
        let cfg = s.config.clone();
        s.save_model();
        reply(&mut s, cfg);
        assert!(s.error.contains("engine state changed"));
        assert!(!s.outbox.iter().any(|q| q["args"][0] == "PUT"));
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
    fn save_preserves_unrelated_settings_and_restarts_only_after_write() {
        let mut s = editor();
        s.server = json!({"state":"running","pid":7,"launched_packs":{}});
        s.connected = true;
        s.plans.waiting_frame = true;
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
        assert_eq!(s.outbox.last().unwrap()["args"][1], "/m/v1/server/stop?expected_pid=7");
        reply(&mut s, V::Null);
        assert_eq!(s.outbox.last().unwrap()["args"][1], "/m/v1/server/start");
    }
    #[test]
    fn a_legacy_manager_can_save_without_stopping_an_unverified_process() {
        for server in [json!({"state":"running"}), json!({"state":"running","pid":7})] {
            let mut s = editor();
            s.close_model();
            s.server = server;
            s.open_model("tiny");
            s.save_model();
            let cfg = s.config.clone();
            reply(&mut s, cfg);
            reply(&mut s, V::Null);
            assert!(s.notice.contains("not restarted"));
            assert!(!s.outbox.iter().any(|q| text(&q["args"][1]).starts_with("/m/v1/server/stop")));
        }
    }
    #[test]
    fn a_successful_write_cannot_restart_a_replacement_or_stopped_process() {
        for event in [json!({"type":"server","state":"running","pid":8}), json!({"type":"server","state":"stopped"})] {
            let mut s = editor();
            s.close_model();
            s.server = json!({"state":"running","pid":7});
            s.open_model("tiny");
            s.save_model();
            let cfg = s.config.clone();
            reply(&mut s, cfg);
            let put = s.outbox.last().unwrap().clone();
            assert_eq!(put["args"][0], "PUT");
            s.receive(json!({"event":"stream:message","data":event}));
            s.receive(json!({"id":put["id"],"reply":{"ok":true,"value":{}}}));
            assert!(s.notice.contains("not restarted"));
            assert!(
                !s.outbox
                    .iter()
                    .any(|q| text(&q["args"][1]).starts_with("/m/v1/server/stop")
                        || q["args"][1] == "/m/v1/server/start")
            );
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
}

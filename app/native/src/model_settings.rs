use crate::{
    entry::{apply_entry, config, pack_draft},
    state::*,
};
use serde_json::{Value as V, json};

#[derive(Default)]
pub struct Editor {
    pub id: String,
    pub original: V,
    pub draft: V,
    pub plan: V,
    pub kv: V,
    pub pool: bool,
    pub ple: bool,
    pub running: bool,
    pub saving: bool,
    existing: bool,
}
impl Editor {
    fn observe(&mut self, plan: &V) {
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
        let existing = list(&cfg["models"]).iter().find(|e| e["model"] == p["path"]);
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
            existing: existing.is_some(),
            running: self.server["state"] == "running",
            pool: original["kv-pool"] == "full",
            ple: !original["ple-io"].is_null(),
            draft: original.clone(),
            original,
            ..Default::default()
        };
        if let Some(plan) = self.plans.answers.get(id) {
            editor.observe(plan)
        }
        let ctx = editor.original["max-context"].as_u64().map(|n| n.to_string()).unwrap_or_default();
        self.fields.insert("model-context", ctx);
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
        self.editor.plan = V::Null;
        if !self.validate_context() {
            return;
        }
        if self.editor.draft["gpu"] == "all" {
            self.editor.draft["gpu"] = json!(self.selected_cards().join(","))
        }
        let serial = self.plans.serial;
        self.plans.pending = true;
        let body = json!({"model":self.editor.id,"entry":self.editor.draft});
        self.request("manager:request", json!(["POST", "/m/v1/models/fit", body, serial]), move |s, r| {
            if s.plans.serial != serial || s.modal.as_deref() != Some("model-settings") {
                return;
            }
            s.plans.pending = false;
            let plan = r.unwrap_or_else(|e| json!({"error":e}));
            s.editor.observe(&plan);
            s.editor.plan = plan;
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
                    self.error = format!("This model reads at most {max} tokens.");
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
            if restart != (s.server["state"] == "running") {
                s.editor.saving = false;
                s.error = "The engine state changed. Reopen settings before saving.".into();
                return;
            }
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
                    s.call("manager:request", json!(["POST", "/m/v1/server/stop"]), |s, _| s.server_op("start"));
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
    fn stale_plans_and_invalid_lengths_do_not_replace_the_current_draft() {
        let mut s = editor();
        let id = s.outbox[0]["id"].clone();
        s.choose_setting("max-context", "4096");
        assert_eq!(s.outbox[1]["channel"], "manager:abort");
        reply(&mut s, json!({"memory":{"context":4096}}));
        s.receive(json!({"id":id,"reply":{"ok":true,"value":{"memory":{"context":100}}}}));
        assert_eq!(s.editor.plan["memory"]["context"], 4096);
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

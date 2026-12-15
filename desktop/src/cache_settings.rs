use crate::{entry::config, state::*};
use serde_json::{Value as V, json};
pub const LIMITS: [(&str, &str); 2] =
    [("conversation-cache-mib", "RAM limit"), ("conversation-cache-disk-mib", "Disk limit")];

fn limit(v: &V) -> String {
    if let Some(n) = v.as_u64().filter(|n| *n > 0) { format!("{n} MiB") } else { "Off".into() }
}
pub fn summary(cfg: &V, key: &str) -> String {
    let mut notes = vec![limit(&cfg["engine"][key])];
    for m in list(&cfg["models"]).iter().filter(|m| !m[key].is_null()) {
        let name = m["alias"].as_str().unwrap_or_else(|| text(&m["model"]));
        notes.push(format!("{name} uses {}", limit(&m[key])));
    }
    notes.join(" · ")
}
pub fn usage(frame: &V) -> String {
    let c = &frame["conversation"];
    let Some(parked) = c["parked"].as_u64() else { return "Nothing parked yet".into() };
    let mut facts = vec![format!("{} in RAM, {parked} parked", bytes(number(&c["bytes"])))];
    for (key, label) in [("evictions", "evicted"), ("refused", "refused for lack of RAM")] {
        if let Some(n) = c[key].as_u64().filter(|n| *n > 0) {
            facts.push(format!("{n} {label}"))
        }
    }
    if let Some(n) = c["disk_files"].as_u64() {
        facts.push(format!("{} on disk for this model ({n} files)", bytes(number(&c["disk_bytes"]))))
    }
    facts.join(" · ")
}
pub(crate) fn set_limit(cfg: &mut V, key: &str, n: u64) {
    if n == 0 {
        if let Some(engine) = cfg["engine"].as_object_mut() {
            engine.remove(key);
            if engine.is_empty() {
                cfg.as_object_mut().unwrap().remove("engine");
            }
        }
    } else {
        cfg["engine"][key] = json!(n)
    }
}

impl State {
    pub fn cache_config(&self) -> Result<V, String> {
        let source = if self.data("salty-config") == true {
            self.field("config")
        } else {
            self.config["text"].as_str().ok_or("Wait for the config to load.")?
        };
        let cfg = config(source)?;
        if !cfg["engine"].is_null() && !cfg["engine"].is_object() {
            return Err("The engine settings must be a JSON object.".into());
        }
        Ok(cfg)
    }
    pub fn edit_limit(&mut self, key: &'static str) {
        if !LIMITS.iter().any(|(k, _)| *k == key) {
            return;
        }
        let cfg = match self.cache_config() {
            Ok(c) => c,
            Err(e) => {
                self.error = e;
                return;
            }
        };
        self.cache.insert("cache-key".into(), json!(key));
        self.cache.insert("cache-base".into(), cfg.clone());
        self.fields.insert("cache-limit", cfg["engine"][key].as_u64().unwrap_or_default().to_string());
        self.modal = Some("cache-limit".into());
        self.focus = Some("cache-limit");
        self.error.clear();
    }
    pub fn review_limit(&mut self) {
        if self.modal.as_deref() != Some("cache-limit") {
            return;
        }
        let key = text(self.data("cache-key"));
        let Ok(n @ 0..=10_000_000) = self.field("cache-limit").trim().parse::<u64>() else {
            self.error = "Enter a whole number from 0 to 10,000,000 MiB.".into();
            return;
        };
        let Ok(mut cfg) = self.cache_config() else {
            self.error = "Check the config before editing the limit.".into();
            return;
        };
        if cfg != *self.data("cache-base") {
            self.error = "The config changed. Reopen the limit to use the current file.".into();
            return;
        }
        set_limit(&mut cfg, key, n);
        self.error.clear();
        self.edit_config(format!("{cfg:#}\n"));
        self.check_config();
    }
    pub fn cache_size(&self) -> f64 {
        list(&self.data("/m/v1/storage")["conversations"]).iter().map(|d| number(&d["bytes"])).sum()
    }
    fn clear_target(&self) -> V {
        json!({"state":self.server["state"],"model":self.model(),"folders":self.data("/m/v1/storage")["conversations"]})
    }
    pub fn ask_clear_cache(&mut self) {
        if !self.shows_config()
            || self.data("engine-busy") == true
            || !matches!(text(&self.server["state"]), "running" | "stopped" | "failed")
        {
            return;
        }
        self.cache.insert("clear-target".into(), self.clear_target());
        self.modal = Some("clear-cache".into());
    }
    pub fn confirm_clear_cache(&mut self) {
        if self.modal.as_deref() != Some("clear-cache") || !self.shows_config() {
            return;
        }
        self.modal = None;
        if self.cache.remove("clear-target") != Some(self.clear_target()) || self.data("engine-busy") == true {
            self.error = "The engine or cache changed. Check it again before clearing.".into();
            return;
        }
        self.cache.insert("engine-busy".into(), json!(true));
        if self.server["state"] == "running" {
            self.request("manager:request", json!(["POST", "/m/v1/server/stop"]), |s, r| match r {
                Ok(_) => s.clear_cache_files(true),
                Err(e) => {
                    s.cache.remove("engine-busy");
                    s.error = e
                }
            });
        } else {
            self.clear_cache_files(false)
        }
    }
    fn clear_cache_files(&mut self, restart: bool) {
        self.request("manager:request", json!(["POST", "/m/v1/storage/clear"]), move |s, r| {
            s.cache.remove("engine-busy");
            match r {
                Ok(v) => s.notice = format!("Cleared {} of conversation files.", bytes(number(&v["freed_bytes"]))),
                Err(e) => s.error = e,
            }
            s.fetch("/m/v1/storage");
            if restart {
                s.server_op("start")
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn limit_goes_to_checked_editor_and_preserves_overrides() {
        let mut s = State::default();
        let key = LIMITS[0].0;
        s.config = json!({"text":json!({"engine":{(key):256},"models":[{"alias":"other",(key):1024}]}).to_string()});
        assert_eq!(summary(&s.cache_config().unwrap(), key), "256 MiB · other uses 1024 MiB");
        s.edit_limit(key);
        s.fields.insert("cache-limit", "10000001".into());
        s.review_limit();
        assert!(s.outbox.is_empty());
        s.fields.insert("cache-limit", "0".into());
        s.review_limit();
        let draft = config(s.field("config")).unwrap();
        assert!(draft.get("engine").is_none());
        assert_eq!(draft["models"][0][key], 1024);
        assert_eq!(s.outbox.len(), 1);
        assert_eq!(s.outbox[0]["args"][1], "/m/v1/config/check");
    }
    #[test]
    fn clearing_requires_confirmation_and_a_successful_stop() {
        let mut s = State::default();
        s.page = Page::Engine;
        s.server_tab = ServerTab::Config;
        s.server = json!({"state":"running"});
        s.ask_clear_cache();
        assert!(s.outbox.is_empty());
        s.confirm_clear_cache();
        s.confirm_clear_cache();
        assert_eq!(s.outbox.len(), 1);
        assert_eq!(s.outbox[0]["args"][1], "/m/v1/server/stop");
        s.receive(json!({"id":1,"reply":{"ok":false,"error":"busy"}}));
        assert_eq!(s.outbox.len(), 1);
        s.ask_clear_cache();
        s.confirm_clear_cache();
        s.receive(json!({"id":2,"reply":{"ok":true}}));
        assert_eq!(s.outbox[2]["args"][1], "/m/v1/storage/clear");
        s.receive(json!({"id":3,"reply":{"ok":true,"value":{"freed_bytes":42}}}));
        assert_eq!(s.outbox.last().unwrap()["args"][1], "/m/v1/server/start");
    }
}

use crate::{entry::config, state::*};
use serde_json::{Value as V, json};
use std::collections::{HashMap, VecDeque};
#[derive(Default)]
pub struct Plans {
    pub answers: HashMap<String, V>,
    queue: VecDeque<String>,
    pub(crate) serial: u64,
    pub(crate) pending: bool,
    pub(crate) config_ready: bool,
    pub(crate) config_request: u64,
    pub(crate) inventory_ready: bool,
    pub(crate) waiting_frame: bool,
}
pub fn grouped(n: f64) -> String {
    let digits = (n.round() as u64).to_string();
    let mut s = String::new();
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            s.push(',');
        }
        s.push(d);
    }
    s
}

pub fn context(n: f64) -> String {
    if n >= 1048576. { format!("{}M", (n / 1048576. * 10.).round() / 10.) } else { format!("{:.0}K", n / 1024.) }
}
pub fn memory_size(n: f64) -> String {
    let g = n / 1073741824.;
    if g < 10. { format!("{g:.1} GB") } else { format!("{g:.0} GB") }
}
pub fn verdict(v: &V) -> String {
    let m = &v["memory"];
    let ctx = context(number(&m["context"]));
    match text(&m["verdict"]) {
        "fits" => format!("Fits · {ctx} context"),
        "ram" => format!("Experts in RAM · {ctx} context"),
        "no" => "Doesn’t fit".into(),
        _ => "No fit preview".into(),
    }
}
/// A running process may still own some of the memory a restart would release.
/// Keep the original rejection for the details and never turn uncertainty into a pass.
pub fn restart_warning(plan: &V) -> Option<&'static str> {
    let m = &plan["memory"];
    let info = &plan["restart"];
    if m["verdict"] != "no" || !text(&plan["error"]).is_empty() || !info.is_object() {
        return None;
    }
    let cards = list(&m["cards"]);
    let host = &m["host"];
    let unknown = list(&info["unknown_vram"]);
    let unmeasured = |card: &V| {
        let smi = list(&plan["cards"]).iter().find(|c| c["visible"] == card["visible"]).map(|c| &c["smi"]);
        unknown.contains(smi.filter(|v| v.is_number()).unwrap_or(&card["device"]))
    };
    // This is the mandatory startup allocation, not the elastic ceiling or the expert cache.
    // A peer cannot release memory on the main card.
    let floor = |c: &V| {
        ["weights", "workspace", "runtime", "vision", "reserve"].iter().map(|k| number(&c[*k])).sum::<f64>()
            + number(&c["kv"]["bytes"])
    };
    // Split placements redistribute layers and KV when any participating GPU frees memory.
    let redistributes = cards.iter().any(|c| c["role"] == "split") && cards.iter().any(unmeasured);
    let impossible = if redistributes {
        let capacity = |c: &V| {
            let total = number(&c["total"]);
            if unmeasured(c) { total } else { c["free"].as_f64().unwrap_or(total).min(total) }
        };
        cards.iter().all(|c| number(&c["total"]) > 0.)
            && cards.iter().map(floor).sum::<f64>() > cards.iter().map(capacity).sum::<f64>()
    } else {
        cards.iter().any(|c| {
            (number(&c["total"]) > 0. && floor(c) > number(&c["total"]))
                || (c["role"] == "main" && !unmeasured(c) && c["free"].is_number() && floor(c) > number(&c["free"]))
        })
    };
    if impossible
        || (number(&info["ram_total_mib"]) > 0. && number(&host["total"]) > number(&info["ram_total_mib"]) * 1048576.)
    {
        return None;
    }
    let gpu = cards.iter().any(|c| c["role"] != "peer" && unmeasured(c));
    let ram = info["ram_reclaimed"] == false
        && host["available"].is_number()
        && number(&host["total"]) > number(&host["available"]);
    match (gpu, ram) {
        (true, true) => Some("The estimate cannot count the VRAM and RAM the running engine may release."),
        (true, false) => Some("The estimate cannot count the VRAM the running engine may release."),
        (false, true) => Some("The estimate uses currently free RAM, before the running engine stops."),
        _ => None,
    }
}

pub fn card_name(plan: &V, card: &V) -> String {
    let cards = list(&plan["cards"]);
    let name = cards
        .iter()
        .find(|p| p["visible"] == card["visible"])
        .or_else(|| cards.get(card["visible"].as_u64()? as usize))
        .and_then(|c| c["name"].as_str());
    name.map(|v| v.trim_start_matches("NVIDIA ").trim_start_matches("GeForce ").into())
        .unwrap_or_else(|| format!("GPU {}", card["device"]))
}
impl State {
    /// Resolve only on the server. The desktop may use another operating system.
    pub fn inventory_path<'a>(&'a self, entry: &'a V) -> Option<&'a str> {
        let raw = entry["model"].as_str()?;
        Some(self.models["configured"][raw].as_str().unwrap_or(raw))
    }
    /// Explicit live status takes precedence over a remembered model name.
    pub fn running_pack(&self) -> Option<String> {
        if self.plans.waiting_frame
            || self.stream_failed
            || self.server["state"] != "running"
            || matches!(text(&self.frame["live"]["state"]), "asleep" | "starting" | "loading" | "stopped")
        {
            return None;
        }
        if let Some(models) = self.frame["models"].as_array() {
            let active = models.iter().find(|m| m["status"]["value"] == "loaded")?;
            if active["asleep"] == true {
                return None;
            }
        }
        self.loaded_pack()
    }
    pub(crate) fn invalidate_fit(&mut self, refresh: bool) {
        self.plans.answers.clear();
        self.stop_plans();
        if self.modal.as_deref() == Some("model-fit") {
            self.modal = None;
        }
        if self.modal.as_deref() == Some("model-settings") {
            self.editor.invalidate_preview();
            if refresh {
                self.preview_model();
            }
        } else if refresh {
            self.plan_models();
        }
    }
    pub(crate) fn stop_plans(&mut self) {
        if self.plans.pending {
            self.call("manager:abort", json!([self.plans.serial]), |_, _| {});
        }
        self.plans.serial += 1;
        self.plans.pending = false;
        self.plans.queue.clear();
    }
    pub(crate) fn ambiguous_legacy_pack(&self, id: &str) -> bool {
        !self.models["configured"].is_object()
            && list(&self.models["local"]).iter().filter(|p| p["model"] == id).nth(1).is_some()
    }
    pub(crate) fn plan_models(&mut self) {
        if self.bench.started.is_some()
            || self.modal.as_deref() == Some("model-settings")
            || self.page != Page::Models
            || self.plans.waiting_frame
            || !self.plans.inventory_ready
            || !self.plans.config_ready
        {
            return;
        }
        self.stop_plans();
        let mut ids: Vec<_> = list(&self.models["catalog"]["models"])
            .iter()
            .filter_map(|m| {
                let id = m["id"].as_str()?;
                (m["repo"].is_string() || self.local_pack(id).is_some()).then(|| id.to_owned())
            })
            .collect();
        ids.sort_by_key(|id| self.local_pack(id).is_none());
        self.plans.queue = ids.into();
        self.next_plan();
    }
    fn next_plan(&mut self) {
        let id = loop {
            let Some(id) = self.plans.queue.pop_front() else {
                return;
            };
            if !self.ambiguous_legacy_pack(&id) {
                break id;
            }
            self.plans.answers.insert(id, json!({"update":"Update the Manager to check a specific model file."}));
        };
        let mut body = json!({"model":id,"background":true});
        if let Some(path) = self.local_pack(&id).and_then(|p| p["path"].as_str()) {
            body["pack"] = json!(path);
            if let Ok(cfg) = config(text(&self.config["text"]))
                && let Some(entry) = list(&cfg["models"])
                    .iter()
                    .filter(|e| self.inventory_path(e) == Some(path))
                    .min_by_key(|e| !text(&e["alias"]).eq_ignore_ascii_case(self.model()))
            {
                body["entry"] = entry.clone();
            }
        }
        self.plans.serial += 1;
        self.plans.pending = true;
        let serial = self.plans.serial;
        self.request("manager:request", json!(["POST", "/m/v1/models/fit", body, serial]), move |s, r| {
            if s.page != Page::Models || s.plans.serial != serial {
                return;
            }
            s.plans.pending = false;
            s.plans.answers.insert(id, r.unwrap_or_else(|e| json!({"error":e})));
            s.next_plan();
        });
    }
    pub fn model_speed(&self, id: &str) -> f64 {
        if self.plans.answers.get(id).is_some_and(|a| a["memory"]["verdict"] == "no") {
            return 0.;
        }
        list(&self.data("/m/v1/speeds")["speeds"])
            .iter()
            .find(|v| {
                text(&v["model"]).eq_ignore_ascii_case(id) && text(&v["quant"]).to_ascii_lowercase().contains("nvfp4")
            })
            .map_or(0., |v| number(&v["tps"]))
    }
    pub fn show_fit(&mut self, id: &str) {
        if self.plans.answers.contains_key(id) {
            self.cache.insert("fit-model".into(), json!(id));
            self.modal = Some("model-fit".into());
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn older_managers_cannot_measure_an_ambiguous_file() {
        let mut s = State::default();
        s.models = json!({"local":[{"model":"m","path":"/a"},{"model":"m","path":"/b"}]});
        assert!(s.ambiguous_legacy_pack("m"));
        s.models["configured"] = json!({});
        assert!(!s.ambiguous_legacy_pack("m"));
    }
    #[test]
    fn preview_prefers_the_running_variant_and_alias() {
        let mut s = State::default();
        s.page = Page::Models;
        s.server = json!({"state":"running"});
        s.frame = json!({"models":[{"id":"active","status":{"value":"loaded"}}]});
        s.models = json!({"configured":{},"catalog":{"models":[{"id":"m"}]},"local":[{"model":"m","path":"/a"},{"model":"m","path":"/b"}]});
        s.config = json!({"text":json!({"models":[{"alias":"other","model":"/b"},{"alias":"active","model":"/b"}]}).to_string()});
        s.plans.inventory_ready = true;
        s.plans.config_ready = true;
        s.plan_models();
        let sent = &s.outbox[0]["args"][2];
        assert_eq!(sent["pack"], "/b");
        assert_eq!(sent["entry"]["alias"], "active");
    }
    #[test]
    fn only_one_plan_runs_and_leaving_ignores_late_results() {
        let mut s = State::default();
        s.page = Page::Models;
        s.models = json!({"catalog":{"models":[{"id":"remote","repo":"org/r"},{"id":"here"}]},"local":[{"model":"here","path":"/p"}]});
        s.config = json!({"text":"{\"models\":[{\"alias\":\"mine\",\"model\":\"/p\",\"kv\":\"int8\"}]}"});
        s.plans.inventory_ready = true;
        s.plans.config_ready = true;
        s.plan_models();
        assert_eq!(s.outbox.len(), 1);
        assert_eq!(s.outbox[0]["args"][2]["entry"]["kv"], "int8");
        s.receive(json!({"id":1,"reply":{"ok":true,"value":{"memory":{"verdict":"fits"}}}}));
        assert_eq!(s.outbox[1]["args"][2]["model"], "remote");
        s.go(Page::Chat);
        assert_eq!(s.outbox[2]["channel"], "manager:abort");
        s.receive(json!({"id":2,"reply":{"ok":true,"value":{}}}));
        assert!(!s.plans.answers.contains_key("remote"));
    }
    #[test]
    fn uncertain_restart_is_scoped_to_the_planned_gpu_and_host() {
        let mut p = json!({"memory":{"verdict":"no","cards":[{"visible":0,"device":0}],"host":{"total":3,"available":4}},
             "cards":[{"visible":0,"smi":2}],"restart":{"unknown_vram":[0],"ram_reclaimed":false}});
        assert!(restart_warning(&p).is_none());
        p["restart"]["unknown_vram"] = json!([2]);
        assert!(restart_warning(&p).unwrap().contains("VRAM"));
        p["memory"]["cards"][0]["total"] = json!(8192);
        p["memory"]["cards"][0]["weights"] = json!(12288);
        assert!(restart_warning(&p).is_none());
        p["memory"]["cards"][0]["weights"] = json!(4096);
        p["restart"]["unknown_vram"] = json!([]);
        p["memory"]["host"]["available"] = json!(2);
        assert!(restart_warning(&p).is_some());
        p["error"] = json!("gpu-mode unavailable");
        assert!(restart_warning(&p).is_none());
        p["error"] = V::Null;
        p["restart"] = V::Null;
        assert!(restart_warning(&p).is_none());
    }
    #[test]
    fn peer_usage_cannot_fix_a_main_card_shortage_or_a_hard_kv_floor() {
        let mut p = json!({"memory":{"verdict":"no","cards":[
            {"role":"main","visible":0,"device":0,"total":8,"free":4,"weights":6,"kv":{"bytes":3,"full":5}},
            {"role":"peer","visible":1,"device":1,"free":8,"total":8}]},
            "restart":{"unknown_vram":[0],"ram_reclaimed":false}});
        assert!(restart_warning(&p).is_none());
        p["memory"]["cards"][0]["kv"]["bytes"] = json!(1);
        assert!(restart_warning(&p).is_some());
        p["restart"]["unknown_vram"] = json!([1]);
        assert!(restart_warning(&p).is_none());
    }
    #[test]
    fn split_layers_may_move_when_another_gpu_releases_memory() {
        let mut p = json!({"memory":{"verdict":"no","cards":[
            {"role":"main","device":0,"total":12,"free":11,"weights":14},
            {"role":"split","device":1,"total":12,"free":4,"weights":6}]},
            "restart":{"unknown_vram":[1],"ram_reclaimed":true}});
        assert!(restart_warning(&p).is_some());
        p["memory"]["cards"][1]["weights"] = json!(10);
        assert!(restart_warning(&p).is_none());
        p["memory"]["cards"][1]["weights"] = json!(11);
        assert!(restart_warning(&p).is_none());
    }
    #[test]
    fn reads_context_and_card_names_from_the_engine() {
        let a = json!({"cards":[{"visible":3,"name":"NVIDIA GeForce RTX 5090"}],"memory":{"verdict":"ram","context":1048576}});
        assert_eq!(card_name(&a, &json!({"visible":3})), "RTX 5090");
        assert_eq!(verdict(&a), "Experts in RAM · 1M context");
        assert_eq!(context(131072.), "128K");
        assert_eq!(memory_size(1073741824.), "1.0 GB");
    }
}

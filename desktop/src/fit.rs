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
    pub(crate) inventory_ready: bool,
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
    pub(crate) fn stop_plans(&mut self) {
        if self.plans.pending {
            self.call("manager:abort", json!([self.plans.serial]), |_, _| {});
        }
        self.plans.serial += 1;
        self.plans.pending = false;
        self.plans.queue.clear();
    }
    pub(crate) fn plan_models(&mut self) {
        if self.bench.started.is_some()
            || self.modal.as_deref() == Some("model-settings")
            || self.page != Page::Models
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
        let Some(id) = self.plans.queue.pop_front() else {
            return;
        };
        let mut body = json!({"model":id,"background":true});
        if let Some(path) = self.local_pack(&id).and_then(|p| p["path"].as_str())
            && let Ok(cfg) = config(text(&self.config["text"]))
            && let Some(entry) = list(&cfg["models"]).iter().find(|e| e["model"] == path)
        {
            body["entry"] = entry.clone();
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
    fn reads_context_and_card_names_from_the_engine() {
        let a = json!({"cards":[{"visible":3,"name":"NVIDIA GeForce RTX 5090"}],"memory":{"verdict":"ram","context":1048576}});
        assert_eq!(card_name(&a, &json!({"visible":3})), "RTX 5090");
        assert_eq!(verdict(&a), "Experts in RAM · 1M context");
        assert_eq!(context(131072.), "128K");
        assert_eq!(memory_size(1073741824.), "1.0 GB");
    }
}

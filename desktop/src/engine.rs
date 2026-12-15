use crate::state::*;
use serde_json::{Value as V, json};

pub fn prompt_rate(r: &V) -> f64 {
    let ms = number(&r["prompt_ms"]);
    if ms > 0. { (number(&r["prompt_tokens"]) - number(&r["reused"])).max(0.) * 1000. / ms } else { 0. }
}
pub fn rates(f: &V) -> (f64, f64) {
    let live = &f["live"];
    let requests = list(&f["requests"]);
    let writing = number(&live["tok_s"]);
    let reading = number(&live["prefill_tok_s_mean"]);
    (
        if writing > 0. { writing } else { number(&f["requests"][0]["decode_tok_s"]) },
        if reading > 0. && live["state"] == "reading" {
            reading
        } else {
            requests
                .iter()
                .find(|r| number(&r["prompt_ms"]) > 0. && number(&r["prompt_tokens"]) - number(&r["reused"]) >= 512.)
                .map_or(0., prompt_rate)
        },
    )
}
pub fn series(f: &V, reading: bool) -> Vec<f64> {
    list(&f["requests"])
        .iter()
        .take(20)
        .rev()
        .map(|r| if reading { prompt_rate(r) } else { number(&r["decode_tok_s"]) })
        .filter(|v| *v > 0.)
        .collect()
}
pub fn tiers(f: &V) -> Option<[f64; 4]> {
    let e = &f["engine"];
    let r = &f["requests"][0];
    if f["experts_map"]["kind"] == "weights" {
        return None;
    }
    let resident = e["spill"] != true
        && number(&e["expert_total"]) > 0.
        && number(&e["expert_slots"]) >= number(&e["expert_total"]);
    let hit = if resident { 1. } else { r["hit_rate"].as_f64()? };
    let peer = number(&r["pcie_share"]);
    let disk = if e["spill"] == true { number(&r["ssd_share"]) } else { 0. };
    Some([hit * (1. - peer), peer, ((1. - hit) * (1. - peer) - disk).max(0.), disk])
}
pub fn version(tag: &str) -> Vec<u64> {
    tag.trim_start_matches('v').split(['.', '-']).map(|x| x.parse().unwrap_or_default()).collect()
}
pub fn download_fraction(job: &V) -> Option<f64> {
    let total = number(&job["total"]);
    (job["step"] == "download" && total > 0.).then(|| (number(&job["done"]) / total).clamp(0., 1.))
}
pub fn job_label(job: &V) -> String {
    if let Some(fraction) = download_fraction(job) {
        return format!("Downloading {}%", (100. * fraction).floor());
    }
    match text(&job["step"]) {
        "download" => "Downloading",
        "python" => "Setting up Python",
        "unpack" => "Unpacking",
        "check" if job["kind"] == "switch" => "Checking the configuration",
        "check" => "Checking the release",
        "stop" => "Stopping the engine",
        "swap" => "Switching versions",
        "start" => "Starting the engine",
        "health" => "Waiting for the engine",
        _ => "Working",
    }
    .into()
}
impl State {
    pub fn ask_engine(&mut self, op: &str) {
        if self.data("engine-busy") == true {
            return;
        }
        if matches!(op, "stop" | "sleep" | "unload") {
            self.cache
                .insert("engine-confirm".into(), json!({"op":op,"model":self.model(),"state":self.server["state"]}));
            self.modal = Some("engine-confirm".into());
        } else {
            self.server_op(op)
        }
    }
    pub fn confirm_engine(&mut self) {
        if self.modal.as_deref() != Some("engine-confirm") {
            return;
        }
        self.modal = None;
        let Some(target) = self.cache.remove("engine-confirm") else {
            return;
        };
        if target["state"] != self.server["state"] || target["model"] != self.model() {
            self.notice = "The engine changed. Check its current state before continuing.".into();
            return;
        }
        self.server_op(text(&target["op"]));
    }
    pub fn switching(&self) -> bool {
        self.engine["switching"] == true
            || self.data("switch-busy").is_string()
            || self.cache.iter().any(|(k, v)| k.starts_with("job/switch-") && v["state"] == "running")
    }
    pub fn switch_info(&self) -> String {
        let tag = text(self.data("switch-tag"));
        let fit = self.data("fit-version");
        if fit["kind"] == "unreadable" {
            let keys = list(&fit["keys"]).iter().map(text).collect::<Vec<_>>().join(", ");
            return format!(
                "{tag} cannot read {keys} in your config. Keep a copy without them for {tag}? Your config stays as it is."
            );
        }
        let mut notes = vec![];
        if fit["kind"] == "migrate" {
            notes.push(format!(
                "The migration tool moves your config from v{} to v{} and keeps the current file.",
                fit["from"], fit["to"]
            ));
        }
        if !list(&self.engine["installed"]).iter().any(|v| v["tag"] == tag) {
            if self.server["state"] != "running" && notes.is_empty() {
                return "Basalt will download it and switch back if startup fails.".into();
            }
            notes.push("The Manager will download this version.".into());
        }
        if self.server["state"] == "running" {
            notes.push("The engine will restart.".into());
        }
        notes.push("If startup fails, Basalt will switch back.".into());
        notes.join(" ")
    }
    pub fn previous_engine(&mut self) {
        if self.switching() || self.engine["previous"].as_str().is_none_or(str::is_empty) {
            return;
        }
        let tag = text(&self.engine["previous"]).to_owned();
        self.begin_switch(&tag);
        self.request("manager:request", json!(["POST", "/m/v1/engine/previous"]), |s, r| {
            s.cache.remove("switch-busy");
            if let Err(e) = r {
                s.error = e;
            }
            s.refresh_engine();
        });
    }
    fn begin_switch(&mut self, tag: &str) {
        self.cache.remove(&format!("job/switch-{tag}"));
        self.cache.remove(&format!("job/engine-{tag}"));
        self.cache.insert("switch-busy".into(), json!(tag));
    }
    pub fn confirm_switch(&mut self) {
        if self.modal.as_deref() != Some("switch") || self.switching() {
            return;
        }
        self.modal = None;
        let tag = text(self.data("switch-tag")).to_owned();
        if tag.is_empty() {
            return;
        }
        let copy = self.data("fit-version")["kind"] == "unreadable";
        self.begin_switch(&tag);
        self.request(
            "manager:request",
            json!(["POST","/m/v1/engine/switch",{"tag":tag,"config":if copy{"copy"}else{"ask"}}]),
            move |s, r| {
                s.cache.remove("switch-busy");
                match r {
                    Ok(v) => {
                        let key = format!("job/{}", text(&v["job"]));
                        s.cache.entry(key).or_insert_with(|| json!({"state":"running","step":"swap"}));
                        s.get("/m/v1/engine", |s, v| s.engine = v);
                    }
                    Err(e) => {
                        if !copy
                            && let Some((_, keys)) = e.split_once("cannot read these keys of your config: ")
                            && s.page == Page::Engine
                            && s.modal.is_none()
                        {
                            s.cache.insert(
                                "fit-version".into(),
                                json!({"kind":"unreadable","keys":keys.split(", ").collect::<Vec<_>>()}),
                            );
                            s.modal = Some("switch".into());
                        } else {
                            s.error = e;
                        }
                    }
                }
            },
        );
    }
    pub(crate) fn job_event(&mut self, v: &V) {
        let id = text(&v["id"]);
        self.cache.insert(format!("job/{id}"), v.clone());
        if let Some(tag) = id.strip_prefix("switch-")
            && matches!(text(&v["state"]), "done" | "failed")
        {
            // A failed switch may leave its nested download without a terminal event.
            self.cache.remove(&format!("job/engine-{tag}"));
            if v["state"] == "done" {
                // Switching a stopped engine changes the planner without a PID or live state event.
                self.invalidate_fit(false);
                if self.page == Page::Models {
                    self.refresh_models();
                }
            }
            if v["state"] == "failed" {
                self.error = text(&v["error"]).into();
            }
            self.get("/m/v1/engine", |s, v| s.engine = v);
            self.get("/m/v1/server", |s, v| s.server = v);
            if self.page == Page::Engine {
                self.fetch("/m/v1/engine/doctor");
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refresh_replaces_only_versions_and_preserves_the_last_good_list_on_failure() {
        let mut s = State::default();
        s.page = Page::Engine;
        let key = "/m/v1/engine/releases";
        s.load_versions(false);
        assert_eq!(s.outbox[0]["args"], json!(["GET", key]));
        s.receive(json!({"id":s.outbox[0]["id"],"reply":{"ok":true,"value":[{"tag":"v0.7.3"}]}}));
        s.load_versions(true);
        s.load_versions(true);
        assert_eq!(s.outbox.len(), 2);
        assert_eq!(s.outbox[1]["args"], json!(["GET", "/m/v1/engine/releases?refresh=true"]));
        assert_eq!(s.data(key)[0]["tag"], "v0.7.3");
        s.receive(json!({"id":s.outbox[1]["id"],"reply":{"ok":false,"error":"offline"}}));
        assert_eq!(s.data(key)[0]["tag"], "v0.7.3");
        assert!(s.error.contains("offline"));
        s.load_versions(true);
        s.receive(json!({"id":s.outbox[2]["id"],"reply":{"ok":true,"value":[{"tag":"v0.8.0"}]}}));
        assert_eq!(s.data(key)[0]["tag"], "v0.8.0");
        assert!(s.data("versions-loading").is_null());
        assert_eq!(s.notice, "Versions refreshed.");
    }

    #[test]
    fn switching_a_stopped_engine_discards_the_previous_builds_checks() {
        let mut s = State::default();
        s.page = Page::Models;
        s.plans.answers.insert("a".into(), json!({"memory":{"verdict":"fits"}}));
        s.job_event(&json!({"id":"switch-v1","state":"done"}));
        assert!(s.plans.answers.is_empty());
        assert!(s.outbox.iter().any(|q| q["args"][1] == "/m/v1/models"));
        assert!(!s.outbox.iter().any(|q| q["args"][1] == "/m/v1/models/fit"));
    }
    #[test]
    fn rates_ignore_cache_hits_and_short_prompts() {
        let mut f = json!({"requests":[{"prompt_tokens":1024,"reused":1000,"prompt_ms":10,"decode_tok_s":42},{"prompt_tokens":2048,"reused":1024,"prompt_ms":500,"decode_tok_s":40}]});
        assert_eq!(rates(&f), (42., 2048.));
        assert_eq!(series(&f, true), [2048., 2400.]);
        f["live"] = json!({"state":"reading","prefill_tok_s_mean":1000,"tok_s":12});
        assert_eq!(rates(&f), (12., 1000.));
    }
    #[test]
    fn tiers_separate_peer_ram_and_disk() {
        let f = json!({"engine":{"spill":true},"requests":[{"hit_rate":0.5,"pcie_share":0.25,"ssd_share":0.125}]});
        assert_eq!(tiers(&f), Some([0.375, 0.25, 0.25, 0.125]));
        assert!(tiers(&json!({"experts_map":{"kind":"weights"}})).is_none());
    }
    #[test]
    fn a_confirmation_cannot_unload_a_new_model() {
        let mut s = State::default();
        s.server = json!({"state":"running"});
        s.frame = json!({"engine":{"model":"first"}});
        s.ask_engine("unload");
        s.frame["engine"]["model"] = json!("other");
        s.confirm_engine();
        assert!(s.outbox.is_empty());
        s.ask_engine("sleep");
        s.confirm_engine();
        s.confirm_engine();
        assert_eq!(s.outbox.len(), 1);
        assert_eq!(s.outbox[0]["args"][2]["model"], "other");
    }
    #[test]
    fn returning_to_a_previous_version_requires_one_available_target_and_one_request() {
        let mut s = State::default();
        s.previous_engine();
        s.engine = json!({"previous":"v1.0","switching":true});
        s.previous_engine();
        assert!(s.outbox.is_empty());
        s.engine["switching"] = json!(false);
        s.previous_engine();
        s.previous_engine();
        assert_eq!(s.outbox.len(), 1);
        assert_eq!(s.outbox[0]["args"], json!(["POST", "/m/v1/engine/previous"]));
        s.receive(json!({"id":1,"reply":{"ok":false,"error":"Could not switch"}}));
        assert!(!s.switching());
        assert_eq!(s.error, "Could not switch");
        assert!(s.outbox.iter().skip(1).all(|q| q["args"][0] == "GET"));
    }
    #[test]
    fn switch_requires_a_second_choice_for_incompatible_keys() {
        let mut s = State::default();
        s.page = Page::Engine;
        s.switch_version("v1.10");
        s.confirm_switch();
        s.receive(
            json!({"id":1,"reply":{"ok":false,"error":"Basalt v1.10 cannot read these keys of your config: a, b"}}),
        );
        assert_eq!(s.modal.as_deref(), Some("switch"));
        assert!(s.switch_info().contains("a, b"));
        s.confirm_switch();
        assert_eq!(s.outbox[1]["args"][2]["config"], "copy");
        assert!(version("v1.10") > version("v1.9"));
    }
}

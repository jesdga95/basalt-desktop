use crate::state::*;
use serde_json::{Value as V, json};

/// A slot that takes a request or writes its reply.
pub fn slot_busy(slot: &V) -> bool {
    slot["is_processing"] == true || !matches!(text(&slot["state"]), "" | "idle")
}
pub fn prompt_rate(r: &V) -> f64 {
    let ms = number(&r["prompt_ms"]);
    if ms > 0. { (number(&r["prompt_tokens"]) - number(&r["reused"])).max(0.) * 1000. / ms } else { 0. }
}
// Completed requests belong in the summary. Only live counters belong on a time axis.
fn live_rates(live: &V) -> (Option<f64>, Option<f64>) {
    let write = live["tok_s"].as_f64();
    match text(&live["state"]) {
        "idle" | "asleep" | "unloaded" | "loading" | "starting" => (Some(0.), Some(0.)),
        "reading" => (write.or(Some(0.)), live["prefill_tok_s_mean"].as_f64()),
        "generating" | "writing" => (write, Some(0.)),
        _ => (write, None),
    }
}
pub fn rates(f: &V) -> (f64, f64) {
    let live = &f["live"];
    let requests = list(&f["requests"]);
    let (write, read) = live_rates(live);
    let writing = write.unwrap_or_default();
    let reading = read.unwrap_or_default();
    (
        if writing > 0. { writing } else { number(&f["requests"][0]["decode_tok_s"]) },
        if reading > 0. {
            reading
        } else {
            requests
                .iter()
                .find(|r| number(&r["prompt_ms"]) > 0. && number(&r["prompt_tokens"]) - number(&r["reused"]) >= 512.)
                .map_or(0., prompt_rate)
        },
    )
}
/// One sample per second per engine. Missing counters stay absent instead of
/// looking like drops to zero. Time continues to advance while the plot is paused.
#[derive(Default)]
pub struct History {
    model: String,
    samples: std::collections::VecDeque<(i64, [Option<f64>; 4])>,
    paused: Option<Vec<(i64, [Option<f64>; 4])>>,
}
impl History {
    pub fn record(&mut self, f: &V, now: i64) {
        let key = text(&f["engine"]["model"]);
        if key != self.model || self.samples.back().is_some_and(|(at, _)| *at > now) {
            *self = Self { model: key.into(), ..Default::default() };
        }
        let (write, read) = live_rates(&f["live"]);
        // Residency can appear after the first request. Keep GiB and percentages on separate axes.
        let residency = tiers(f).map(|t| t[0] * 100.);
        let vram = f["engine"]["gpu_weight_bytes"].as_f64().map(|v| v / 1073741824.);
        if self.samples.back().is_some_and(|(at, _)| *at == now) {
            self.samples.pop_back();
        }
        while self.samples.front().is_some_and(|(at, _)| *at < now - 900) {
            self.samples.pop_front();
        }
        self.samples.push_back((now, [write, read, residency, vram]));
    }
    pub fn paused(&self) -> bool {
        self.paused.is_some()
    }
    pub fn toggle(&mut self) {
        self.paused = if self.paused() { None } else { Some(self.samples.iter().copied().collect()) };
    }
    pub fn plot(&self, index: usize, seconds: i64) -> (i64, Vec<(i64, f64)>) {
        let data: Vec<_> = match &self.paused {
            Some(v) => v.iter().collect(),
            None => self.samples.iter().collect(),
        };
        let end = data.last().map_or(0, |p| p.0);
        (
            end,
            data.into_iter()
                .filter(|(t, _)| *t >= end - seconds)
                .filter_map(|(t, v)| Some((*t, (*v.get(index)?)?)))
                .collect(),
        )
    }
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
/// The experts of a mixture-of-experts model that its cards hold, (held, total): what the Engine page shows before any
/// lookup says where they were served from. None for a model without experts.
pub fn experts_held(f: &V) -> Option<(f64, f64)> {
    let e = &f["engine"];
    let total = number(&e["expert_total"]);
    if f["experts_map"]["kind"] == "weights" || total <= 0. {
        return None;
    }
    Some((number(&e["expert_slots"]).min(total), total))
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
/// The model a start brings up, by its config alias.
#[derive(Debug, PartialEq)]
pub enum StartWith {
    /// The model last chosen: the start asks for it by name.
    Chosen(String),
    /// The config's first entry: the engine loads it by itself.
    First(String),
}
impl State {
    /// The Start buttons: the engine starts with the model that was chosen, when one was.
    pub fn start_engine(&mut self) {
        self.ask_engine("start")
    }
    /// What a start brings up, so the start mark can name it: the chosen model, else the config's first entry unless
    /// `server.lazy` keeps the engine from loading it. None when the start loads nothing.
    pub fn start_with(&self) -> Option<StartWith> {
        if let Some(alias) = self.chosen_model() {
            return Some(StartWith::Chosen(alias.to_owned()));
        }
        let cfg = crate::entry::config(text(&self.config["text"])).ok()?;
        if cfg["server"]["lazy"] == true {
            return None;
        }
        list(&cfg["models"]).first().map(|m| StartWith::First(text(&m["alias"]).to_owned()))
    }
    pub fn ask_engine(&mut self, op: &str) {
        self.ask_engine_for(op, None)
    }
    pub fn ask_engine_for(&mut self, op: &str, id: Option<&str>) {
        if self.data("engine-busy") == true || self.switching() {
            return;
        }
        if let Some(id) = id
            && !self.model_action_available(op, id)
        {
            self.notice = "The model changed. Check its current state before continuing.".into();
            return;
        }
        if op == "start"
            && id.is_none()
            && self.data("want-model").is_null()
            && let Some(StartWith::Chosen(alias)) = self.start_with()
        {
            self.start_model(&alias, "");
            return;
        }
        if matches!(op, "stop" | "sleep" | "unload") {
            self.cache.insert(
                "engine-confirm".into(),
                json!({
                    "op":op,"model":self.model(),"target":id,"state":self.server["state"]
                }),
            );
            self.modal = Some("engine-confirm".into());
        } else {
            self.server_op_for(op, id)
        }
    }
    /// A reply is being made: a slot of the engine is busy, or a chat of this app is in the middle of its turn. The
    /// engine refuses to unload a model or put it to sleep while a request runs, and between two steps of a turn it is
    /// idle only until the next one, which would load the model again. A chat that waits for the user, or has only
    /// commands left running, does not count.
    pub fn answering(&self) -> bool {
        list(&self.frame["slots"]).iter().any(slot_busy) || self.live.values().any(|chat| chat.running && !chat.waiting)
    }
    /// The open confirmation asks for what the engine refuses while it answers: its button waits for the reply to end.
    pub fn confirm_held(&self) -> bool {
        matches!(text(&self.data("engine-confirm")["op"]), "sleep" | "unload" | "load") && self.answering()
    }
    /// The engine runs and holds none of its models: the last one was unloaded, or one did not load.
    pub fn nothing_loaded(&self) -> bool {
        let models = list(&self.frame["models"]);
        self.server["state"] == "running"
            && !models.is_empty()
            && self.loading_model().is_empty()
            && models.iter().all(|m| matches!(text(&m["status"]["value"]), "unloaded" | "failed"))
    }
    pub(crate) fn model_action_available(&self, op: &str, id: &str) -> bool {
        self.server["state"] == "running"
            && !id.is_empty()
            && list(&self.frame["models"]).iter().any(|m| {
                m["id"] == id
                    && match (op, text(&m["status"]["value"])) {
                        ("sleep", "loaded") => m["asleep"] != true,
                        ("wake", "loaded") => m["asleep"] == true,
                        ("unload", "loaded") | ("load", "unloaded" | "failed") => true,
                        _ => false,
                    }
            })
    }
    /// The engine confirmation was closed without its answer: nothing it asked about happens.
    pub fn cancel_engine(&mut self) {
        self.modal = None;
        match self.cache.remove("engine-confirm").as_ref().map(|asked| text(&asked["op"])) {
            Some("restart") => self.forget_wanted(),
            Some("settings") => {
                self.stop_plans();
                self.modal = Some("model-settings".into());
            }
            _ => {}
        }
    }
    pub fn confirm_engine(&mut self) {
        if self.modal.as_deref() != Some("engine-confirm") || self.confirm_held() {
            return;
        }
        self.modal = None;
        let Some(mut target) = self.cache.remove("engine-confirm") else {
            return;
        };
        // asked while a chat's model was still on its way: that model is what the switch now replaces
        if target["op"] == "load" && list(&target["loaded"]).is_empty() {
            target["loaded"] = json!(self.loaded_aliases());
        }
        let op = text(&target["op"]);
        let id = target["target"].as_str();
        let valid = match id {
            Some(id) if op == "load" => {
                self.model_action_available(op, id)
                    && self.data("engine-busy") != true
                    && target["loaded"] == json!(self.loaded_aliases())
            }
            Some(id) => self.model_action_available(op, id),
            None => matches!(op, "stop" | "restart" | "settings") || target["model"] == self.model(),
        };
        if self.switching() || target["state"] != self.server["state"] || !valid {
            self.notice = "The engine changed. Check its current state before continuing.".into();
            return;
        }
        if op == "load" {
            self.remember_previous(&target);
            self.start_model_now(text(&target["target"]), "");
        } else if op == "settings" {
            self.modal = Some("model-settings".into());
            self.save_model_then(crate::model_settings::Then::StartEdited);
        } else if op == "restart" {
            self.restart_for_model();
        } else {
            self.server_op_for(op, id);
        }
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
    fn a_check_nobody_asked_for_fails_quietly() {
        fn says(s: &mut State, refresh: bool, reason: &str) -> bool {
            s.error.clear();
            s.load_versions(refresh);
            let id = s.outbox.last().unwrap()["id"].clone();
            s.receive(json!({"id":id,"reply":{"ok":false,"error":reason}}));
            s.error.contains(reason)
        }
        let mut s = State::default();
        s.page = Page::Engine;
        let limit = format!("{} Try again in 14 minutes.", basalt_common::util::GITHUB_LIMIT);
        assert!(!says(&mut s, false, &limit));
        assert!(says(&mut s, true, &limit), "a pressed refresh always answers");
        assert!(says(&mut s, false, "offline"), "a real failure is said once");
        assert!(!says(&mut s, false, "offline") && !says(&mut s, false, &limit));
        assert!(says(&mut s, true, "offline"));
    }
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
    fn rates_ignore_cache_hits_and_short_prompts() {
        let mut f = json!({"requests":[{"prompt_tokens":1024,"reused":1000,"prompt_ms":10,"decode_tok_s":42},{"prompt_tokens":2048,"reused":1024,"prompt_ms":500,"decode_tok_s":40}]});
        assert_eq!(rates(&f), (42., 2048.));
        assert_eq!(prompt_rate(&f["requests"][0]), 2400.);
        f["live"] = json!({"state":"reading","prefill_tok_s_mean":1000,"tok_s":12});
        assert_eq!(rates(&f), (12., 1000.));
    }
    #[test]
    fn charts_record_idle_zeroes_without_replaying_finished_requests() {
        let mut history = History::default();
        let mut frame = json!({"requests":[{"decode_tok_s":434.8,"prompt_tokens":1024,"prompt_ms":500}]});
        for (t, live) in [
            json!({"state":"reading","tok_s":null,"prefill_tok_s_mean":2048}),
            json!({"state":"generating","tok_s":434.8,"prefill_tok_s_mean":2048}),
            json!({"state":"generating","tok_s":0}),
            json!({"state":"idle","tok_s":null,"prefill_tok_s_mean":null}),
            json!(null),
        ]
        .into_iter()
        .enumerate()
        {
            frame["live"] = live;
            history.record(&frame, t as i64);
            assert_eq!(rates(&frame), (434.8, 2048.));
        }
        assert_eq!(history.plot(0, 60).1, [(0, 0.), (1, 434.8), (2, 0.), (3, 0.)]);
        assert_eq!(history.plot(1, 60).1, [(0, 2048.), (1, 0.), (2, 0.), (3, 0.)]);
    }
    #[test]
    fn charts_bound_history_and_freeze_only_the_plot() {
        let mut history = History::default();
        let mut f = json!({"engine":{"model":"a"},"live":{"tok_s":9}});
        for t in 0..1000 {
            history.record(&f, t);
        }
        assert_eq!(history.samples.len(), 901);
        history.toggle();
        f["live"]["tok_s"] = json!(23);
        history.record(&f, 1000);
        assert_eq!(history.plot(0, 60).1.len(), 61);
        assert_eq!(history.plot(0, 60).1.last(), Some(&(999, 9.)));
        history.toggle();
        assert_eq!(history.plot(0, 60).1.last(), Some(&(1000, 23.)));
        f["engine"]["model"] = json!("b");
        history.record(&f, 1001);
        assert_eq!(history.plot(0, 900).1, vec![(1001, 23.)]);
    }
    #[test]
    fn tiers_separate_peer_ram_and_disk() {
        let f = json!({"engine":{"spill":true},"requests":[{"hit_rate":0.5,"pcie_share":0.25,"ssd_share":0.125}]});
        assert_eq!(tiers(&f), Some([0.375, 0.25, 0.25, 0.125]));
        assert!(tiers(&json!({"experts_map":{"kind":"weights"}})).is_none());
    }
    #[test]
    fn experts_that_do_not_all_fit_are_counted_before_the_first_lookup() {
        // Qwen4 on a 16 GB card, just loaded: no request, so no lookups say where the experts were served from
        let f = json!({"engine":{"expert_slots":6841,"expert_total":10240,"spill":null},"experts_map":{"kind":"experts"},
                       "requests":[]});
        assert_eq!(tiers(&f), None);
        assert_eq!(experts_held(&f), Some((6841., 10240.)));
        assert_eq!(
            experts_held(&json!({"engine":{"expert_slots":12000,"expert_total":10240}})),
            Some((10240., 10240.))
        );
        assert_eq!(experts_held(&json!({"engine":{"gpu_weight_bytes":1e9},"experts_map":{"kind":"weights"}})), None);
        assert_eq!(experts_held(&json!({"engine":{}})), None);
    }
    #[test]
    fn named_model_controls_do_not_follow_the_first_loaded_model() {
        for (op, status, asleep, route) in [
            ("sleep", "loaded", false, "/m/v1/server/sleep"),
            ("wake", "loaded", true, "/m/v1/server/wake"),
            ("unload", "loaded", false, "/v1/unload"),
            ("load", "unloaded", false, "/v1/load"),
        ] {
            let mut s = State::default();
            s.server = json!({"state":"running"});
            s.frame = json!({"models":[
                {"id":"first","status":{"value":"loaded"}},
                {"id":"other","status":{"value":status},"asleep":asleep}
            ]});
            s.ask_engine_for(op, Some("other"));
            if matches!(op, "sleep" | "unload") {
                assert!(s.outbox.is_empty());
                s.frame["models"][1]["id"] = json!("replacement");
                s.confirm_engine();
                assert!(s.outbox.is_empty());
                s.frame["models"][1]["id"] = json!("other");
                s.ask_engine_for(op, Some("other"));
                s.confirm_engine();
            }
            assert_eq!(s.outbox.len(), 1);
            assert_eq!(s.outbox[0]["args"], json!(["POST", route, {"model":"other"}]));
        }
    }
    /// The engine refuses to unload a model or put it to sleep while it answers. The confirmation waits for the reply
    /// to end in place of sending what would be refused, and Stop, which interrupts, does not wait.
    #[test]
    fn a_confirmation_waits_while_the_engine_answers() {
        for op in ["unload", "sleep"] {
            let mut s = State::default();
            s.server = json!({"state":"running"});
            s.frame = json!({"models":[{"id":"gemma","status":{"value":"loaded"}}],"slots":[{"state":"generating"}]});
            s.ask_engine_for(op, Some("gemma"));
            assert!(s.confirm_held());
            s.confirm_engine();
            assert!(s.outbox.is_empty());
            assert_eq!(s.modal.as_deref(), Some("engine-confirm"));
            s.frame["slots"] = json!([{"state":"idle"}]);
            assert!(!s.confirm_held());
            s.confirm_engine();
            assert_eq!(s.outbox.len(), 1);
        }
        // between two steps of a turn the engine is idle, and the turn is not over
        let mut s = State::default();
        s.server = json!({"state":"running"});
        s.frame = json!({"models":[{"id":"gemma","status":{"value":"loaded"}}],"slots":[{"state":"idle"}]});
        let chat = |running, waiting| crate::groups::Live { seq: 1, running, waiting };
        s.live.insert("chat".into(), chat(true, false));
        s.ask_engine_for("unload", Some("gemma"));
        assert!(s.confirm_held());
        for settled in [chat(true, true), chat(false, false)] {
            s.live.insert("chat".into(), settled);
            assert!(!s.confirm_held(), "{settled:?}");
        }
        let mut s = State::default();
        s.server = json!({"state":"running"});
        s.frame = json!({"engine":{"model":"gemma"},"slots":[{"is_processing":true}]});
        s.ask_engine("stop");
        assert!(!s.confirm_held());
        s.confirm_engine();
        assert_eq!(s.outbox.len(), 1);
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
    fn a_start_brings_up_the_model_it_names() {
        let models = r#"{"alias":"qwen4","model":"/m/Qwen4.basalt"},{"alias":"qwen3","model":"/m/Qwen3.basalt"}"#;
        let start = |server: &str, chosen: Option<&str>| {
            let mut s = State::default();
            s.server = json!({"state":"stopped"});
            s.config = json!({"text":format!(r#"{{{server}"models":[{models}]}}"#)});
            if let Some(alias) = chosen {
                s.choose_model(alias);
            }
            let named = s.start_with();
            s.ask_engine("start");
            (named, s.data("want-model").clone(), s.outbox[0]["args"].clone())
        };
        let plain = json!(["POST", "/m/v1/server/start"]);
        let only = json!(["POST", "/m/v1/server/start", {"lazy":true}]);
        // the chosen model is asked for by name, and the engine skips its first entry to load it
        assert_eq!(start("", Some("qwen3")), (Some(StartWith::Chosen("qwen3".into())), json!("qwen3"), only.clone()));
        assert_eq!(
            start(r#""server":{"lazy":true},"#, Some("qwen3")),
            (Some(StartWith::Chosen("qwen3".into())), json!("qwen3"), only)
        );
        // without a choice the engine loads its first entry by itself
        assert_eq!(start("", None), (Some(StartWith::First("qwen4".into())), V::Null, plain.clone()));
        assert_eq!(start("", Some("gone")), (Some(StartWith::First("qwen4".into())), V::Null, plain.clone()));
        // a lazy engine loads nothing by itself
        assert_eq!(start(r#""server":{"lazy":true},"#, None), (None, V::Null, plain));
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

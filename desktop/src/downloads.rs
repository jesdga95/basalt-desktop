use crate::state::*;
use basalt_common::packs;
use serde_json::{Value as V, json};
use std::collections::{BTreeMap, HashSet};

#[derive(Default)]
pub struct Transfers {
    pub active: BTreeMap<String, V>,
    pub starting: HashSet<String>,
    pub pausing: HashSet<String>,
    cancel_after_pause: HashSet<String>,
    removing: HashSet<String>,
    /// The downloads this app asked for, by file: one that finishes gets its config entry.
    ordered: HashSet<String>,
    /// Those that finished, until the next inventory lists their pack.
    finished: HashSet<String>,
    inventory: u64,
}
pub fn progress(v: &V) -> String {
    if v["state"] == "verifying" {
        return "Checking".into();
    }
    let total = number(&v["total"]);
    if total <= 0. {
        return "Starting download".into();
    }
    let percent = (100. * number(&v["done"]) / total).clamp(0., 100.).floor();
    let rate = number(&v["rate"]);
    if rate > 0. { format!("{percent:.0}% · {:.0} MB/s", rate / 1e6) } else { format!("{percent:.0}%") }
}
impl State {
    pub fn inventory(&mut self) {
        self.transfers.inventory += 1;
        let serial = self.transfers.inventory;
        self.request("manager:request", json!(["GET", "/m/v1/models"]), move |s, r| {
            if serial != s.transfers.inventory {
                return;
            }
            match r {
                Ok(v) => {
                    let ids = list(&v["downloading"]);
                    s.transfers.active.retain(|id, _| ids.iter().any(|v| v == id));
                    for id in ids.iter().filter_map(V::as_str) {
                        s.transfers
                            .active
                            .entry(id.into())
                            .or_insert_with(|| json!({"id":id,"file":id,"state":"running"}));
                    }
                    let changed = s.models["local"] != v["local"]
                        || s.models["catalog"] != v["catalog"]
                        || s.models["configured"] != v["configured"];
                    s.models = v;
                    if changed || !s.plans.inventory_ready {
                        if changed {
                            s.invalidate_fit(false);
                        }
                        s.plans.inventory_ready = true;
                        s.resume_fit();
                    }
                    s.configure_finished();
                }
                Err(e) => s.error = e,
            }
        });
    }
    /// Add the packs of the downloads that finished to the config, once each, as an import adds them.
    fn configure_finished(&mut self) {
        for file in std::mem::take(&mut self.transfers.finished) {
            let Some(pack) = list(&self.models["local"]).iter().find(|p| p["file"] == file.as_str()) else {
                continue;
            };
            let mut pack = pack.clone();
            let name = self.catalog(text(&pack["model"]))["name"].as_str().unwrap_or(&file).to_owned();
            pack["name"] = json!(name);
            self.request("manager:request", json!(["GET", "/m/v1/config"]), move |s, r| match r {
                Ok(cfg) => s.add_download(&cfg, &pack),
                Err(e) => s.error = e,
            });
        }
    }
    pub fn paused(&self, file: &str) -> bool {
        !self.transfers.active.contains_key(file) && list(&self.models["paused"]).iter().any(|p| p["file"] == file)
    }
    /// The downloads that are not finished: how many, and whether one of them runs. The rest are paused.
    pub fn unfinished(&self) -> (usize, bool) {
        let paused = list(&self.models["paused"]).iter().filter(|p| self.paused(text(&p["file"]))).count();
        (self.transfers.active.len() + paused, !self.transfers.active.is_empty())
    }
    /// The catalog model a pack file belongs to (`packs::model_of`).
    pub fn pack_model(&self, file: &str) -> Option<&V> {
        packs::model_of(file, &self.models["catalog"])
    }
    /// Download a version of model `id`: `file` names it (a paused download resumes), else the model's first version.
    pub fn get_pack(&mut self, id: String, file: Option<String>) {
        let resume = file.clone().filter(|f| self.paused(f));
        let wanted = file;
        let repo = text(&self.catalog(&id)["repo"]).to_owned();
        if repo.is_empty() || !self.transfers.starting.insert(id.clone()) {
            return;
        }
        let route = format!("/m/v1/models/files?repo={}", encode(&repo));
        self.request("manager:request", json!(["GET", route]), move |s, r| {
            let files = match r {
                Ok(v) => v,
                Err(e) => {
                    s.transfers.starting.remove(&id);
                    s.error = e;
                    return;
                }
            };
            let pack = match &wanted {
                Some(name) => {
                    let mut matches =
                        list(&files).iter().filter(|p| packs::local_name(text(&p["file"])) == Some(name.as_str()));
                    let first = matches.next();
                    if matches.next().is_some() {
                        s.transfers.starting.remove(&id);
                        s.error =
                            format!("Cannot download {name}. Its repository lists multiple packs with that name.");
                        return;
                    }
                    first
                }
                None => packs::versions(s.catalog(&id), list(&files), |f| text(&f["file"])).into_iter().next(),
            };
            let file = pack.map_or("", |p| text(&p["file"]));
            let Some(name) = packs::local_name(file) else {
                s.transfers.starting.remove(&id);
                s.error = if resume.is_some() {
                    "The paused pack is no longer listed in its repository.".into()
                } else if let Some(name) = &wanted {
                    format!("{name} is no longer listed in its repository.")
                } else {
                    format!("{id} has no pack to download yet.")
                };
                return;
            };
            if s.catalog(&id)["repo"] != repo
                || s.transfers.active.contains_key(name)
                || s.transfers.removing.contains(name)
                || (resume.is_some() && !s.paused(name))
            {
                s.transfers.starting.remove(&id);
                return;
            }
            let name = name.to_owned();
            s.transfers.ordered.insert(name.clone());
            s.request(
                "manager:request",
                json!(["POST","/m/v1/models/download",{"repo":repo,"file":file}]),
                move |s, r| {
                    s.transfers.starting.remove(&id);
                    match r {
                        Ok(_) => s.inventory(),
                        Err(e) => {
                            s.transfers.ordered.remove(&name);
                            s.error = e;
                        }
                    }
                },
            );
        });
    }
    pub fn pause_pack(&mut self, id: &str) {
        if !self.transfers.active.contains_key(id) || !self.transfers.pausing.insert(id.into()) {
            return;
        }
        let id = id.to_owned();
        self.request(
            "manager:request",
            json!(["DELETE", format!("/m/v1/models/download/{}", encode(&id))]),
            move |s, r| {
                if let Err(e) = r {
                    s.transfers.pausing.remove(&id);
                    s.transfers.cancel_after_pause.remove(&id);
                    s.error = e;
                    s.inventory();
                }
            },
        );
    }
    pub fn ask_cancel_pack(&mut self, file: &str) {
        if !self.paused(file) && !self.transfers.active.contains_key(file) {
            return;
        }
        self.cache.insert(
            "cancel-pack".into(),
            json!({"file":file,"active":self.transfers.active.contains_key(file),"dirs":self.models["dirs"]}),
        );
        self.modal = Some("cancel-pack".into());
    }
    pub fn cancel_pack(&mut self) {
        if self.modal.as_deref() != Some("cancel-pack") {
            return;
        }
        self.modal = None;
        let Some(target) = self.cache.remove("cancel-pack") else {
            return;
        };
        let file = text(&target["file"]);
        if target["dirs"] != self.models["dirs"] || target["active"] != self.transfers.active.contains_key(file) {
            self.notice = "The download changed. Check its current status before cancelling.".into();
            return;
        }
        if target["active"] == true {
            self.transfers.cancel_after_pause.insert(file.into());
            self.pause_pack(file);
        } else if self.paused(file) {
            self.remove_partial(file);
        }
    }
    fn remove_partial(&mut self, file: &str) {
        if !self.transfers.removing.insert(file.into()) {
            return;
        }
        let file = file.to_owned();
        self.request("manager:request", json!(["DELETE","/m/v1/models/partial",{"file":file}]), move |s, r| {
            s.transfers.removing.remove(&file);
            if let Err(e) = r {
                s.error = e;
            }
            s.inventory();
        });
    }
    pub(crate) fn transfer_event(&mut self, v: &V) {
        let id = text(&v["id"]);
        if id.is_empty() {
            return;
        }
        match text(&v["state"]) {
            "running" | "verifying" => {
                self.transfers.active.insert(id.into(), v.clone());
            }
            "done" | "failed" | "paused" => {
                self.transfers.active.remove(id);
                self.transfers.pausing.remove(id);
                let cancel = self.transfers.cancel_after_pause.remove(id);
                let ordered = self.transfers.ordered.remove(id);
                if v["state"] == "failed" {
                    self.error = text(&v["error"]).into();
                }
                if cancel && v["state"] == "paused" && v["file"] == id {
                    self.remove_partial(id);
                } else if ordered && v["state"] == "done" {
                    self.transfers.finished.insert(id.into());
                    self.inventory();
                } else if self.page == Page::Models {
                    self.inventory();
                }
            }
            _ => {}
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> State {
        let mut s = State::default();
        s.models = json!({"catalog":{"models":[{"id":"test","repo":"org/packs"}]},"paused":[{"file":"test-F8.basalt","done":30}]});
        s
    }
    #[test]
    fn nested_packs_use_local_names_and_send_the_full_remote_path() {
        for (resume, expected) in [(None, "v/test-NVFP4.basalt"), (Some("test-F8.basalt".into()), "v/test-F8.basalt")] {
            let mut s = sample();
            s.get_pack("test".into(), resume);
            s.receive(json!({"id":1,"reply":{"ok":true,"value":[
                {"file":"v/other-NVFP4.basalt"},{"file":"nvfp4/test-F16.basalt"},
                {"file":"v/test-F8.basalt"},{"file":"v/test-NVFP4.basalt"}
            ]}}));
            assert_eq!(s.outbox[1]["args"][2]["file"], expected);
        }
    }
    #[test]
    fn nested_pack_already_downloading_is_not_started_again() {
        let mut s = sample();
        s.get_pack("test".into(), None);
        s.transfer_event(&json!({"id":"test-F8.basalt","state":"running"}));
        s.receive(json!({"id":1,"reply":{"ok":true,"value":[{"file":"v/test-F8.basalt"}]}}));
        assert_eq!(s.outbox.len(), 1);
        assert!(s.transfers.starting.is_empty());
    }
    #[test]
    fn ambiguous_nested_resume_never_guesses_the_remote_path() {
        let mut s = sample();
        s.get_pack("test".into(), Some("test-F8.basalt".into()));
        s.receive(
            json!({"id":1,"reply":{"ok":true,"value":[{"file":"v/test-F8.basalt"},{"file":"w/test-F8.basalt"}]}}),
        );
        assert_eq!(s.outbox.len(), 1);
        assert!(s.error.contains("multiple"));
        assert!(s.transfers.starting.is_empty());
    }
    #[test]
    fn resume_never_substitutes_another_pack() {
        let mut s = sample();
        s.get_pack("test".into(), Some("test-F8.basalt".into()));
        s.get_pack("test".into(), Some("test-F8.basalt".into()));
        s.receive(json!({"id":1,"reply":{"ok":true,"value":[{"file":"test-NVFP4.basalt"},{"file":"test-F8.basalt"}]}}));
        assert_eq!(s.outbox.len(), 2);
        assert_eq!(s.outbox[1]["args"][2]["file"], "test-F8.basalt");
    }
    #[test]
    fn cancelling_waits_for_a_confirmed_pause_and_never_removes_a_finished_pack() {
        for state in ["paused", "done", "failed"] {
            let mut s = sample();
            let file = "test-F8.basalt";
            let event = |state| json!({"id":file,"file":file,"state":state});
            s.transfer_event(&event("running"));
            s.ask_cancel_pack(file);
            assert!(s.outbox.is_empty());
            s.cancel_pack();
            s.cancel_pack();
            assert_eq!(s.outbox.len(), 1);
            s.transfer_event(&event(state));
            if state == "paused" {
                assert_eq!(s.outbox[1]["args"], json!(["DELETE","/m/v1/models/partial",{"file":file}]));
            } else {
                assert_eq!(s.outbox.len(), 1);
            }
        }
    }
    #[test]
    fn queued_inventory_replies_and_stale_confirmations_are_ignored() {
        let mut s = sample();
        s.ask_cancel_pack("test-F8.basalt");
        s.inventory();
        s.inventory();
        s.receive(json!({"id":2,"reply":{"ok":true,"value":{"downloading":["test-F8.basalt"]}}}));
        s.receive(json!({"id":1,"reply":{"ok":true,"value":{}}}));
        s.cancel_pack();
        assert_eq!(s.outbox.len(), 2);
        assert_eq!(s.transfers.active.len(), 1);
    }
    #[test]
    fn a_download_stopped_with_the_app_still_counts() {
        let mut s = sample();
        assert_eq!(s.unfinished(), (1, false));
        s.transfers.active.insert("other.basalt".into(), json!({"state":"running"}));
        assert_eq!(s.unfinished(), (2, true));
        s.transfers.active.insert("test-F8.basalt".into(), json!({"state":"running"}));
        assert_eq!(s.unfinished(), (2, true), "a resumed one counts once");
    }
    const PACK: &str = "/m/test-F8.basalt";
    /// Answer the last request to `route`.
    fn answer(s: &mut State, route: &str, reply: V) {
        let id = s.outbox.iter().rev().find(|q| q["args"][1] == route).expect(route)["id"].clone();
        s.receive(json!({"id":id,"reply":reply}));
    }
    fn count(s: &State, method: &str, route: &str) -> usize {
        s.outbox.iter().filter(|q| q["args"][0] == method && q["args"][1] == route).count()
    }
    /// A download this app asked for, running, with the config as `cfg`.
    fn ordered(cfg: &str) -> State {
        let mut s = sample();
        s.models["catalog"]["models"][0]["name"] = json!("Test 8B");
        s.config = json!({"text":cfg});
        s.get_pack("test".into(), None);
        answer(&mut s, "/m/v1/models/files?repo=org%2Fpacks", json!({"ok":true,"value":[{"file":"test-F8.basalt"}]}));
        answer(&mut s, "/m/v1/models/download", json!({"ok":true,"value":"test-F8.basalt"}));
        s.transfer_event(&json!({"id":"test-F8.basalt","file":"test-F8.basalt","state":"running"}));
        s
    }
    /// The download ends, and the inventory lists its pack.
    fn finish(s: &mut State) {
        finish_with(s, json!([]));
    }
    /// The download ends, and the inventory lists its pack after the packs `here`.
    fn finish_with(s: &mut State, here: V) {
        s.transfer_event(&json!({"id":"test-F8.basalt","file":"test-F8.basalt","state":"done"}));
        let mut local = here;
        local.as_array_mut().unwrap().push(json!({"model":"test","file":"test-F8.basalt","path":PACK}));
        let models = json!({"catalog":s.models["catalog"],"local":local,"configured":{},"downloading":[]});
        answer(s, "/m/v1/models", json!({"ok":true,"value":models}));
    }
    #[test]
    fn a_finished_download_is_added_to_the_config_once_at_the_context_that_fits_and_nothing_starts() {
        let mut s = ordered(r#"{"engine":{"port":1},"models":[]}"#);
        s.page = Page::Chat;
        s.modal = Some("settings".into());
        finish(&mut s);
        let cfg = r#"{"engine":{"port":2},"models":[]}"#;
        answer(&mut s, "/m/v1/config", json!({"ok":true,"value":{"text":cfg,"revision":"r1"}}));
        assert_eq!(s.outbox.last().unwrap()["args"], json!(["POST","/m/v1/models/fit",{"model":"test","pack":PACK}]));
        assert_eq!(count(&s, "PUT", "/m/v1/config"), 0, "the plan comes first");
        let plan = json!({"memory":{"verdict":"fits","context":65536},"entry":{"gpu":"0","max-context":65536}});
        answer(&mut s, "/m/v1/models/fit", json!({"ok":true,"value":plan}));
        let put = s.outbox.iter().find(|q| q["args"][0] == "PUT").unwrap().clone();
        assert_eq!(put["args"][2]["revision"], "r1");
        assert_eq!(
            crate::entry::config(text(&put["args"][2]["text"])).unwrap(),
            json!({"engine":{"port":2},"models":[{"alias":"test","model":PACK,"gpu":"0","max-context":65536}]}),
            "the entry goes into the config as it was read"
        );
        s.receive(json!({"id":put["id"],"reply":{"ok":true,"value":{"revision":"r2"}}}));
        assert_eq!(s.notice, "Added Test 8B as test with 64K context.");
        // the same download reported done again, and the inventories that follow, add nothing more
        s.transfer_event(&json!({"id":"test-F8.basalt","file":"test-F8.basalt","state":"done"}));
        s.inventory();
        let models = s.models.clone();
        answer(&mut s, "/m/v1/models", json!({"ok":true,"value":models}));
        assert_eq!(count(&s, "PUT", "/m/v1/config"), 1);
        assert!(s.outbox.iter().all(|q| !text(&q["args"][1]).contains("/server/") && q["args"][1] != "/v1/load"));
        assert!(s.page == Page::Chat);
        assert_eq!(s.modal.as_deref(), Some("settings"));
    }
    #[test]
    fn another_version_of_a_configured_model_gets_an_entry_of_its_own_and_the_first_stays_as_written() {
        let first = r#"{"alias":"test","gpu":"1","kv":"int8","max-context":1048576,"model":"/m/test-NVFP4.basalt"}"#;
        let cfg = format!(r#"{{"models":[{first}]}}"#);
        let mut s = ordered(&cfg);
        finish_with(&mut s, json!([{"model":"test","file":"test-NVFP4.basalt","path":"/m/test-NVFP4.basalt"}]));
        answer(&mut s, "/m/v1/config", json!({"ok":true,"value":{"text":cfg}}));
        assert_eq!(s.outbox.last().unwrap()["args"][2], json!({"model":"test","pack":PACK}), "planned by its own file");
        let plan = json!({"memory":{"verdict":"ram","context":32768},"entry":{"max-context":32768}});
        answer(&mut s, "/m/v1/models/fit", json!({"ok":true,"value":plan}));
        let put = s.outbox.iter().find(|q| q["args"][0] == "PUT").unwrap();
        let models = crate::entry::config(text(&put["args"][2]["text"])).unwrap()["models"].clone();
        assert_eq!(models[0].to_string(), first);
        assert_eq!(models[1], json!({"alias":"test-2","model":PACK,"max-context":32768}));
    }
    #[test]
    fn a_finished_download_already_in_the_config_or_not_asked_for_here_is_left_alone() {
        let mut s = ordered(r#"{"models":[]}"#);
        finish(&mut s);
        let cfg = json!({"models":[{"alias":"mine","model":PACK}]}).to_string();
        answer(&mut s, "/m/v1/config", json!({"ok":true,"value":{"text":cfg}}));
        assert_eq!(count(&s, "POST", "/m/v1/models/fit"), 0);
        assert_eq!(count(&s, "PUT", "/m/v1/config"), 0);
        assert_eq!((s.notice.as_str(), s.error.as_str()), ("", ""));
        // added elsewhere while its plan ran
        let mut s = ordered(r#"{"models":[]}"#);
        finish(&mut s);
        answer(&mut s, "/m/v1/config", json!({"ok":true,"value":{"text":r#"{"models":[]}"#}}));
        s.config = json!({"text":json!({"models":[{"alias":"mine","model":PACK}]}).to_string()});
        answer(&mut s, "/m/v1/models/fit", json!({"ok":true,"value":{"memory":{"verdict":"fits","context":65536}}}));
        assert_eq!(count(&s, "PUT", "/m/v1/config"), 0);
        assert_eq!((s.notice.as_str(), s.error.as_str()), ("", ""));
        // a download the first setup started writes its own entry
        let mut s = sample();
        s.page = Page::Models;
        s.transfer_event(&json!({"id":"test-F8.basalt","file":"test-F8.basalt","state":"running"}));
        finish(&mut s);
        assert_eq!(count(&s, "GET", "/m/v1/config"), 0);
    }
    #[test]
    fn a_config_that_cannot_be_read_or_written_is_told_and_not_tried_again() {
        let mut s = ordered(r#"{"models":[]}"#);
        finish(&mut s);
        answer(&mut s, "/m/v1/config", json!({"ok":false,"error":"The Manager did not answer."}));
        assert_eq!(s.error, "The Manager did not answer.");
        let mut s = ordered(r#"{"models":[]}"#);
        finish(&mut s);
        answer(&mut s, "/m/v1/config", json!({"ok":true,"value":{"text":"{\"models\":7}"}}));
        assert_eq!(s.error, "The config needs a models array.");
        let mut s = ordered(r#"{"models":[]}"#);
        finish(&mut s);
        answer(&mut s, "/m/v1/config", json!({"ok":true,"value":{"text":r#"{"models":[]}"#}}));
        answer(&mut s, "/m/v1/models/fit", json!({"ok":false,"error":"timed out"}));
        answer(&mut s, "/m/v1/config", json!({"ok":false,"error":"The config has problems."}));
        assert_eq!(s.error, "The config has problems.");
        assert_eq!(count(&s, "PUT", "/m/v1/config"), 1);
        let sent = s.outbox.len();
        s.inventory();
        let models = s.models.clone();
        answer(&mut s, "/m/v1/models", json!({"ok":true,"value":models}));
        assert_eq!(s.outbox.len(), sent + 1, "only the inventory is asked for");
    }
    #[test]
    fn checking_does_not_show_as_finished() {
        assert_eq!(progress(&json!({"state":"verifying","total":100,"done":100})), "Checking");
        assert_eq!(progress(&json!({"state":"running","total":100,"done":51,"rate":2000000})), "51% · 2 MB/s");
    }
}

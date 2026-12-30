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
    pub(crate) fn files_route(&self, id: &str, repo: &str) -> String {
        let route = format!("/m/v1/models/files?repo={}", encode(repo));
        if self.catalog(id)["packSources"].is_object() { format!("{route}&model={}", encode(id)) } else { route }
    }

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
                }
                Err(e) => s.error = e,
            }
        });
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
        let sources = self.catalog(&id)["packSources"].clone();
        let route = match wanted.as_deref() {
            Some(name) => {
                let source = packs::source(self.catalog(&id), name, &repo);
                format!("/m/v1/models/files?repo={}", encode(source))
            }
            None => self.files_route(&id, &repo),
        };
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
                || s.catalog(&id)["packSources"] != sources
                || s.transfers.active.contains_key(name)
                || s.transfers.removing.contains(name)
                || (resume.is_some() && !s.paused(name))
            {
                s.transfers.starting.remove(&id);
                return;
            }
            let repo = packs::source(s.catalog(&id), file, &repo).to_owned();
            s.request(
                "manager:request",
                json!(["POST","/m/v1/models/download",{"repo":repo,"file":file}]),
                move |s, r| {
                    s.transfers.starting.remove(&id);
                    match r {
                        Ok(_) => s.inventory(),
                        Err(e) => s.error = e,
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
                if v["state"] == "failed" {
                    self.error = text(&v["error"]).into();
                }
                if cancel && v["state"] == "paused" && v["file"] == id {
                    self.remove_partial(id);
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
    fn a_resumed_version_downloads_from_its_own_repository() {
        let mut s = sample();
        s.models["catalog"]["models"][0]["packSources"] = json!({"test-F8.basalt":"other/weights"});
        s.get_pack("test".into(), Some("test-F8.basalt".into()));
        assert_eq!(s.outbox[0]["args"], json!(["GET", "/m/v1/models/files?repo=other%2Fweights"]));
        s.receive(json!({"id":1,"reply":{"ok":true,"value":[{"file":"v/test-F8.basalt"}]}}));
        assert_eq!(s.outbox[1]["args"][2], json!({"repo":"other/weights","file":"v/test-F8.basalt"}));
    }
    #[test]
    fn a_resume_reports_its_own_repository_error() {
        let mut s = sample();
        s.models["catalog"]["models"][0]["packSources"] = json!({"test-F8.basalt":"other/weights"});
        s.get_pack("test".into(), Some("test-F8.basalt".into()));
        s.receive(json!({"id":1,"reply":{"ok":false,"error":"repository busy"}}));
        assert_eq!(s.error, "repository busy");
        assert!(s.transfers.starting.is_empty());
        assert!(s.paused("test-F8.basalt"));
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
    #[test]
    fn checking_does_not_show_as_finished() {
        assert_eq!(progress(&json!({"state":"verifying","total":100,"done":100})), "Checking");
        assert_eq!(progress(&json!({"state":"running","total":100,"done":51,"rate":2000000})), "51% · 2 MB/s");
    }
}

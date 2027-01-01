//! A model's versions: the pack files its catalog entry lists (`packs`), one per quantization. The Models list opens
//! the version picker on a model with several. When it opens, each version is planned on the connected machine; the
//! shared pick (`packs::recommend`, the one the Manager's recommender and the first setup use) names the recommended
//! one. The chosen version downloads, or, when it is on the machine, becomes the version the model's config entry
//! loads.
use crate::state::*;
use basalt_common::packs;
use serde_json::{Value as V, json};
use std::collections::{HashMap, VecDeque};

pub const MODAL: &str = "versions";

#[derive(Default)]
pub struct Versions {
    /// The model the picker is open on.
    pub model: String,
    /// Its repository's listing (`GET /m/v1/models/files`), null while it loads.
    pub files: V,
    /// The version the picker has selected, by file name.
    pub chosen: String,
    /// Show the selected file's memory plan without interrupting the other measurements.
    pub details: bool,
    /// The person picked a row: the recommendation no longer moves the selection.
    touched: bool,
    /// Each version's plan, by file name, kept until the fit is invalidated.
    pub answers: HashMap<String, V>,
    queue: VecDeque<String>,
    serial: u64,
    pending: bool,
}

/// One version as the picker shows it.
pub struct Row<'a> {
    pub file: String,
    pub size: f64,
    /// The pack on the machine, when it is there.
    pub local: Option<&'a V>,
    /// The pack the engine runs.
    pub in_use: bool,
    pub downloading: bool,
    /// The engine's plan of it here, once it came.
    pub answer: Option<&'a V>,
}

/// What the picker's button does with the selected version.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Download it: its size in bytes.
    Download(f64),
    /// Make it the model's version.
    Use,
    InUse,
    Downloading,
    TooLarge,
    /// The models folder has less free space than it needs: its size in bytes.
    NeedsFree(f64),
    /// The listing has not come yet.
    Wait,
}

/// The quant part of a version's file name: what follows the part every version of the model shares.
fn suffix<'a>(file: &'a str, all: &[&str]) -> &'a str {
    let stem = file.strip_suffix(".basalt").unwrap_or(file);
    let shared = all
        .iter()
        .map(|o| o.strip_suffix(".basalt").unwrap_or(o))
        .fold(stem.len(), |n, o| stem.bytes().zip(o.bytes()).take(n).take_while(|(a, b)| a == b).count());
    // cut at the last dash of the shared part, so "UD-IQ1_S" and "UD-Q8_0" keep their "UD"
    let cut = stem[..shared].rfind('-').map_or(0, |i| i + 1);
    if all.len() < 2 || cut >= stem.len() { stem } else { &stem[cut..] }
}

/// A version's name and its exact format tag, both from its file name (`packs::format_tag`). A name with no format in it
/// shows what follows the part the model's versions share.
pub fn label(file: &str, all: &[&str]) -> (String, String) {
    let tag = packs::format_tag(file).unwrap_or_else(|| suffix(file, all));
    (packs::tag_name(tag), tag.to_owned())
}

impl State {
    /// How many versions catalog model `id` has.
    pub fn version_count(&self, id: &str) -> usize {
        packs::count(self.catalog(id))
    }
    /// The plain name of the version `file` of catalog model `id`.
    pub fn version_name(&self, id: &str, file: &str) -> String {
        let all = packs::names(self.catalog(id)).unwrap_or_default();
        label(file, &all).0
    }
    /// Open the version picker on catalog model `id`: read its repository's listing, then plan each version.
    pub fn open_versions(&mut self, id: &str) {
        let repo = text(&self.catalog(id)["repo"]).to_owned();
        if repo.is_empty() {
            return;
        }
        self.stop_versions();
        let here = self.local_pack(id).map(|p| text(&p["file"]).to_owned()).unwrap_or_default();
        let v = &mut self.versions;
        v.model = id.to_owned();
        v.files = V::Null;
        v.touched = false;
        v.chosen = here;
        self.error.clear();
        self.modal = Some(MODAL.into());
        let serial = self.versions.serial;
        let id = id.to_owned();
        let route = self.files_route(&id, &repo);
        self.request("manager:request", json!(["GET", route]), move |s, r| {
            if s.versions.serial != serial || s.versions.model != id {
                return;
            }
            match r {
                Ok(files) => {
                    s.versions.files = files;
                    if s.versions.chosen.is_empty() {
                        s.versions.chosen = s.first_version();
                    }
                    s.settle_versions();
                    s.plan_versions();
                }
                Err(e) => s.error = e,
            }
        });
    }
    /// The version the picker selects before any plan: the first setup's (the recommender's pick), else the smallest.
    fn first_version(&self) -> String {
        let id = &self.versions.model;
        let rows = self.version_rows();
        let setup = list(&self.setup.choices["setups"]).iter().find(|s| s["model"] == *id).map(|s| text(&s["file"]));
        let list: Vec<packs::Version> =
            rows.iter().map(|r| packs::Version { file: &r.file, size: r.size as u64, fit: None }).collect();
        setup
            .filter(|f| rows.iter().any(|r| r.file == *f))
            .map(str::to_owned)
            .or_else(|| packs::smallest(&list).map(|i| rows[i].file.clone()))
            .unwrap_or_default()
    }
    /// The open picker's versions, in the catalog's order.
    pub fn version_rows(&self) -> Vec<Row<'_>> {
        let id = &self.versions.model;
        let running = self.running_pack();
        packs::versions(self.catalog(id), list(&self.versions.files), |f| text(&f["file"]))
            .into_iter()
            .filter_map(|f| {
                let file = packs::local_name(text(&f["file"]))?.to_owned();
                let local =
                    list(&self.models["local"]).iter().find(|p| p["model"] == *id && p["file"] == file.as_str());
                Some(Row {
                    in_use: local.is_some_and(|p| running.as_deref().is_some_and(|r| p["path"] == r)),
                    downloading: self.transfers.active.contains_key(&file),
                    answer: self.versions.answers.get(&file),
                    size: number(&f["size"]),
                    local,
                    file,
                })
            })
            .collect()
    }
    /// The recommended version: the one the Manager's setup of the model is of, which each plan names, so the picker and
    /// the first setup never differ. For a model with no setup here it is the shared pick, once every version has its plan.
    pub fn recommended_version(&self) -> Option<String> {
        let rows = self.version_rows();
        let named = rows.iter().find_map(|r| r.answer?["recommended"].as_str());
        if let Some(r) = named.and_then(|f| rows.iter().find(|r| r.file == f)) {
            return Some(r.file.clone());
        }
        if rows.is_empty() || rows.iter().any(|r| r.answer.is_none()) {
            return None;
        }
        let list: Vec<packs::Version> = rows
            .iter()
            .map(|r| packs::Version { file: &r.file, size: r.size as u64, fit: r.answer.and_then(packs::fit) })
            .collect();
        packs::recommend(&list).map(|i| rows[i].file.clone())
    }
    /// Until the person picks a row, a model with no version here selects the recommended one when it is known.
    fn settle_versions(&mut self) {
        let id = self.versions.model.clone();
        if self.versions.touched || self.local_pack(&id).is_some() {
            return;
        }
        if let Some(file) = self.recommended_version() {
            self.versions.chosen = file;
        }
    }
    pub fn choose_version(&mut self, file: &str) {
        self.versions.chosen = file.to_owned();
        self.versions.touched = true;
    }
    pub fn show_version_fit(&mut self) {
        self.versions.touched = true;
        self.versions.details = true;
    }
    /// Plan each version that has no plan yet, one at a time, behind the plans a dialog waits for.
    fn plan_versions(&mut self) {
        let have = &self.versions.answers;
        let todo: VecDeque<String> =
            self.version_rows().into_iter().map(|r| r.file).filter(|f| !have.contains_key(f)).collect();
        self.versions.queue = todo;
        self.next_version_plan();
    }
    fn next_version_plan(&mut self) {
        if self.versions.pending || self.modal.as_deref() != Some(MODAL) {
            return;
        }
        let Some(file) = self.versions.queue.pop_front() else { return };
        self.versions.pending = true;
        let (serial, id) = (self.versions.serial, self.versions.model.clone());
        let body = json!({"model": id, "file": file, "background": true});
        self.request("manager:request", json!(["POST", "/m/v1/models/fit", body]), move |s, r| {
            if s.versions.serial != serial {
                return;
            }
            s.versions.pending = false;
            s.versions.answers.insert(file, r.unwrap_or_else(|e| json!({"error": e})));
            s.settle_versions();
            s.next_version_plan();
        });
    }
    /// A version's plan runs: the engine holds memory for itself until it answers.
    pub(crate) fn measuring_version(&self) -> bool {
        self.versions.pending
    }
    /// Stop planning versions: a reply that comes after is dropped.
    pub fn stop_versions(&mut self) {
        self.versions.details = false;
        self.versions.serial += 1;
        self.versions.pending = false;
        self.versions.queue.clear();
    }
    /// The plans are no longer of this machine as it is: plan the open picker's versions again.
    pub(crate) fn invalidate_versions(&mut self) {
        self.versions.answers.clear();
        self.stop_versions();
        if self.modal.as_deref() == Some(MODAL) && self.versions.files.is_array() {
            self.plan_versions();
        }
    }
    /// What the button does with the selected version; `free` is the models folder's free space in bytes, when known.
    pub fn version_action(&self, free: Option<f64>) -> Action {
        let rows = self.version_rows();
        let Some(r) = rows.iter().find(|r| r.file == self.versions.chosen) else { return Action::Wait };
        if r.downloading {
            Action::Downloading
        } else if r.in_use {
            Action::InUse
        } else if r.local.is_some() {
            Action::Use
        } else if r.answer.is_some_and(|a| crate::fit::rejected(a) && packs::in_use(a).is_none()) {
            Action::TooLarge
        } else if free.is_some_and(|f| f < r.size) {
            Action::NeedsFree(r.size)
        } else {
            Action::Download(r.size)
        }
    }
    /// Do what the button says: download the selected version, or make it the model's.
    pub fn act_on_version(&mut self, free: Option<f64>) {
        let id = self.versions.model.clone();
        let file = self.versions.chosen.clone();
        match self.version_action(free) {
            Action::Download(_) => {
                self.close_versions();
                self.get_pack(id, Some(file));
            }
            Action::Use => {
                let pack = self.version_rows().into_iter().find(|r| r.file == file).and_then(|r| r.local.cloned());
                self.close_versions();
                if let Some(pack) = pack {
                    self.use_version(&pack);
                }
            }
            _ => {}
        }
    }
    pub fn close_versions(&mut self) {
        self.stop_versions();
        if self.modal.as_deref() == Some(MODAL) {
            self.modal = None;
        }
    }
    /// Make the pack the version its model runs: the config entry that loads another version of the same model points
    /// at this pack instead, and keeps every setting. The entry is planned with the pack first; only when it does not
    /// start is its context lowered, to what fits, and the notice says so. With no such entry, the pack is added as a
    /// model of its own.
    pub fn use_version(&mut self, pack: &V) {
        let path = text(&pack["path"]).to_owned();
        if self.plans.adding.contains(&path) {
            return;
        }
        // A previous edit may have saved the new path while the engine still knows only the old one.
        if self.server["state"] == "running"
            && let Some(alias) = self.alias_for_pack(&path)
            && let Some(launched) = self.server["launched_packs"][alias.to_ascii_lowercase()].as_str()
            && launched != path
        {
            self.ask_version_restart(pack, &V::Null);
            return;
        }
        let Some(mut entry) = self.sibling_entry(pack) else { return self.use_pack(pack) };
        let revision = self.config["revision"].clone();
        entry["model"] = json!(path);
        let body = json!({"model":pack["model"],"pack":path,"entry":entry});
        self.plans.adding.insert(path.clone());
        let pack = pack.clone();
        self.request("manager:request", json!(["POST", "/m/v1/models/fit", body]), move |s, r| {
            s.plans.adding.remove(&path);
            if s.config["revision"] != revision || s.sibling_entry(&pack).is_none() {
                s.notice = "The settings changed. Select the version again.".into();
                return;
            }
            let plan = r.unwrap_or_default();
            if s.server["state"] == "running" {
                s.ask_version_restart(&pack, &plan);
            } else {
                s.replace_version(&pack, &plan);
            }
        });
    }
    fn version_model_name(&self, pack: &V) -> String {
        let id = text(&pack["model"]);
        [text(&self.catalog(id)["name"]), text(&pack["name"]), id]
            .into_iter()
            .map(str::trim)
            .find(|name| !name.is_empty())
            .unwrap_or_else(|| text(&pack["file"]))
            .to_owned()
    }
    /// The engine resolves each alias at startup. Loading it again would use the old file.
    fn ask_version_restart(&mut self, pack: &V, plan: &V) {
        let version = self.version_name(text(&pack["model"]), text(&pack["file"]));
        let name = format!("{} · {version}", self.version_model_name(pack));
        let request = json!({"op":"restart","name":name,"model":self.model(),"state":self.server["state"],
            "pid":self.server["pid"],"revision":self.config["revision"],"version":pack,"plan":plan});
        self.cache.insert("engine-confirm".into(), request);
        self.modal = Some("engine-confirm".into());
    }
    /// Point the entry, as it is in the config by now, at the pack. `plan` is of the entry with the pack.
    pub(crate) fn replace_version(&mut self, pack: &V, plan: &V) {
        if self.server["state"] == "running"
            && let Some(alias) = self.alias_for_pack(text(&pack["path"]))
        {
            self.want_model(&alias);
            self.restart_for_model();
            return;
        }
        let Some(entry) = self.sibling_entry(pack) else {
            self.notice = "The settings changed. Select the version again.".into();
            return;
        };
        let alias = text(&entry["alias"]).to_owned();
        let name = self.version_model_name(pack);
        let mut change = json!({"alias": alias, "model": pack["path"]});
        let mut notice = String::new();
        let had = entry["max-context"].as_u64().unwrap_or(crate::fit::DEFAULT_CONTEXT);
        if crate::fit::rejected(plan) {
            let memory = &plan["memory"];
            let limit = self.catalog(text(&pack["model"]))["maxContext"].as_u64().unwrap_or(u64::MAX);
            let fits = basalt_common::context::fitting(memory, text(&memory["kv"]), limit);
            if (1..had).contains(&fits) {
                change["max-context"] = json!(fits);
                let words = |n: u64| crate::fit::context(n as f64);
                notice = format!(
                    "{name}: context lowered from {} to {}, the most this version fits here.",
                    words(had),
                    words(fits)
                );
            }
        }
        let draft = match crate::entry::apply_entry(text(&self.config["text"]), &change) {
            Ok(d) => d,
            Err(e) => {
                self.error = e;
                return;
            }
        };
        let change = std::rc::Rc::new(change);
        let make: crate::server::settings_config::Remake = {
            let change = change.clone();
            std::rc::Rc::new(move |_: &State, source: &str| crate::entry::apply_entry(source, &change))
        };
        let revision = self.config["revision"].clone();
        let server = self.server["pid"].clone();
        let restart = self.server["state"] == "running";
        self.put_change(revision, draft, make, move |s, draft, reply| {
            s.config_written(draft, reply);
            s.refresh_config();
            s.inventory();
            if !notice.is_empty() {
                s.notice = notice;
            }
            if restart
                && s.server["state"] == "running"
                && s.server["pid"] == server
                && !s.switching()
                && s.data("engine-busy") != true
            {
                s.want_model(&alias);
                s.restart_for_model();
            } else if !restart && s.server["state"] != "running" {
                s.start_model(&alias, &name);
            } else {
                s.notice = "Version saved. The engine changed. Restart it to use the new file.".into();
            }
        });
    }
    /// The entry that loads another version of the pack's model; None too when an entry loads the pack itself.
    fn sibling_entry(&self, pack: &V) -> Option<V> {
        if self.alias_for_pack(text(&pack["path"])).is_some() {
            return None;
        }
        let cfg = crate::entry::config(text(&self.config["text"])).ok()?;
        let here = list(&self.models["local"]);
        let sibling = |e: &&V| {
            self.inventory_path(e).is_some_and(|at| here.iter().any(|p| p["model"] == pack["model"] && p["path"] == at))
        };
        list(&cfg["models"]).iter().find(sibling).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FN: [&str; 3] =
        ["Qwen3.8-FN-UD-IQ1_S.basalt", "Qwen3.8-FN-UD-IQ2_XS.basalt", "Qwen3.8-FN-NVFP4-DQ6_K.basalt"];

    fn plan(verdict: &str, off: u64) -> V {
        json!({"error":"","memory":{"verdict":verdict,"experts":{"total":100,"bytes":100},
            "host":{"experts":off,"expert_bytes":off,"total":off,"available":1000},"cards":[{"role":"main"}]}})
    }

    fn sample() -> State {
        let mut s = State::default();
        s.page = Page::Models;
        s.models = json!({"catalog":{"models":[
            {"id":"Qwen3.8-Flash-Next","name":"Qwen3.8 Flash-Next","repo":"o/fn","packs":FN},
            {"id":"Gemma-4-12B","repo":"o/g"}
        ]},"local":[]});
        s
    }

    /// Open the picker on Flash-Next and answer its listing.
    fn opened(s: &mut State) {
        s.open_versions("Qwen3.8-Flash-Next");
        let id = s.outbox.last().unwrap()["id"].clone();
        s.receive(json!({"id":id,"reply":{"ok":true,"value":[
            {"file":FN[2],"size":131_000_000_000u64},{"file":FN[0],"size":70_000_000_000u64},
            {"file":FN[1],"size":80_000_000_000u64},{"file":"README.md","size":1}
        ]}}));
    }

    fn fit_asks(s: &State) -> Vec<V> {
        s.outbox.iter().filter(|q| q["args"][1] == "/m/v1/models/fit").map(|q| q["args"][2].clone()).collect()
    }

    fn answer(s: &mut State, v: V) {
        let id = s.outbox.iter().rev().find(|q| q["args"][1] == "/m/v1/models/fit").unwrap()["id"].clone();
        s.receive(json!({"id":id,"reply":{"ok":true,"value":v}}));
    }

    #[test]
    fn names_come_from_the_quant_after_the_models_shared_part() {
        let is = |file: &str, all: &[&str], name: &str, tag: &str| {
            assert_eq!(label(file, all), (name.to_owned(), tag.to_owned()))
        };
        is(FN[0], &FN, "1-bit", "UD-IQ1_S");
        is(FN[2], &FN, "NVIDIA 4-bit", "NVFP4-DQ6_K");
        is("M-custom.basalt", &["M-custom.basalt", "M-Q8_0.basalt"], "custom", "custom");
    }

    #[test]
    fn opening_plans_each_version_once_and_recommends_with_the_shared_pick() {
        let mut s = sample();
        opened(&mut s);
        assert_eq!(s.modal.as_deref(), Some(MODAL));
        let files: Vec<String> = s.version_rows().into_iter().map(|r| r.file).collect();
        assert_eq!(files, FN, "the catalog's order, the listing's other files left out");
        assert_eq!(s.versions.chosen, FN[0], "the smallest before any plan");
        // one plan at a time, each for its own file
        assert_eq!(fit_asks(&s), [json!({"model":"Qwen3.8-Flash-Next","file":FN[0],"background":true})]);
        answer(&mut s, plan("ram", 40));
        answer(&mut s, plan("ram", 49));
        assert_eq!(s.recommended_version(), None, "not before every version has its plan");
        answer(&mut s, plan("no", 0));
        assert_eq!(fit_asks(&s).len(), 3);
        assert_eq!(s.recommended_version().as_deref(), Some(FN[1]), "the largest that stays in RAM");
        assert_eq!(s.version_action(Some(1e12)), Action::Download(80e9));
        s.choose_version(FN[2]);
        assert_eq!(s.version_action(Some(1e12)), Action::TooLarge);
        // one that only misses because of other programs on the card can be downloaded
        let gib = |n: u64| n << 30;
        let card = json!({"used":gib(6),"reserve":0,"free":gib(4),"total":gib(32)});
        s.versions.answers.get_mut(FN[2]).unwrap()["memory"]["cards"] = json!([card]);
        assert_eq!(s.version_action(Some(1e12)), Action::Download(131e9));
        s.choose_version(FN[1]);
        assert_eq!(s.version_action(Some(50e9)), Action::NeedsFree(80e9));
        // reopening plans nothing again
        s.close_versions();
        opened(&mut s);
        assert_eq!(fit_asks(&s).len(), 3);
    }

    #[test]
    fn the_chosen_version_downloads_by_its_file() {
        let mut s = sample();
        opened(&mut s);
        s.choose_version(FN[1]);
        s.act_on_version(None);
        assert!(s.modal.is_none());
        // the listing again, then the download of that file
        let id = s.outbox.last().unwrap()["id"].clone();
        s.receive(json!({"id":id,"reply":{"ok":true,"value":[{"file":FN[0]},{"file":format!("sub/{}", FN[1])}]}}));
        assert_eq!(
            s.outbox.last().unwrap()["args"],
            json!(["POST","/m/v1/models/download",{"repo":"o/fn","file":format!("sub/{}", FN[1])}])
        );
    }

    /// Two versions here, the first in the config with settings made by hand.
    fn installed() -> State {
        let mut s = sample();
        let pack = |f: &str| json!({"model":"Qwen3.8-Flash-Next","file":f,"path":format!("/m/{f}"),"name":"Qwen3.8 Flash-Next"});
        s.models["local"] = json!([pack(FN[1]), pack(FN[2])]);
        s.models["configured"] = json!({});
        s.config = json!({"text":json!({"models":[by_hand(FN[1], 1048576)]}).to_string()});
        opened(&mut s);
        s
    }
    fn by_hand(file: &str, context: u64) -> V {
        json!({"alias":"qwen3","model":format!("/m/{file}"),"kv":"int8","gpu":"0,1","gpu-mode":"peer",
            "vram-reserve-mib":900,"max-context":context,"vision":"off"})
    }
    fn puts(s: &State) -> Vec<V> {
        let put = s.outbox.iter().filter(|q| q["args"][0] == "PUT");
        put.map(|q| crate::entry::config(text(&q["args"][2]["text"])).unwrap()["models"].clone()).collect()
    }
    fn write_ok(s: &mut State) {
        let id = s.outbox.iter().rev().find(|q| q["args"][0] == "PUT").unwrap()["id"].clone();
        s.receive(json!({"id":id,"reply":{"ok":true,"value":{}}}));
    }

    #[test]
    fn replacing_the_pack_of_a_running_alias_requires_a_confirmed_restart() {
        for status in ["loaded", "unloaded"] {
            let mut s = installed();
            s.server = json!({"state":"running","pid":1,"launched_packs":{"qwen3":format!("/m/{}",FN[1])}});
            s.frame = json!({"models":[{"id":"qwen3","status":{"value":status}}]});
            s.choose_version(FN[2]);
            s.act_on_version(None);
            answer(&mut s, plan("fits", 0));
            assert_eq!(s.data("engine-confirm")["op"], "restart");
            assert!(puts(&s).is_empty());
            s.drive_model();
            assert!(s.data("want-model").is_null());
            s.confirm_engine();
            assert_eq!(puts(&s), [json!([by_hand(FN[2], 1048576)])]);
            write_ok(&mut s);
            assert_eq!(s.outbox.last().unwrap()["args"], json!(["POST", "/m/v1/server/stop"]));
            assert_eq!(s.data("want-model"), "qwen3");
            assert!(!s.outbox.iter().any(|q| q["args"][1] == "/v1/load"));
            let id = s.outbox.last().unwrap()["id"].clone();
            s.receive(json!({"id":id,"reply":{"ok":true,"value":{"state":"stopped"}}}));
            assert!(s.outbox.iter().any(|q| q["args"][1] == "/m/v1/server/start"));
        }
    }

    #[test]
    fn the_version_restart_names_the_catalog_model_even_without_a_pack_name() {
        for name in [V::Null, json!(""), json!("  ")] {
            let mut s = installed();
            s.server = json!({"state":"running","pid":1});
            s.models["local"][1]["name"] = name;
            s.choose_version(FN[2]);
            s.act_on_version(None);
            answer(&mut s, plan("fits", 0));
            assert_eq!(s.data("engine-confirm")["name"], "Qwen3.8 Flash-Next · NVIDIA 4-bit");
        }
    }

    #[test]
    fn a_saved_version_that_differs_from_the_launched_file_restarts_without_rewriting() {
        let mut s = installed();
        s.server = json!({"state":"running","pid":1,"launched_packs":{"qwen3":format!("/m/{}",FN[2])}});
        s.frame = json!({"models":[{"id":"qwen3","status":{"value":"loaded"}}]});
        s.choose_version(FN[1]);
        s.act_on_version(None);
        assert_eq!(s.data("engine-confirm")["op"], "restart");
        assert!(s.data("want-model").is_null());
        s.confirm_engine();
        assert!(puts(&s).is_empty());
        assert_eq!(s.outbox.last().unwrap()["args"], json!(["POST", "/m/v1/server/stop"]));
        assert_eq!(s.data("want-model"), "qwen3");
    }

    #[test]
    fn changed_settings_invalidate_the_version_plan() {
        let mut s = installed();
        s.choose_version(FN[2]);
        s.act_on_version(None);
        s.config["revision"] = json!("changed");
        answer(&mut s, plan("fits", 0));
        assert!(puts(&s).is_empty());
        assert!(s.notice.contains("settings changed"));
    }

    #[test]
    fn a_changed_server_invalidates_the_version_restart() {
        let mut s = installed();
        s.server = json!({"state":"running","pid":1});
        s.choose_version(FN[2]);
        s.act_on_version(None);
        answer(&mut s, plan("fits", 0));
        s.server["pid"] = json!(2);
        s.confirm_engine();
        assert!(puts(&s).is_empty());
        assert!(s.data("want-model").is_null());
    }

    #[test]
    fn a_new_engine_is_not_stopped_when_the_version_write_finishes() {
        let mut s = installed();
        s.server = json!({"state":"running","pid":1});
        s.choose_version(FN[2]);
        s.act_on_version(None);
        answer(&mut s, plan("fits", 0));
        s.confirm_engine();
        s.server["pid"] = json!(2);
        write_ok(&mut s);
        assert!(s.notice.contains("Restart"));
        assert!(!s.outbox.iter().any(|q| q["args"][1] == "/m/v1/server/stop" || q["args"][1] == "/v1/load"));
        assert!(s.data("want-model").is_null());
    }

    #[test]
    fn switching_versions_changes_only_the_model_path() {
        let mut s = installed();
        assert_eq!(s.versions.chosen, FN[1], "the version here is selected");
        let rows = s.version_rows();
        assert!(rows[1].local.is_some() && rows[2].local.is_some() && rows[0].local.is_none());
        s.choose_version(FN[2]);
        assert_eq!(s.version_action(None), Action::Use);
        s.act_on_version(None);
        // the entry is planned with the chosen pack and every setting it has
        let asked =
            json!({"model":"Qwen3.8-Flash-Next","pack":format!("/m/{}", FN[2]),"entry":by_hand(FN[2], 1048576)});
        assert_eq!(fit_asks(&s).last(), Some(&asked));
        assert!(puts(&s).is_empty());
        // it starts, though a shorter context would keep more on the cards: nothing else changes
        answer(
            &mut s,
            json!({"memory":{"verdict":"ram","kv":"int8","context":1048576,
            "largest_context":{"int8":{"starts":1048576,"fits":65536}}}}),
        );
        assert_eq!(puts(&s), [json!([by_hand(FN[2], 1048576)])]);
        write_ok(&mut s);
        assert_eq!(s.notice, "");
        // no plan at all: the switch goes on with the settings as they are
        let mut s = installed();
        s.choose_version(FN[2]);
        s.act_on_version(None);
        let id = s.outbox.last().unwrap()["id"].clone();
        s.receive(json!({"id":id,"reply":{"ok":false,"error":"timed out"}}));
        assert_eq!(puts(&s), [json!([by_hand(FN[2], 1048576)])]);
    }

    #[test]
    fn a_switch_that_would_not_start_lowers_only_the_context_and_says_so() {
        let refused = |starts: u64| {
            json!({"memory":{"verdict":"no","kv":"int8","context":1048576,
            "largest_context":{"int8":{"starts":starts,"fits":0},"fp8":{"starts":1048576,"fits":0}}}})
        };
        let mut s = installed();
        s.choose_version(FN[2]);
        s.act_on_version(None);
        answer(&mut s, refused(200000));
        assert_eq!(puts(&s), [json!([by_hand(FN[2], 131072)])]);
        write_ok(&mut s);
        assert_eq!(s.notice, "Qwen3.8 Flash-Next: context lowered from 1M to 128K, the most this version fits here.");
        // a shorter context does not help: the settings stay, and the engine says why it does not start
        let mut s = installed();
        s.choose_version(FN[2]);
        s.act_on_version(None);
        answer(&mut s, refused(0));
        assert_eq!(puts(&s), [json!([by_hand(FN[2], 1048576)])]);
        write_ok(&mut s);
        assert_eq!(s.notice, "");
    }

    #[test]
    fn the_managers_setup_names_the_recommended_version() {
        let mut s = sample();
        opened(&mut s);
        // the pick over these plans would be another version: the Manager's word stands, from the first plan on
        let mut first = plan("fits", 0);
        first["recommended"] = json!(FN[2]);
        answer(&mut s, first);
        assert_eq!(s.recommended_version().as_deref(), Some(FN[2]));
        assert_eq!(s.versions.chosen, FN[2]);
    }

    #[test]
    fn the_version_in_use_says_so() {
        let mut s = sample();
        s.models["local"] = json!([{"model":"Qwen3.8-Flash-Next","file":FN[1],"path":format!("/m/{}", FN[1])}]);
        s.config = json!({"text":json!({"models":[{"alias":"qwen3","model":format!("/m/{}", FN[1])}]}).to_string()});
        s.server = json!({"state":"running"});
        s.frame =
            json!({"engine":{"model":format!("/m/{}", FN[1])},"models":[{"id":"qwen3","status":{"value":"loaded"}}]});
        opened(&mut s);
        assert_eq!(s.version_action(None), Action::InUse);
        s.transfers.active.insert(FN[0].into(), json!({"state":"running"}));
        s.choose_version(FN[0]);
        assert_eq!(s.version_action(None), Action::Downloading);
    }

    #[test]
    fn an_older_catalog_has_one_version_and_downloads_it_as_before() {
        let mut s = sample();
        assert_eq!(s.version_count("Qwen3.8-Flash-Next"), 3);
        assert_eq!(s.version_count("Gemma-4-12B"), 1);
        s.get_pack("Gemma-4-12B".into(), None);
        s.receive(json!({"id":1,"reply":{"ok":true,"value":[
            {"file":"Gemma-4-26B-A4B-it-NVFP4-F8.basalt"},{"file":"Gemma-4-12B-it-F8.basalt"}]}}));
        assert_eq!(s.outbox[1]["args"][2]["file"], "Gemma-4-12B-it-F8.basalt");
    }

    #[test]
    fn flash_next_files_attach_to_their_model() {
        let s = sample();
        assert_eq!(s.pack_model(FN[1]).map(|m| &m["id"]), Some(&json!("Qwen3.8-Flash-Next")));
        assert_eq!(s.pack_model("Gemma-4-12B-it-F8.basalt").map(|m| &m["id"]), Some(&json!("Gemma-4-12B")));
        assert!(s.pack_model("Qwen3.8-FN-other.basalt").is_none());
    }
}

//! The models a person can run: one row for each entry of the config, and one for each pack here that has none yet,
//! with what the engine says of each.
use crate::state::*;
use serde_json::Value as V;

const LEAD: &str = "lead-model";
const MENU_LEAD: &str = "menu-lead-model";
const PAST: &str = "past-failures";
/// The model whose failure brought the one before it back.
const UNDONE: &str = "undone-switch";

/// What a model that is on its way waits for.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Step {
    /// Its pack is measured before its entry is written.
    Measuring,
    StartingEngine,
    RestartingEngine,
    /// The engine finishes a reply first.
    Waiting,
    /// The model with this alias is still loading, and the engine loads one after the other.
    Next(String),
    /// The engine unloads the model with this alias first.
    Switching(String),
    /// The weights are read: how far, in percent, once the engine says.
    Loading(Option<u64>),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Standing {
    Loaded,
    Asleep,
    Coming(Step),
    /// It did not load: the engine's own line, when it gave one.
    Failed(String),
    Unloaded,
    /// The entry names a file that is not on the machine.
    Missing,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ModelRow {
    /// The name the engine knows the model by. Empty for a pack that has no entry yet.
    pub alias: String,
    /// The pack file, as the machine names it.
    pub path: String,
    /// Whether the config holds an entry for it.
    pub configured: bool,
    pub standing: Standing,
}

impl State {
    /// The rows in the order of the config, then the packs without an entry in the order of the inventory.
    pub fn model_rows(&self) -> Vec<ModelRow> {
        let cfg = crate::entry::config(text(&self.config["text"])).unwrap_or_default();
        let here = self.models["local"].as_array();
        let on_disk = |path: &str| here.is_none_or(|packs| packs.iter().any(|p| p["path"] == path));
        let mut rows: Vec<ModelRow> = list(&cfg["models"])
            .iter()
            .filter_map(|entry| {
                let path = self.inventory_path(entry).filter(|p| !p.is_empty())?.to_owned();
                let alias = self.engine_name(entry, &path);
                let standing = if on_disk(&path) { self.standing(&alias) } else { Standing::Missing };
                Some(ModelRow { alias, path, configured: true, standing })
            })
            .collect();
        for pack in here.map(Vec::as_slice).unwrap_or_default() {
            let path = text(&pack["path"]);
            if path.is_empty() || rows.iter().any(|r| r.path == path) {
                continue;
            }
            let standing =
                if self.plans.adding.contains(path) { Standing::Coming(Step::Measuring) } else { Standing::Unloaded };
            rows.push(ModelRow { alias: String::new(), path: path.to_owned(), configured: false, standing });
        }
        rows
    }
    /// The loaded model goes first in the lists of models, as it is when their page is opened: the rows are not moved
    /// while the page is read.
    pub(crate) fn place_models(&mut self) {
        let lead = self.model().to_owned();
        self.cache.insert(LEAD.into(), serde_json::json!(lead));
    }
    /// Whether the model `alias` was the loaded one when the page was opened.
    pub fn leads(&self, alias: &str) -> bool {
        !alias.is_empty() && text(self.data(LEAD)).eq_ignore_ascii_case(alias)
    }
    /// The Engine page's menu of models, with the loaded one first as it is now: the page may have been open for longer.
    pub fn open_model_menu(&mut self) {
        let lead = self.model().to_owned();
        self.cache.insert(MENU_LEAD.into(), serde_json::json!(lead));
        self.modal = Some("engine-model-menu".into());
    }
    pub fn leads_menu(&self, alias: &str) -> bool {
        !alias.is_empty() && text(self.data(MENU_LEAD)).eq_ignore_ascii_case(alias)
    }
    /// The pages that list the models and what can be done to them.
    pub(crate) fn lists_models(&self) -> bool {
        matches!(self.page, Page::Models | Page::Engine)
    }
    /// The engine keeps a model's failure until that model is tried again. Once another model has been loaded since,
    /// the failure is old news and no longer what the app says of the model. A model that is only back because this one
    /// failed does not make it old.
    pub fn old_failure(&self, alias: &str) -> bool {
        if self.undone(alias) {
            return false;
        }
        list(self.data(PAST)).iter().any(|a| text(a).eq_ignore_ascii_case(alias)) || self.another_comes()
    }
    fn undone(&self, alias: &str) -> bool {
        !alias.is_empty() && text(self.data(UNDONE)).eq_ignore_ascii_case(alias)
    }
    /// The model before `alias` is loaded again, because `alias` failed: its row goes on saying why.
    pub(crate) fn keep_failure(&mut self, alias: &str) {
        self.cache.insert(UNDONE.into(), serde_json::json!(alias));
    }
    /// The person loads a model: what failed before is settled.
    pub(crate) fn settle_failure(&mut self) {
        self.cache.remove(UNDONE);
    }
    fn another_comes(&self) -> bool {
        list(&self.frame["models"]).iter().any(|m| matches!(text(&m["status"]["value"]), "loaded" | "loading"))
    }
    /// With each report of the engine: the failures it lists beside a model that loads are behind us.
    pub(crate) fn note_failures(&mut self) {
        if !self.another_comes() {
            return;
        }
        let failed: Vec<&V> = list(&self.frame["models"])
            .iter()
            .filter(|m| m["status"]["value"] == "failed" && !self.undone(text(&m["id"])))
            .map(|m| &m["id"])
            .collect();
        let failed = serde_json::json!(failed);
        self.cache.insert(PAST.into(), failed);
    }
    /// The engine's name for an entry: its alias, else the name the running engine launched its pack under.
    fn engine_name(&self, entry: &V, path: &str) -> String {
        let alias = text(&entry["alias"]);
        if !alias.is_empty() {
            return alias.to_owned();
        }
        self.server["launched_packs"]
            .as_object()
            .and_then(|packs| packs.iter().find(|(_, at)| at.as_str() == Some(path)))
            .map(|(name, _)| name.clone())
            .unwrap_or_default()
    }
    fn standing(&self, alias: &str) -> Standing {
        if alias.is_empty() {
            return Standing::Unloaded;
        }
        let same = |other: &str| other.eq_ignore_ascii_case(alias);
        let wanted = same(self.wanted_model());
        let asked = wanted || same(self.loading_model());
        match text(&self.server["state"]) {
            "stopping" if wanted => return Standing::Coming(Step::RestartingEngine),
            "stopped" | "starting" if wanted => return Standing::Coming(Step::StartingEngine),
            "running" => {}
            _ => return Standing::Unloaded,
        }
        let models = list(&self.frame["models"]);
        let Some(model) = models.iter().find(|m| same(text(&m["id"]))) else {
            return if wanted { Standing::Coming(Step::StartingEngine) } else { Standing::Unloaded };
        };
        let live = &self.frame["live"];
        match text(&model["status"]["value"]) {
            "loaded" if model["asleep"] == true => Standing::Asleep,
            "loaded" => Standing::Loaded,
            "loading" => {
                let before = models.iter().find(|m| m["status"]["value"] == "loaded" && !same(text(&m["id"])));
                Standing::Coming(match before {
                    Some(m) => Step::Switching(text(&m["id"]).to_owned()),
                    None => Step::Loading(live["load"]["percent"].as_u64()),
                })
            }
            "failed" if !asked && !self.old_failure(alias) => {
                Standing::Failed(text(&model["status"]["error"]).to_owned())
            }
            _ if asked && matches!(text(&live["state"]), "generating" | "reading" | "busy") => {
                Standing::Coming(Step::Waiting)
            }
            _ if asked => Standing::Coming(match models.iter().find(|m| m["status"]["value"] == "loading") {
                Some(m) => Step::Next(text(&m["id"]).to_owned()),
                None => Step::Loading(None),
            }),
            _ => Standing::Unloaded,
        }
    }
    /// Load the model of a row: its entry, or its pack when it has none yet, which is added first.
    pub fn load_row(&mut self, row: &ModelRow) {
        if row.alias.is_empty() {
            if let Some(pack) = list(&self.models["local"]).iter().find(|p| p["path"] == row.path.as_str()).cloned() {
                self.use_pack(&pack);
            }
            return;
        }
        self.start_model(&row.alias.clone(), "");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn state() -> State {
        let mut s = State::default();
        s.config = json!({"text":r#"{"models":[
            {"alias":"qwen4","model":"/m/Qwen4.basalt"},
            {"alias":"fast","model":"/m/Tune.basalt"},
            {"alias":"images","model":"/m/Tune.basalt","vision":"dynamic"},
            {"alias":"gone","model":"/m/Gone.basalt"}]}"#});
        s.models = json!({"local":[
            {"path":"/m/Qwen4.basalt","file":"Qwen4.basalt"},
            {"path":"/m/Tune.basalt","file":"Tune.basalt"},
            {"path":"/m/New.basalt","file":"New.basalt"}]});
        s.server = json!({"state":"running"});
        s
    }
    fn frame(live: V, models: &[(&str, V)]) -> V {
        let models: Vec<V> = models.iter().map(|(id, status)| json!({"id":id,"status":status})).collect();
        json!({"live":live,"models":models})
    }
    fn standing(s: &State, alias: &str) -> Standing {
        s.model_rows().into_iter().find(|r| r.alias == alias).unwrap().standing
    }

    #[test]
    fn a_benchmark_opens_from_either_page_that_lists_the_models() {
        for page in [Page::Models, Page::Engine] {
            let mut s = state();
            s.page = page;
            s.open_benchmark();
            assert_eq!(s.modal.as_deref(), Some("bench-check"));
        }
        let mut s = state();
        s.page = Page::Chat;
        s.open_benchmark();
        assert!(s.modal.is_none());
    }
    #[test]
    fn every_entry_is_a_row_and_so_is_a_pack_that_has_none() {
        let s = state();
        let rows: Vec<(String, String)> = s.model_rows().into_iter().map(|r| (r.alias, r.path)).collect();
        let row = |alias: &str, path: &str| (alias.to_owned(), path.to_owned());
        assert_eq!(
            rows,
            [
                row("qwen4", "/m/Qwen4.basalt"),
                row("fast", "/m/Tune.basalt"),
                row("images", "/m/Tune.basalt"),
                row("gone", "/m/Gone.basalt"),
                row("", "/m/New.basalt"),
            ],
            "two entries of one file are two rows"
        );
        assert_eq!(standing(&s, "gone"), Standing::Missing);
        // before the machine has listed its packs, no file is called missing
        let mut s = state();
        s.models = V::Null;
        assert_eq!(standing(&s, "gone"), Standing::Unloaded);
    }
    #[test]
    fn a_row_says_what_the_engine_says_of_its_model() {
        let mut s = state();
        let unloaded = json!({"value":"unloaded"});
        s.frame = frame(
            json!({"state":"idle"}),
            &[("qwen4", json!({"value":"loaded"})), ("fast", unloaded.clone()), ("images", unloaded.clone())],
        );
        assert_eq!(standing(&s, "qwen4"), Standing::Loaded);
        assert_eq!(standing(&s, "fast"), Standing::Unloaded);
        s.frame["models"][0]["asleep"] = json!(true);
        assert_eq!(standing(&s, "qwen4"), Standing::Asleep);
        let failed = json!({"value":"failed","error":"out of device memory for 16384 MiB of weights on CUDA0"});
        s.frame = frame(json!({"state":"unloaded"}), &[("qwen4", unloaded.clone()), ("fast", failed.clone())]);
        assert_eq!(
            standing(&s, "fast"),
            Standing::Failed("out of device memory for 16384 MiB of weights on CUDA0".into())
        );
        // once another model is loading or loaded, the failure is no longer what the row says
        for status in ["loading", "loaded"] {
            s.frame = frame(json!({"state":"idle"}), &[("qwen4", json!({"value":status})), ("fast", failed.clone())]);
            assert_eq!(standing(&s, "fast"), Standing::Unloaded, "{status}");
        }
        // and it stays so when that other model is unloaded again
        s.drive_model();
        s.frame = frame(json!({"state":"unloaded"}), &[("qwen4", unloaded.clone()), ("fast", failed.clone())]);
        s.drive_model();
        assert_eq!(standing(&s, "fast"), Standing::Unloaded);
        // tried again and failed again, with nothing loaded since: that is news
        s.load_model("fast");
        s.frame =
            frame(json!({"state":"loading"}), &[("qwen4", unloaded.clone()), ("fast", json!({"value":"loading"}))]);
        s.cache.remove("engine-busy");
        s.drive_model();
        s.frame = frame(json!({"state":"unloaded"}), &[("qwen4", unloaded.clone()), ("fast", failed.clone())]);
        s.drive_model();
        assert!(matches!(standing(&s, "fast"), Standing::Failed(_)));
        // asked for again, it is on its way, not failed
        s.load_model("fast");
        assert_eq!(standing(&s, "fast"), Standing::Coming(Step::Loading(None)));
    }
    #[test]
    fn a_model_on_its_way_says_which_step_it_is_at() {
        let mut s = state();
        s.server = json!({"state":"stopped"});
        let fast = s.model_rows().into_iter().find(|r| r.alias == "fast").unwrap();
        s.load_row(&fast);
        assert_eq!(standing(&s, "fast"), Standing::Coming(Step::StartingEngine));
        assert_eq!(standing(&s, "qwen4"), Standing::Unloaded);
        s.server = json!({"state":"starting"});
        assert_eq!(standing(&s, "fast"), Standing::Coming(Step::StartingEngine));
        s.server = json!({"state":"stopping"});
        assert_eq!(standing(&s, "fast"), Standing::Coming(Step::RestartingEngine));
        s.server = json!({"state":"running"});
        assert_eq!(standing(&s, "fast"), Standing::Coming(Step::StartingEngine), "it runs and has not reported yet");
        let (loaded, loading, unloaded) =
            (json!({"value":"loaded"}), json!({"value":"loading"}), json!({"value":"unloaded"}));
        s.frame = frame(json!({"state":"generating"}), &[("qwen4", loaded.clone()), ("fast", unloaded.clone())]);
        assert_eq!(standing(&s, "fast"), Standing::Coming(Step::Waiting));
        s.frame = frame(json!({"state":"loading"}), &[("qwen4", loading.clone()), ("fast", unloaded.clone())]);
        assert_eq!(standing(&s, "fast"), Standing::Coming(Step::Next("qwen4".into())), "one after the other");
        s.frame = frame(json!({"state":"loading"}), &[("qwen4", loaded.clone()), ("fast", loading.clone())]);
        assert_eq!(standing(&s, "fast"), Standing::Coming(Step::Switching("qwen4".into())));
        s.frame = frame(
            json!({"state":"loading","load":{"kind":"weights","gib":7.1,"percent":44}}),
            &[("qwen4", unloaded.clone()), ("fast", loading)],
        );
        assert_eq!(standing(&s, "fast"), Standing::Coming(Step::Loading(Some(44))));
        s.frame = frame(json!({"state":"idle"}), &[("qwen4", unloaded), ("fast", loaded)]);
        assert_eq!(standing(&s, "fast"), Standing::Loaded);
    }
    #[test]
    fn a_pack_without_an_entry_is_measured_and_added_when_its_row_is_loaded() {
        let mut s = state();
        s.models["local"][2]["model"] = json!("new");
        s.models["catalog"] = json!({"models":[{"id":"new","maxContext":131072}]});
        let row = s.model_rows().into_iter().find(|r| r.alias.is_empty()).unwrap();
        assert_eq!(row.standing, Standing::Unloaded);
        s.load_row(&row);
        assert_eq!(
            s.outbox.last().unwrap()["args"],
            json!(["POST", "/m/v1/models/fit", {"model":"new","pack":"/m/New.basalt"}])
        );
        let row = s.model_rows().into_iter().find(|r| r.alias.is_empty()).unwrap();
        assert_eq!(row.standing, Standing::Coming(Step::Measuring));
    }
}

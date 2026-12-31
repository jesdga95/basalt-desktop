//! "Use this model": make a pack the model that runs. It is added to the config when it is not there, then the engine
//! starts with it (or loads it, when the engine runs). The person stays on the page they are on.
use crate::state::*;
use serde_json::{Value as V, json};

const WANT: &str = "want-model";
const CHOSEN: &str = "chosen-model";
const LOADING: &str = "loading-model";
/// The model that was loaded before a restart for another one, to load again when that one fails.
const BEFORE: &str = "model-before";
/// The engine was started without loading its first entry, as its command line says.
pub(crate) const STARTED_EMPTY: &str = "started-empty";

pub(crate) struct Recovery {
    pub target: String,
    previous: String,
    started: std::time::Instant,
}

/// The alias of the model a list of models holds, whatever its case.
fn find<'a>(models: &'a [V], alias: &str) -> Option<&'a V> {
    models.iter().find(|m| text(&m["id"]).eq_ignore_ascii_case(alias))
}

impl State {
    /// The config entry that holds the pack at `path`: its alias.
    pub fn alias_for_pack(&self, path: &str) -> Option<String> {
        let cfg = crate::entry::config(text(&self.config["text"])).ok()?;
        list(&cfg["models"])
            .iter()
            .find(|m| {
                let at = text(&m["model"]);
                !at.is_empty() && (at == path || (!at.starts_with('/') && path.ends_with(at.trim_start_matches("./"))))
            })
            .map(|m| text(&m["alias"]).to_owned())
            .filter(|a| !a.is_empty())
    }
    /// The model the person last chose: "Use this model", a load from the models list, or the chat's own choice.
    pub fn chosen_model(&self) -> Option<&str> {
        self.cache.get(CHOSEN).and_then(V::as_str).filter(|a| self.in_config(a))
    }
    fn in_config(&self, alias: &str) -> bool {
        crate::entry::config(text(&self.config["text"]))
            .is_ok_and(|cfg| list(&cfg["models"]).iter().any(|m| text(&m["alias"]).eq_ignore_ascii_case(alias)))
    }
    pub fn choose_model(&mut self, alias: &str) {
        self.cache.insert(CHOSEN.into(), json!(alias));
    }
    /// The model that is being brought up, through an engine start when it needs one.
    pub fn wanted_model(&self) -> &str {
        text(self.data(WANT))
    }
    /// The model the models list shows as loading: asked for, and not yet reported by the engine.
    pub fn loading_model(&self) -> &str {
        text(self.data(LOADING))
    }
    /// A load asked from the models list: the row says "Loading" at once, not when the engine's next report comes.
    pub fn load_model(&mut self, alias: &str) {
        if !self.ask_switch(alias) {
            self.load_now(alias);
        }
    }
    pub fn loaded_aliases(&self) -> Vec<&str> {
        list(&self.frame["models"])
            .iter()
            .filter(|m| m["status"]["value"] == "loaded")
            .map(|m| text(&m["id"]))
            .collect()
    }
    /// Ask before changing the choice or starting the load. A cancelled request must not
    /// be resumed by drive_model when the next engine report arrives.
    fn ask_switch(&mut self, alias: &str) -> bool {
        let Some(target) = find(list(&self.frame["models"]), alias) else { return false };
        let id = text(&target["id"]);
        if !self.model_action_available("load", id) {
            return false;
        }
        let loaded = self.loaded_aliases();
        // between two steps of a chat its model can be on its way: a load asked then would go in between, and the
        // chat's next step would end it again
        if loaded.is_empty() && !self.answering() {
            return false;
        }
        let request = json!({"op":"load", "target":id, "loaded":loaded, "state":self.server["state"]});
        self.cache.insert("engine-confirm".into(), request);
        self.modal = Some("engine-confirm".into());
        true
    }
    pub(crate) fn load_now(&mut self, alias: &str) {
        self.settle_failure();
        self.choose_model(alias);
        if self.model_action_available("load", alias) {
            self.cache.insert(LOADING.into(), json!(alias));
        }
        self.ask_engine_for("load", Some(alias));
    }
    /// A new chat with the model `alias`, for the person who asks for one.
    pub fn chat_with(&mut self, alias: &str) {
        self.open_chat(String::new());
        self.chat.picked = alias.into();
        self.choose_model(alias);
    }
    /// Use the pack: add it to the config if needed, then start it.
    pub fn use_pack(&mut self, pack: &V) {
        let path = text(&pack["path"]).to_owned();
        if let Some(alias) = self.alias_for_pack(&path) {
            self.start_model(&alias, text(&pack["name"]));
            return;
        }
        let pack = pack.clone();
        self.with_plan(&pack.clone(), move |s| s.add_and_use(&pack));
    }
    fn add_and_use(&mut self, pack: &V) {
        let path = text(&pack["path"]).to_owned();
        // added by someone else while its plan ran
        if let Some(alias) = self.alias_for_pack(&path) {
            self.start_model(&alias, text(&pack["name"]));
            return;
        }
        let source = text(&self.config["text"]).to_owned();
        if source.is_empty() {
            self.error = "Could not read the current config. Open Settings to check it.".into();
            return;
        }
        let draft = match self.new_pack_draft(&source, pack) {
            Ok(d) => d,
            Err(e) => {
                self.error = e;
                return;
            }
        };
        let Some(added) = crate::entry::entry_of(&draft, &path) else {
            self.error = "The pack could not be added.".into();
            return;
        };
        let name = text(&pack["name"]).to_owned();
        let make = crate::entry::remake_pack(pack, &added, &name);
        let revision = self.config["revision"].clone();
        self.put_change(revision, draft, make, move |s, draft, reply| {
            // the alias of the entry as written: another entry may have taken the one it was first given
            let alias = crate::entry::entry_of(&draft, &path).map(|e| text(&e["alias"]).to_owned()).unwrap_or_default();
            s.config_written(draft, reply);
            s.refresh_config();
            s.inventory();
            s.start_model(&alias, &name);
        });
    }
    /// Make `alias` the model that runs: start the engine with it, or load it into the running engine, or restart
    /// the engine when it was started before this model was in its config.
    pub fn start_model(&mut self, alias: &str, name: &str) {
        if self.switching() || self.ask_switch(alias) {
            return;
        }
        self.start_model_now(alias, name);
    }
    pub(crate) fn start_model_now(&mut self, alias: &str, name: &str) {
        self.settle_failure();
        self.choose_model(alias);
        self.cache.insert(WANT.into(), json!(alias));
        for key in [BEFORE, "want-sent", "want-started"] {
            self.cache.remove(key);
        }
        if self.server["state"] == "running"
            && let Some(models) = self.frame["models"].as_array()
            && !models.is_empty()
            && find(models, alias).is_none()
        {
            let name = if name.is_empty() { alias } else { name };
            self.cache.insert(
                "engine-confirm".into(),
                json!({"op":"restart","name":name,"model":self.model(),"target":null,"state":self.server["state"]}),
            );
            self.modal = Some("engine-confirm".into());
            return;
        }
        self.drive_model();
    }
    /// The restart for the chosen model was not confirmed: it is no longer on its way.
    pub(crate) fn forget_wanted(&mut self) {
        for key in [WANT, BEFORE, "want-sent", "want-started"] {
            self.cache.remove(key);
        }
    }
    /// What the engine confirmation does for a restart: stop it, and start again with the chosen model.
    pub(crate) fn restart_for_model(&mut self) {
        self.cache.insert("want-started".into(), json!(false));
        let before = self.sole_model();
        self.remember_before(before);
        self.server_op_for("stop", None);
    }
    /// The engine is about to start again: load `alias` once it runs.
    pub(crate) fn keep_model(&mut self, alias: &str) {
        // what the engine reported before it stopped says nothing about the next start
        self.frame = V::Null;
        self.cache.remove(BEFORE);
        if !self.in_config(alias) {
            return;
        }
        self.cache.insert(WANT.into(), json!(alias));
        self.cache.insert("want-started".into(), json!(true));
        self.cache.remove("want-sent");
    }
    /// The one model that is loaded and awake: what a failed switch or restart can go back to.
    pub fn sole_model(&self) -> Option<String> {
        let [one] = self.loaded_aliases()[..] else { return None };
        find(list(&self.frame["models"]), one).filter(|m| m["asleep"] != true).map(|_| one.to_owned())
    }
    /// The config lets the engine hold more than one model, so a load need not end the one that is loaded.
    pub fn keeps_several(&self) -> bool {
        crate::entry::config(text(&self.config["text"])).is_ok_and(|cfg| {
            let most = &cfg["server"]["max-loaded-models"];
            most.as_u64().or_else(|| text(most).parse().ok()).is_some_and(|n| n > 1)
        })
    }
    pub(crate) fn remember_before(&mut self, before: Option<String>) {
        match before {
            Some(alias) => self.cache.insert(BEFORE.into(), json!(alias)),
            None => self.cache.remove(BEFORE),
        };
    }
    pub(crate) fn remember_previous(&mut self, request: &V) {
        self.recovery = None;
        let [previous] = list(&request["loaded"]) else { return };
        let previous = text(previous);
        let target = text(&request["target"]);
        if previous.is_empty()
            || previous.eq_ignore_ascii_case(target)
            || find(list(&self.frame["models"]), previous).is_none_or(|m| m["asleep"] == true)
        {
            return;
        }
        self.recovery =
            Some(Recovery { previous: previous.into(), target: target.into(), started: std::time::Instant::now() });
    }

    /// Only a confirmed switch or restart that left the same engine empty can restore a model. Consume the attempt first.
    fn recover_failed_switch(&mut self) {
        let Some(r) = self.recovery.take() else { return };
        if self.server["state"] != "running"
            || self.stream_failed
            || self.switching()
            || self.answering()
            || r.started.elapsed().as_secs() > 300
            || text(self.data(CHOSEN)) != r.target
        {
            return;
        }
        let models = list(&self.frame["models"]);
        let Some(target) = find(models, &r.target) else { return };
        let Some(old) = find(models, &r.previous) else { return };
        if models.iter().any(|m| {
            m["id"] != r.previous && m["id"] != r.target && matches!(text(&m["status"]["value"]), "loaded" | "loading")
        }) {
            return;
        }
        if target["status"]["value"] == "loaded" {
            return;
        }
        if self.data("engine-busy") == true
            || target["status"]["value"] != "failed"
            || old["status"]["value"] == "loaded"
        {
            self.recovery = Some(r);
            return;
        }
        if old["status"]["value"] != "unloaded"
            || !models.iter().all(|m| matches!(text(&m["status"]["value"]), "failed" | "unloaded"))
        {
            return;
        }
        self.cache.remove(WANT);
        self.cache.remove(LOADING);
        let (target, previous) = (self.display_name(&r.target, ""), self.display_name(&r.previous, ""));
        self.error = format!("{} Trying to restore {previous}.", crate::server::load_failed(&target));
        self.load_now(&r.previous);
        self.keep_failure(&r.target);
    }

    /// Whether to start the engine without a model: the wanted one is not the first entry, the one the engine loads by
    /// itself, so loading that first would only fill the cards to empty them again.
    pub(crate) fn starts_empty(&self) -> bool {
        let Some(alias) = self.cache.get(WANT).and_then(V::as_str) else { return false };
        crate::entry::config(text(&self.config["text"])).is_ok_and(|cfg| {
            list(&cfg["models"]).first().is_some_and(|m| !text(&m["alias"]).eq_ignore_ascii_case(alias))
        })
    }
    /// Whether the engine loads its first entry when it starts: not when it was started empty, or when the config sets
    /// `server.lazy`.
    fn preloads(&self) -> bool {
        self.data(STARTED_EMPTY) != true
            && crate::entry::config(text(&self.config["text"])).is_ok_and(|cfg| cfg["server"]["lazy"] != true)
    }
    /// Move the chosen model along, one step per engine report: start the engine, then load the model.
    pub fn drive_model(&mut self) {
        self.recover_failed_switch();
        self.note_failures();
        let loading = self.loading_model().to_owned();
        if !loading.is_empty()
            && find(list(&self.frame["models"]), &loading)
                .is_none_or(|m| matches!(text(&m["status"]["value"]), "loaded" | "failed"))
            && self.frame.is_object()
        {
            self.cache.remove(LOADING);
        }
        let Some(alias) = self.cache.get(WANT).and_then(V::as_str).map(str::to_owned) else { return };
        if self.data("engine-busy") == true || self.switching() {
            return;
        }
        match text(&self.server["state"]) {
            "failed" => {
                self.cache.remove(WANT);
            }
            "stopped" => match self.data("want-started").as_bool() {
                // the engine ended after it was asked to start: the person sees why on the Engine page
                Some(true) => {
                    self.cache.remove(WANT);
                }
                _ => {
                    self.cache.insert("want-started".into(), json!(true));
                    self.server_op_for("start", None);
                }
            },
            "running" if self.frame.is_object() => {
                let models = list(&self.frame["models"]);
                let Some(m) = find(models, &alias) else { return };
                // The engine we started loads its first entry by itself, a moment after it first lists the models as
                // unloaded. A load asked in that moment is served first and the first entry then replaces it. Until
                // one model is loading, loaded or failed, that start-up load has not begun: ask after it. An engine
                // that loads nothing by itself (`preloads`) leaves nothing to wait for.
                let begun = models.iter().any(|m| !matches!(text(&m["status"]["value"]), "unloaded" | "starting"));
                let ours = self.data("want-started") == true && !begun && self.preloads();
                let id = text(&m["id"]).to_owned();
                match text(&m["status"]["value"]) {
                    "loaded" if m["asleep"] == true => self.ask_engine_for("wake", Some(&id)),
                    "loaded" => {
                        self.cache.remove(WANT);
                    }
                    "unloaded" | "failed" if self.data("want-sent") != true && !ours => {
                        self.cache.insert("want-sent".into(), json!(true));
                        self.cache.insert(LOADING.into(), json!(id));
                        // a restart ended the model before this one: a load that fails brings it back, as a switch does
                        if let Some(before) = self.cache.remove(BEFORE) {
                            self.remember_previous(&json!({"loaded":[before], "target":id}));
                        }
                        self.ask_engine_for("load", Some(&id));
                    }
                    "failed" => {
                        self.cache.remove(WANT);
                        self.error = crate::server::load_failed(&self.display_name(&id, ""));
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(models: V) -> State {
        let mut s = State::default();
        s.config = json!({"text":r#"{"models":[
            {"alias":"qwen4","model":"/m/Qwen4.basalt"},
            {"alias":"qwen3","model":"/m/Qwen3.basalt"}]}"#});
        s.server = json!({"state":"running"});
        s.frame = json!({"models":models});
        s
    }
    fn posts(s: &State) -> Vec<V> {
        s.outbox.iter().map(|q| q["args"].clone()).collect()
    }

    #[test]
    fn failed_switch_restores_only_once_and_never_over_another_load() {
        for blocked in ["", "busy", "other", "disconnected", "timeout", "transport"] {
            let mut s = state(json!([
                {"id":"qwen4","status":{"value":"loaded"}},
                {"id":"qwen3","status":{"value":"unloaded"}}]));
            s.load_model("qwen3");
            s.confirm_engine();
            let id = s.outbox.remove(0)["id"].clone();
            s.frame["models"][0]["status"]["value"] = json!("unloaded");
            s.frame["models"][1]["status"]["value"] = json!("failed");
            match blocked {
                "busy" => s.frame["slots"] = json!([{"is_processing":true}]),
                "other" => {
                    s.frame["models"].as_array_mut().unwrap().push(json!({"id":"other","status":{"value":"loading"}}))
                }
                "disconnected" => s.stream_failed = true,
                "timeout" => s.recovery.as_mut().unwrap().started -= std::time::Duration::from_secs(301),
                _ => {}
            }
            s.drive_model();
            assert!(s.outbox.is_empty());
            let error = if blocked == "transport" { "connection lost" } else { "qwen3 did not load: memory" };
            s.receive(json!({"id":id,"reply":{"ok":false,"error":error}}));
            s.drive_model();
            let loads: Vec<_> = posts(&s).into_iter().filter(|a| a[1] == "/v1/load").collect();
            if blocked.is_empty() {
                assert_eq!(loads, [json!(["POST","/v1/load",{"model":"qwen4"}])]);
                assert_eq!(s.chosen_model(), Some("qwen4"));
            } else {
                assert!(loads.is_empty(), "{blocked}");
            }
            assert!(s.recovery.is_none());
        }
    }

    #[test]
    fn a_cancelled_or_stale_switch_never_unloads_the_running_model() {
        let mut s = state(json!([
            {"id":"qwen4","status":{"value":"loaded"}},
            {"id":"qwen3","status":{"value":"failed"}}]));
        s.choose_model("qwen4");
        s.load_model("qwen3");
        assert_eq!(s.modal.as_deref(), Some("engine-confirm"));
        s.modal = None;
        s.drive_model();
        assert_eq!(s.chosen_model(), Some("qwen4"));
        assert!(s.loading_model().is_empty() && s.outbox.is_empty());
        s.load_model("qwen3");
        s.frame["models"][0]["id"] = json!("other");
        s.confirm_engine();
        assert!(s.outbox.is_empty());
        s.load_model("qwen3");
        s.frame["slots"] = json!([{"is_processing":true}]);
        s.confirm_engine();
        assert!(s.confirm_held() && s.outbox.is_empty());
        s.frame["slots"] = json!([]);
        s.confirm_engine();
        assert_eq!(posts(&s), [json!(["POST", "/v1/load", {"model":"qwen3"}])]);
        assert_eq!(s.loading_model(), "qwen3");
    }
    #[test]
    fn a_pack_in_the_config_is_loaded_into_the_running_engine_and_the_page_stays() {
        let mut s = state(json!([
            {"id":"qwen4","status":{"value":"loaded"}},
            {"id":"qwen3","status":{"value":"unloaded"}}]));
        s.page = Page::Models;
        s.use_pack(&json!({"path":"/m/Qwen3.basalt","name":"Qwen3.8 27B"}));
        assert!(s.outbox.is_empty());
        assert!(s.data(WANT).is_null());
        s.confirm_engine();
        assert_eq!(posts(&s), [json!(["POST", "/v1/load", {"model":"qwen3"}])]);
        assert_eq!(s.loading_model(), "qwen3");
        // the engine says it is loading, then loaded
        s.frame = json!({"models":[
            {"id":"qwen4","status":{"value":"unloaded"}},
            {"id":"qwen3","status":{"value":"loading"}}]});
        s.cache.remove("engine-busy");
        s.drive_model();
        assert_eq!(s.loading_model(), "qwen3");
        assert_eq!(s.outbox.len(), 1);
        s.frame = json!({"models":[
            {"id":"qwen4","status":{"value":"unloaded"}},
            {"id":"qwen3","status":{"value":"loaded"}}]});
        s.drive_model();
        assert_eq!(s.loading_model(), "");
        assert_eq!(s.chosen_model(), Some("qwen3"));
        assert!(s.data("want-model").is_null());
        assert!(s.page == Page::Models && s.chat.picked.is_empty(), "no chat opens by itself");
        // a chat with it is one the person asks for
        s.chat_with("qwen3");
        assert!(s.page == Page::Chat);
        assert_eq!(s.chat.picked, "qwen3");
    }
    #[test]
    fn a_model_that_did_not_load_is_named_as_the_app_names_it() {
        let mut s = state(json!([
            {"id":"qwen4","status":{"value":"loaded"}},
            {"id":"qwen3","status":{"value":"unloaded"}}]));
        s.models = json!({"catalog":{"models":[{"id":"Qwen3.8-27B","name":"Qwen3.8 27B"}]},
            "local":[{"path":"/m/Qwen3.basalt","file":"Qwen3.basalt","model":"Qwen3.8-27B"}]});
        s.use_pack(&json!({"path":"/m/Qwen3.basalt"}));
        s.confirm_engine();
        s.cache.remove("engine-busy");
        s.frame = json!({"models":[
            {"id":"qwen4","status":{"value":"unloaded"}},
            {"id":"qwen3","status":{"value":"failed"}}]});
        s.drive_model();
        assert_eq!(s.error, "Qwen3.8 27B did not load. The Log on the Engine page says why. Trying to restore Qwen4.");
    }
    #[test]
    fn a_restart_whose_model_fails_brings_the_model_before_it_back() {
        // from Model settings, and for a model the running engine did not know
        for settings in [true, false] {
            for (before, back) in [("loaded", true), ("asleep", false), ("unloaded", false)] {
                let mut s = state(json!([{"id":"qwen4","asleep":before == "asleep",
                    "status":{"value":if before == "unloaded" { before } else { "loaded" }}}]));
                if settings {
                    s.choose_model("qwen3");
                    s.restart_engine("qwen3");
                } else {
                    s.use_pack(&json!({"path":"/m/Qwen3.basalt"}));
                    s.confirm_engine();
                }
                let answer = |s: &mut State, reply: V| {
                    let id = s.outbox.iter().rfind(|q| q["args"][0] == "POST").unwrap()["id"].clone();
                    s.receive(json!({"id":id,"reply":reply}));
                };
                answer(&mut s, json!({"ok":true,"value":{"state":"stopped"}}));
                s.server = json!({"state":"stopped"});
                s.drive_model();
                answer(&mut s, json!({"ok":true,"value":{"state":"starting","command":["basalt","serve","--lazy"]}}));
                s.server = json!({"state":"running"});
                let models = |qwen3: &str| {
                    json!({"models":[{"id":"qwen4","status":{"value":"unloaded"}},
                        {"id":"qwen3","status":{"value":qwen3}}]})
                };
                s.frame = models("unloaded");
                s.drive_model();
                s.frame = models("failed");
                answer(&mut s, json!({"ok":false,"error":"qwen3 did not load: memory"}));
                let loads: Vec<_> =
                    posts(&s).into_iter().filter(|a| a[1] == "/v1/load").map(|a| a[2].clone()).collect();
                let mut expected = vec![json!({"model":"qwen3"})];
                expected.extend(back.then(|| json!({"model":"qwen4"})));
                assert_eq!(loads, expected, "settings {settings}, qwen4 was {before}");
            }
        }
    }
    #[test]
    fn a_load_waits_for_a_chat_whose_model_is_still_on_its_way() {
        let models =
            |qwen4: &str| json!([{"id":"qwen4","status":{"value":qwen4}},{"id":"qwen3","status":{"value":"unloaded"}}]);
        let mut s = state(models("loading"));
        s.live.entry("c".into()).or_default().running = true;
        s.start_model("qwen3", "");
        assert_eq!(s.modal.as_deref(), Some("engine-confirm"));
        s.confirm_engine();
        assert!(s.confirm_held() && s.outbox.is_empty(), "nothing goes between the steps of the chat");
        // the chat is done: the model it used is the one the switch replaces, and brings back when it fails
        s.frame["models"] = models("loaded");
        s.live.get_mut("c").unwrap().running = false;
        s.confirm_engine();
        assert_eq!(posts(&s), [json!(["POST", "/v1/load", {"model":"qwen3"}])]);
        assert!(s.recovery.is_some());
        // no chat waits: a load while another model loads is next, without a question
        let mut s = state(models("loading"));
        s.start_model("qwen3", "");
        assert!(s.modal.is_none());
        assert_eq!(s.wanted_model(), "qwen3");
    }
    #[test]
    fn a_failure_that_brought_the_model_before_it_back_stays_on_its_row() {
        use crate::model_rows::Standing;
        let models = |qwen4: &str, qwen3: &str| {
            json!({"models":[{"id":"qwen4","status":{"value":qwen4}},
                {"id":"qwen3","status":{"value":qwen3,"error":"out of device memory"}}]})
        };
        let standing = |s: &State| s.model_rows().into_iter().find(|r| r.alias == "qwen3").unwrap().standing;
        let failed = Standing::Failed("out of device memory".into());
        let mut s = state(models("loaded", "unloaded")["models"].clone());
        s.load_model("qwen3");
        s.confirm_engine();
        s.cache.remove("engine-busy");
        for qwen4 in ["unloaded", "loading", "loaded"] {
            s.frame = models(qwen4, "failed");
            s.drive_model();
            s.cache.remove("engine-busy");
            assert_eq!(standing(&s), failed, "qwen4 {qwen4}");
        }
        // the next load the person asks for settles it
        s.start_model_now("qwen4", "");
        s.drive_model();
        assert_eq!(standing(&s), Standing::Unloaded);
    }
    #[test]
    fn a_restart_that_is_not_confirmed_leaves_no_model_wanted() {
        let mut s = state(json!([{"id":"qwen4","status":{"value":"loaded"}}]));
        s.use_pack(&json!({"path":"/m/Qwen3.basalt","name":"Qwen3.8 27B"}));
        assert_eq!(s.modal.as_deref(), Some("engine-confirm"));
        s.cancel_engine();
        assert!(s.modal.is_none() && s.data("engine-confirm").is_null());
        assert_eq!(s.wanted_model(), "");
        // the engine is stopped later, for another reason: nothing starts it again
        s.server = json!({"state":"stopped"});
        s.frame = V::Null;
        s.drive_model();
        assert!(s.outbox.is_empty());
        // a stop that is not confirmed leaves the model that is on its way alone
        let mut s = state(json!([
            {"id":"qwen4","status":{"value":"loaded"}},
            {"id":"qwen3","status":{"value":"unloaded"}}]));
        s.use_pack(&json!({"path":"/m/Qwen3.basalt"}));
        s.confirm_engine();
        s.cache.remove("engine-busy");
        s.ask_engine("stop");
        s.cancel_engine();
        assert_eq!(s.wanted_model(), "qwen3");
    }
    #[test]
    fn a_stopped_engine_starts_and_then_loads_the_chosen_model_not_the_first_entry() {
        let mut s = state(json!([]));
        s.server = json!({"state":"stopped"});
        s.frame = V::Null;
        s.use_pack(&json!({"path":"/m/Qwen3.basalt"}));
        assert_eq!(posts(&s), [json!(["POST", "/m/v1/server/start", {"lazy":true}])]);
        // the start mark does the same for the model that was chosen
        let mut s = state(json!([]));
        s.server = json!({"state":"stopped"});
        s.frame = V::Null;
        s.choose_model("qwen3");
        s.ask_engine("start");
        assert_eq!(s.data("want-model"), "qwen3");
        assert_eq!(posts(&s), [json!(["POST", "/m/v1/server/start", {"lazy":true}])]);
        s.cache.remove("engine-busy");
        s.server = json!({"state":"running"});
        s.frame = json!({"models":[
            {"id":"qwen4","status":{"value":"loaded"}},
            {"id":"qwen3","status":{"value":"unloaded"}}]});
        s.drive_model();
        assert_eq!(posts(&s)[1], json!(["POST", "/v1/load", {"model":"qwen3"}]));
        // without a choice the start mark just starts
        let mut s = state(json!([]));
        s.server = json!({"state":"stopped"});
        s.ask_engine("start");
        assert!(s.data("want-model").is_null());
        assert_eq!(posts(&s), [json!(["POST", "/m/v1/server/start"])]);
    }
    #[test]
    fn a_chat_opened_while_the_engine_starts_stays_open() {
        for page in [Page::Chat, Page::Engine] {
            let mut s = state(json!([]));
            s.server = json!({"state":"stopped"});
            s.frame = V::Null;
            s.chat.id = "waits".into();
            s.choose_model("qwen3");
            s.ask_engine("start");
            s.cache.remove("engine-busy");
            s.page = page;
            s.server = json!({"state":"running"});
            s.frame = json!({"models":[{"id":"qwen3","status":{"value":"loaded"}}]});
            s.drive_model();
            assert!(s.page == page && s.chat.id == "waits", "{page:?}");
            assert!(s.data("want-model").is_null());
        }
    }
    #[test]
    fn an_engine_started_for_another_model_than_the_first_never_loads_the_first() {
        for (path, alias, lazy) in [("/m/Qwen3.basalt", "qwen3", true), ("/m/Qwen4.basalt", "qwen4", false)] {
            let mut s = state(json!([]));
            s.server = json!({"state":"stopped"});
            s.frame = V::Null;
            s.use_pack(&json!({"path":path}));
            assert_eq!(posts(&s)[0][2]["lazy"] == true, lazy, "{alias}");
            let command = if lazy { json!(["basalt", "serve", "--lazy"]) } else { json!(["basalt", "serve"]) };
            let id = s.outbox[0]["id"].clone();
            s.receive(json!({"id":id,"reply":{"ok":true,"value":{"state":"starting","command":command}}}));
            s.server = json!({"state":"running"});
            // the engine lists its models before any of them loads: only one that loads nothing by itself is asked now
            s.frame = json!({"models":[
                {"id":"qwen4","status":{"value":"unloaded"}},
                {"id":"qwen3","status":{"value":"unloaded"}}]});
            s.drive_model();
            let loads: Vec<V> = posts(&s).into_iter().filter(|p| p[1] == "/v1/load").collect();
            let asked = json!(["POST", "/v1/load", {"model":alias}]);
            assert_eq!(loads, if lazy { vec![asked] } else { vec![] }, "{alias}");
        }
    }
    #[test]
    fn a_restart_asks_for_the_model_only_after_the_engine_began_its_own_first_load() {
        for edited in ["", "qwen3"] {
            let mut s = state(json!([
                {"id":"qwen4","status":{"value":"unloaded"}},
                {"id":"qwen3","status":{"value":"loaded"}}]));
            s.restart_engine(edited);
            let id = s.outbox.last().unwrap()["id"].clone();
            s.receive(json!({"id":id,"reply":{"ok":true,"value":{"state":"stopped"}}}));
            s.cache.remove("engine-busy");
            s.server = json!({"state":"running"});
            let frame = |a: &str, b: &str| {
                json!({"models":[
                {"id":"qwen4","status":{"value":a}},
                {"id":"qwen3","status":{"value":b}}]})
            };
            // the engine lists the models as unloaded before it starts loading the first entry
            for (a, b) in [("starting", "starting"), ("unloaded", "unloaded")] {
                s.frame = frame(a, b);
                s.drive_model();
                assert!(posts(&s).iter().all(|p| p[1] != "/v1/load"), "asked while the engine was {a}/{b}");
            }
            s.frame = frame("loading", "unloaded");
            s.drive_model();
            assert_eq!(*posts(&s).last().unwrap(), json!(["POST", "/v1/load", {"model":"qwen3"}]));
        }
        // a first entry that failed to load does not hold the wanted model back
        let mut s = state(json!([]));
        s.server = json!({"state":"running"});
        s.keep_model("qwen3");
        s.frame = json!({"models":[
            {"id":"qwen4","status":{"value":"failed"}},
            {"id":"qwen3","status":{"value":"unloaded"}}]});
        s.drive_model();
        assert_eq!(*posts(&s).last().unwrap(), json!(["POST", "/v1/load", {"model":"qwen3"}]));
    }
    #[test]
    fn a_lazy_engine_loads_nothing_by_itself_so_the_model_is_asked_for_at_once() {
        let lazy = r#"{"server":{"lazy":true},"models":[
            {"alias":"qwen4","model":"/m/Qwen4.basalt"},
            {"alias":"qwen3","model":"/m/Qwen3.basalt"}]}"#;
        let unloaded = json!({"models":[
            {"id":"qwen4","status":{"value":"unloaded"}},
            {"id":"qwen3","status":{"value":"unloaded"}}]});
        // a restart
        let mut s = state(json!([
            {"id":"qwen4","status":{"value":"unloaded"}},
            {"id":"qwen3","status":{"value":"loaded"}}]));
        s.config = json!({"text":lazy});
        s.restart_engine("");
        let id = s.outbox.last().unwrap()["id"].clone();
        s.receive(json!({"id":id,"reply":{"ok":true,"value":{"state":"stopped"}}}));
        s.cache.remove("engine-busy");
        s.server = json!({"state":"running"});
        s.frame = unloaded.clone();
        s.drive_model();
        assert_eq!(*posts(&s).last().unwrap(), json!(["POST", "/v1/load", {"model":"qwen3"}]));
        // use this model, on an engine that is stopped
        let mut s = state(json!([]));
        s.config = json!({"text":lazy});
        s.server = json!({"state":"stopped"});
        s.frame = V::Null;
        s.use_pack(&json!({"path":"/m/Qwen3.basalt"}));
        assert_eq!(posts(&s), [json!(["POST", "/m/v1/server/start", {"lazy":true}])]);
        s.cache.remove("engine-busy");
        s.server = json!({"state":"running"});
        s.frame = unloaded;
        s.drive_model();
        assert_eq!(posts(&s)[1], json!(["POST", "/v1/load", {"model":"qwen3"}]));
    }
    #[test]
    fn a_model_the_running_engine_does_not_know_asks_for_a_restart() {
        let mut s = state(json!([{"id":"qwen4","status":{"value":"loaded"}}]));
        s.use_pack(&json!({"path":"/m/Qwen3.basalt","name":"Qwen3.8 27B"}));
        assert!(s.outbox.is_empty());
        assert_eq!(s.modal.as_deref(), Some("engine-confirm"));
        assert_eq!(s.data("engine-confirm")["op"], "restart");
        s.confirm_engine();
        assert_eq!(posts(&s), [json!(["POST", "/m/v1/server/stop"])]);
        s.cache.remove("engine-busy");
        s.server = json!({"state":"stopped"});
        s.drive_model();
        assert_eq!(posts(&s)[1], json!(["POST", "/m/v1/server/start", {"lazy":true}]));
    }
    #[test]
    fn a_restart_for_new_settings_brings_back_the_loaded_model_and_stays_on_the_page() {
        let qwen4_first = json!({"models":[
            {"id":"qwen4","status":{"value":"loaded"}},
            {"id":"qwen3","status":{"value":"unloaded"}}]});
        // qwen3 runs; or nothing does, because its settings kept it from loading, and it is asked for by name
        for (qwen3, with) in [("loaded", ""), ("failed", "qwen3")] {
            let mut s = state(json!([
                {"id":"qwen4","status":{"value":"unloaded"}},
                {"id":"qwen3","status":{"value":qwen3}}]));
            s.page = Page::Models;
            s.restart_engine(with);
            let answer = |s: &mut State, state: &str| {
                let id = s.outbox.last().unwrap()["id"].clone();
                s.receive(json!({"id":id,"reply":{"ok":true,"value":{"state":state}}}));
            };
            answer(&mut s, "stopped");
            assert_eq!(posts(&s)[1], json!(["POST", "/m/v1/server/start", {"lazy":true}]));
            answer(&mut s, "starting");
            s.server = json!({"state":"running"});
            s.frame = qwen4_first.clone();
            s.drive_model();
            assert_eq!(*posts(&s).last().unwrap(), json!(["POST", "/v1/load", {"model":"qwen3"}]));
            s.cache.remove("engine-busy");
            s.frame = json!({"models":[
                {"id":"qwen4","status":{"value":"unloaded"}},
                {"id":"qwen3","status":{"value":"loaded"}}]});
            s.drive_model();
            assert!(s.data("want-model").is_null());
            assert!(s.page == Page::Models, "no chat opens");
        }
        // the first entry was loaded: the engine starts with it by itself
        let mut s = state(json!([{"id":"qwen4","status":{"value":"loaded"}}]));
        s.restart_engine("");
        let id = s.outbox.last().unwrap()["id"].clone();
        s.receive(json!({"id":id,"reply":{"ok":true,"value":{"state":"stopped"}}}));
        s.cache.remove("engine-busy");
        s.server = json!({"state":"running"});
        s.frame = qwen4_first;
        s.drive_model();
        assert!(posts(&s).iter().all(|p| p[1] != "/v1/load"));
    }
    #[test]
    fn a_new_pack_is_planned_first_and_added_once_at_the_context_that_fits() {
        let mut s = state(json!([{"id":"qwen4","status":{"value":"loaded"}}]));
        let pack = json!({"model":"gemma","path":"/m/Gemma.basalt","name":"Gemma"});
        s.models = json!({"local":[pack],"catalog":{"models":[{"id":"gemma","maxContext":131072}]}});
        s.use_pack(&pack);
        s.use_pack(&pack);
        // no plan yet: the Manager plans the row before anything is written, once however often it is clicked
        assert_eq!(posts(&s), [json!(["POST", "/m/v1/models/fit", {"model":"gemma","pack":"/m/Gemma.basalt"}])]);
        let id = s.outbox[0]["id"].clone();
        let plan = json!({"memory":{"verdict":"fits","context":131072},"entry":{"gpu":"0","max-context":131072}});
        s.receive(json!({"id":id,"reply":{"ok":true,"value":plan}}));
        let put = &s.outbox[1]["args"];
        assert_eq!(put[1], "/m/v1/config");
        assert_eq!(s.outbox.len(), 2);
        let added = crate::entry::config(text(&put[2]["text"])).unwrap()["models"][2].clone();
        assert_eq!(added, json!({"gpu":"0","max-context":131072,"model":"/m/Gemma.basalt","alias":"gemma"}));
        // a pack the Manager cannot plan (no catalog model) is added at once, with the engine default written out
        let mut s = state(json!([{"id":"qwen4","status":{"value":"loaded"}}]));
        s.use_pack(&json!({"path":"/m/Other.basalt","file":"Other.basalt"}));
        assert_eq!(posts(&s)[0][0], "PUT");
        let cfg = crate::entry::config(text(&posts(&s)[0][2]["text"])).unwrap();
        assert_eq!(cfg["models"][2]["max-context"], 8192);
    }
    #[test]
    fn a_pack_added_while_the_file_changed_is_added_again_to_the_file_as_it_is_now() {
        let mut s = state(json!([{"id":"qwen4","status":{"value":"loaded"}}]));
        s.config["revision"] = json!("r1");
        s.use_pack(&json!({"path":"/m/Other.basalt","file":"Other.basalt"}));
        let put = s.outbox.last().unwrap().clone();
        assert_eq!(put["args"][2]["revision"], "r1");
        s.receive(json!({"id":put["id"],"reply":{"ok":false,"error":basalt_common::CONFIG_CHANGED}}));
        assert!(s.error.is_empty(), "{}", s.error);
        let read = s.outbox.last().unwrap().clone();
        assert_eq!(read["args"], json!(["GET", "/m/v1/config"]));
        let by_hand = r#"{"engine":{"port":9},"models":[{"alias":"mine","model":"/m/Mine.basalt"}]}"#;
        s.receive(json!({"id":read["id"],"reply":{"ok":true,"value":{"text":by_hand,"revision":"r2"}}}));
        let again = s.outbox.last().unwrap().clone();
        assert_eq!(again["args"][0], "PUT");
        assert_eq!(again["args"][2]["revision"], "r2");
        let cfg = crate::entry::config(text(&again["args"][2]["text"])).unwrap();
        assert_eq!(cfg["engine"]["port"], 9, "the hand edit stays");
        assert_eq!(cfg["models"][0]["alias"], "mine");
        assert_eq!(cfg["models"][1]["model"], "/m/Other.basalt", "and the pack is added to it");
        s.receive(json!({"id":again["id"],"reply":{"ok":true,"value":{"kept":"1","revision":"r3"}}}));
        assert_eq!(s.config["revision"], "r3");
        assert!(s.error.is_empty());
        // a second refusal is told, not tried a third time
        let mut s = state(json!([{"id":"qwen4","status":{"value":"loaded"}}]));
        s.use_pack(&json!({"path":"/m/Other.basalt","file":"Other.basalt"}));
        let refused = |s: &mut State| {
            let id = s.outbox.last().unwrap()["id"].clone();
            s.receive(json!({"id":id,"reply":{"ok":false,"error":basalt_common::CONFIG_CHANGED}}));
        };
        refused(&mut s);
        let read = s.outbox.last().unwrap().clone();
        s.receive(json!({"id":read["id"],"reply":{"ok":true,"value":{"text":"{\"models\":[]}","revision":"r2"}}}));
        let puts = |s: &State| s.outbox.iter().filter(|q| q["args"][0] == "PUT").count();
        let count = puts(&s);
        refused(&mut s);
        assert_eq!(puts(&s), count);
        assert_eq!(s.error, "The config file changed on disk again, so nothing was saved. Try once more.");
    }
}

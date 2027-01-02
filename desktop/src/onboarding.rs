use crate::state::*;
use Page::*;
use basalt_common::packs;
use serde_json::{Value as V, json};

#[derive(Default)]
pub struct Setup {
    pub found: V,
    pub return_page: Option<Page>,
    discovery_revision: u64,
    pub searching: bool,
    pub busy: bool,
    pub host: String,
    pub port: u16,
    pub name: String,
    pub manual: bool,
    pub progress_id: u64,
    pub steps: Vec<V>,
    pub paired: V,
    pub machine: V,
    pub choices: V,
    pub pick: usize,
    pub progress: V,
    progress_revision: u64,
    pub release: V,
    pub files: V,
    pub demo: crate::demo::Demo,
    pub ready: bool,
    pub rechecking: bool,
    choice_revision: u64,
    /// The engine is being installed behind the checking page, before the recommendation is asked for.
    engine_first: bool,
}
pub const ASK: &str = "Explain why basalt forms hexagonal columns, in two short sentences.";
pub const CODES: [&str; 3] = ["code0", "code1", "code2"];
impl Setup {
    pub fn report(&mut self, v: &V) {
        if v["progressId"].as_u64() != Some(self.progress_id) || !self.busy {
            return;
        }
        for name in list(&v["plan"]) {
            if !self.steps.iter().any(|x| x["step"] == *name) {
                self.steps.push(json!({"step":name}));
            }
        }
        if let Some(step) = self.steps.iter_mut().find(|x| x["step"] == v["step"]) {
            *step = v.clone()
        } else {
            self.steps.push(v.clone())
        }
    }
    pub fn choice(&self) -> &V {
        &self.choices["setups"][self.pick]
    }
    pub fn card(&self) -> &str {
        let id = self.choice()["entry"]["gpu"].to_string();
        let first = id.trim_matches('"').split(',').next().unwrap_or_default();
        let gpus = list(&self.machine["gpus"]);
        let gpu = gpus
            .iter()
            .find(|g| g["index"] == first || first.parse::<u64>().is_ok_and(|n| g["index"] == n))
            .or_else(|| gpus.first());
        gpu.map(|g| {
            text(&g["name"])
                .trim_start_matches("NVIDIA ")
                .trim_start_matches("GeForce ")
                .trim_end_matches(" Workstation Edition")
                .trim_end_matches(" Blackwell")
        })
        .unwrap_or("GPU")
    }
    /// No setup starts, and one would without the other programs on the card: the GB they hold.
    pub fn in_use_gib(&self) -> Option<u64> {
        let setups = list(&self.choices["setups"]);
        setups.iter().all(|c| c["fit"] == "no").then(|| setups.iter().find_map(|c| c["in_use_gib"].as_u64())).flatten()
    }
    pub fn cuda_bytes(&self) -> f64 {
        match (text(&self.machine["os"]), text(&self.machine["arch"])) {
            ("linux", "x64") => 838_952_932.,
            ("linux", "arm64") => 1_084_803_912.,
            ("windows", "x64") => 403_672_823.,
            ("windows", "arm64") => 279_913_616.,
            _ => 0.,
        }
    }
}
impl State {
    pub fn discover(&mut self) {
        self.page = Machines;
        self.setup.searching = true;
        self.setup.discovery_revision += 1;
        let revision = self.setup.discovery_revision;
        self.request("machines:discover", json!([]), move |s, r| {
            if s.setup.discovery_revision != revision {
                return;
            }
            s.setup.searching = false;
            match r {
                Ok(v) => s.setup.found = v,
                Err(e) if s.page == Machines => s.error = format!("Could not look: {e}"),
                Err(_) => {}
            }
        });
    }
    pub fn address(&mut self) {
        let addr = self.field("address").trim();
        if addr.is_empty() {
            self.error = "Type the computer's address.".into();
            return;
        }
        let (host, port) = addr
            .rsplit_once(':')
            .filter(|(h, _)| !h.is_empty() && (!h.contains(':') || h.ends_with(']')))
            .and_then(|(h, p)| p.parse::<u16>().ok().filter(|n| *n != 0).map(|n| (h, n)))
            .unwrap_or((addr, 7443));
        self.setup.host = host.to_owned();
        self.setup.port = port;
        self.setup.name = self.setup.host.clone();
        self.setup.manual = true;
        self.go(Pair);
    }
    pub fn found(&mut self, m: &V) {
        self.setup.host = text(&m["host"]).into();
        self.setup.name = text(&m["name"]).into();
        self.setup.port = m["port"].as_u64().unwrap_or(7443) as u16;
        self.setup.manual = false;
        self.go(Pair);
    }
    pub fn code(&mut self, i: usize, raw: &str) {
        let clean: String =
            raw.chars().filter(char::is_ascii_alphanumeric).take(9).map(|c| c.to_ascii_uppercase()).collect();
        if clean.len() > 3 {
            for (j, k) in CODES.iter().enumerate() {
                self.fields.insert(k, clean.chars().skip(j * 3).take(3).collect());
            }
            self.focus = Some(CODES[(clean.len() / 3).min(2)]);
        } else {
            if clean.len() == 3 && i < 2 {
                self.focus = Some(CODES[i + 1]);
            }
            self.fields.insert(CODES[i], clean);
        }
    }
    pub fn pair(&mut self) {
        if self.setup.busy {
            return;
        }
        let code = CODES.map(|k| self.field(k)).join("");
        if code.len() != 9 {
            self.error = "The code has nine letters and digits, in three groups.".into();
            return;
        }
        self.setup.busy = true;
        self.error.clear();
        self.request("pair:lan", json!([self.setup.host, self.setup.port, code]), |s, r| {
            s.setup.busy = false;
            match r {
                Ok(m) => {
                    s.setup.paired = m;
                    s.go(Paired)
                }
                Err(e) => s.error = e,
            }
        });
    }
    pub fn install(&mut self) {
        if self.setup.busy {
            return;
        }
        let target = self.field("target").trim().to_owned();
        if target.is_empty() || target.ends_with('@') || target.starts_with('@') || target.contains(char::is_whitespace)
        {
            self.error = "Type the computer as host or user@host, such as server.local.".into();
            self.focus = Some("target");
            return;
        }
        let args = self.field("options").split_whitespace().map(str::to_owned).collect::<Vec<_>>();
        self.go(Install);
        self.setup.busy = true;
        self.setup.paired = V::Null;
        self.setup.steps = vec![json!({"step":"Detect the system"}), json!({"step":"Find the bundled Manager"})];
        self.setup.progress_id += 1;
        self.request("pair:ssh", json!([target, args, self.setup.progress_id]), |s, r| {
            s.setup.busy = false;
            match r {
                Ok(v) => {
                    s.setup.paired = v;
                    for step in &mut s.setup.steps {
                        step["done"] = json!(true);
                    }
                }
                Err(e) => {
                    s.error = e;
                    for step in &mut s.setup.steps {
                        if step["done"] == false {
                            step["failed"] = json!(true)
                        }
                    }
                }
            }
        });
    }
    pub fn inspect_machine(&mut self) {
        self.go(Checking);
        self.setup.choice_revision += 1;
        self.setup.ready = false;
        self.setup.choices = V::Null;
        self.setup.release = V::Null;
        self.get("/m/v1/machine", |s, v| {
            s.setup.machine = v;
            if s.page != Checking {
                return;
            }
            if matches!(text(&s.setup.progress["state"]), "running" | "failed" | "done") {
                s.go(Progress);
                return;
            }
            if list(&s.setup.machine["gpus"]).is_empty() || !list(&s.setup.machine["blockers"]).is_empty() {
                s.go(Welcome);
                return;
            }
            // The recommendation comes from the engine's own plans, so the engine is installed first, behind this page.
            if s.engine["active"].is_null() {
                s.setup.engine_first = true;
                s.start_setup(true);
            } else {
                s.recommendation_choices();
            }
        });
    }
    /// The engine is there: ask for the recommendation (the engine plans it) and the models, then show it.
    fn recommendation_choices(&mut self) {
        self.get("/m/v1/recommend", |s, v| {
            s.setup.choices = v;
            s.get("/m/v1/models", |s, v| {
                s.models = v;
                if s.page == Checking {
                    s.choose(0)
                }
            });
        });
    }
    /// The engine installed behind the checking page finished or failed.
    fn engine_first_update(&mut self) {
        let p = &self.setup.progress;
        if p["engine_only"] != true {
            return;
        }
        match text(&p["state"]) {
            "done" => {
                self.setup.engine_first = false;
                self.setup.progress = json!({"state":"idle","lanes":[]});
                self.get("/m/v1/engine", |s, v| {
                    s.engine = v;
                    if s.page == Checking {
                        s.recommendation_choices()
                    }
                });
            }
            "failed" => {
                self.setup.engine_first = false;
                let why = text(&p["error"]).to_owned();
                self.setup.progress = json!({"state":"idle","lanes":[]});
                self.error = if why.is_empty() { "The engine could not be installed.".into() } else { why };
            }
            _ => {}
        }
    }
    pub fn catalog(&self, id: &str) -> &V {
        list(&self.models["catalog"]["models"]).iter().find(|m| m["id"] == id).unwrap_or(&V::Null)
    }
    pub fn local_pack(&self, id: &str) -> Option<&V> {
        let mut matches = list(&self.models["local"]).iter().filter(|p| p["model"] == id);
        let first = matches.next()?;
        if let Some(path) = self.loaded_pack()
            && let Some(active) = matches.find(|p| p["path"] == path)
        {
            return Some(active);
        }
        Some(first)
    }
    /// The chosen setup's version on the machine: the pack of its model with the setup's file name.
    pub fn setup_pack(&self) -> Option<&V> {
        let (id, file) = (&self.setup.choice()["model"], &self.setup.choice()["file"]);
        list(&self.models["local"]).iter().find(|p| p["model"] == *id && p["file"] == *file)
    }
    pub fn choose(&mut self, index: usize) {
        let choice = &self.setup.choices["setups"][index];
        if choice["fit"] == "no" {
            if self.page == Checking {
                self.setup.ready = true;
                self.go(if self.setup.in_use_gib().is_some() { Welcome } else { Choose });
                return;
            }
            self.error = format!("{} does not fit: {}", text(&choice["model"]), text(&choice["fit_note"]));
            return;
        }
        self.setup.choice_revision += 1;
        let revision = self.setup.choice_revision;
        self.setup.pick = index;
        self.setup.files = V::Null;
        self.go(Welcome);
        let id = text(&self.setup.choice()["model"]);
        let repo = text(&self.catalog(id)["repo"]);
        if self.setup_pack().is_some() || repo.is_empty() {
            self.setup.ready = true;
            return;
        }
        let path = format!("/m/v1/models/files?repo={}", encode(repo));
        self.setup.ready = false;
        self.request("manager:request", json!(["GET", path]), move |s, r| {
            if revision != s.setup.choice_revision || !matches!(s.page, Welcome | Choose) {
                return;
            }
            match r {
                Ok(v) => {
                    s.setup.files = v;
                    s.setup.ready = true
                }
                Err(e) => s.error = e,
            }
        });
    }
    /// What the chosen setup still has to download, in bytes: the model's pack, the engine, and NVIDIA's libraries. The
    /// recommendation page adds them up and says which is which, so its figure agrees with the model list's pack size.
    pub fn download_parts(&self) -> (f64, f64, f64) {
        let file = text(&self.setup.choice()["file"]);
        let engine = number(&self.setup.release["pick"]["size"]);
        let libraries = if self.engine["cuda"] != true { self.setup.cuda_bytes() } else { 0. };
        let mut model = 0.;
        if self.setup_pack().is_none()
            && let Some(f) = list(&self.setup.files).iter().find(|f| packs::local_name(text(&f["file"])) == Some(file))
            && let Some(name) = packs::local_name(text(&f["file"]))
        {
            let done =
                list(&self.models["paused"]).iter().find(|p| p["file"] == name).map_or(0., |p| number(&p["done"]));
            model = (number(&f["size"]) - done).max(0.);
        }
        (model, engine, libraries)
    }
    pub fn download_bytes(&self) -> f64 {
        let (model, engine, libraries) = self.download_parts();
        model + engine + libraries
    }
    pub fn start_setup(&mut self, engine_only: bool) {
        if self.setup.busy {
            return;
        }
        self.setup.busy = true;
        self.error.clear();
        let body = if engine_only { json!({"engine_only":true}) } else { json!({"setup":self.setup.pick}) };
        // A streamed update may overtake the POST snapshot, including a fully cached setup.
        let revision = self.setup.progress_revision;
        self.request("manager:request", json!(["POST", "/m/v1/setup", body]), move |s, r| {
            s.setup.busy = false;
            match r {
                Ok(v) if s.setup.progress_revision == revision => s.setup_update(v),
                Ok(_) => {}
                Err(e) => s.error = e,
            }
        });
    }
    pub fn setup_update(&mut self, v: V) {
        self.setup.progress_revision += 1;
        self.setup.progress = v;
        if self.page == Checking && self.setup.engine_first {
            self.engine_first_update();
        }
        if matches!(self.page, Welcome | Choose | Progress) && self.setup.progress["state"] != "idle" {
            self.page = Progress;
        }
    }
    pub fn advance(&mut self) {
        match self.page {
            Address => self.address(),
            Ssh => self.install(),
            Pair => self.pair(),
            Paired | Install if self.setup.paired.is_object() => self.select(self.setup.paired.clone()),
            Welcome
                if self.setup.ready
                    && self.blocker().is_none()
                    && !self.setup.choice().is_null()
                    && self.setup.choice()["fit"] != "no" =>
            {
                self.start_setup(false)
            }
            Progress if self.setup.progress["state"] == "done" => {
                if self.setup.progress["engine_only"] == true {
                    self.go(Models)
                } else {
                    self.go(Ready);
                    self.demo()
                }
            }
            Progress if self.setup.progress["state"] == "failed" => {
                self.start_setup(self.setup.progress["engine_only"] == true)
            }
            Checking if self.modal.as_deref() == Some("update-stop") => self.stop_for_update(),
            Ready => {
                self.stop_demo();
                self.go(Chat)
            }
            _ => {}
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_card_in_use_is_said_first_instead_of_a_list_of_models_that_do_not_fit() {
        let opened = |setups: V| {
            let mut s = State::default();
            s.page = Checking;
            s.setup.choices = json!({"setups":setups});
            s.choose(0);
            (s.page, s.setup.in_use_gib())
        };
        let busy = json!({"model":"a","fit":"no","in_use_gib":28});
        let large = json!({"model":"b","fit":"no","in_use_gib":null});
        assert_eq!(opened(json!([large, busy])), (Welcome, Some(28)));
        assert_eq!(opened(json!([large])), (Choose, None));
        // one that starts is offered, whatever the others miss
        let mut s = State::default();
        s.setup.choices = json!({"setups":[{"model":"c","fit":"vram"}, busy]});
        assert_eq!(s.setup.in_use_gib(), None);
    }
    #[test]
    fn retry_retains_selection_and_a_late_snapshot_cannot_rewind_the_stream() {
        let mut s = State::default();
        s.page = Progress;
        s.setup.pick = 3;
        s.setup.progress = json!({"state":"failed"});
        s.advance();
        s.advance();
        assert_eq!(s.outbox.len(), 1);
        assert_eq!(s.outbox[0]["args"][2], json!({"setup":3}));
        s.setup_update(json!({"state":"done"}));
        s.receive(json!({"id":1,"reply":{"ok":true,"value":{"state":"running"}}}));
        assert_eq!(s.setup.progress["state"], "done");
        assert!(!s.setup.busy);
        assert_eq!(s.page, Progress);
    }
    #[test]
    fn the_engine_installs_before_the_recommendation_is_asked_for() {
        let mut s = State::default();
        s.page = Checking;
        s.engine = json!({"active": null});
        s.setup.engine_first = true;
        s.start_setup(true);
        assert_eq!(s.outbox[0]["args"][2], json!({"engine_only":true}));
        s.receive(json!({"id":1,"reply":{"ok":true,"value":{"state":"running","engine_only":true,"lanes":[]}}}));
        s.setup_update(json!({"state":"running","engine_only":true,"lanes":[]}));
        assert_eq!(s.page, Checking, "the checking page stays behind the install");
        assert_eq!(s.outbox.len(), 1, "no recommendation while the engine installs");
        s.setup_update(json!({"state":"done","engine_only":true,"lanes":[]}));
        assert_eq!(s.outbox[1]["args"], json!(["GET", "/m/v1/engine"]));
        s.receive(json!({"id":2,"reply":{"ok":true,"value":{"active":"v1"}}}));
        assert_eq!(s.outbox[2]["args"], json!(["GET", "/m/v1/recommend"]));
        assert_eq!(s.page, Checking);
    }
    #[test]
    fn a_failed_engine_install_shows_its_error_on_the_checking_page() {
        let mut s = State::default();
        s.page = Checking;
        s.setup.engine_first = true;
        s.setup_update(json!({"state":"failed","engine_only":true,"error":"no engine release runs on this machine"}));
        assert_eq!(s.error, "no engine release runs on this machine");
        assert_eq!(s.page, Checking);
        assert_eq!(s.outbox.len(), 0);
    }
    #[test]
    fn code_and_port() {
        let mut s = State::default();
        s.fields.insert("address", "box.local:18000".into());
        s.address();
        s.code(1, "tg3-5tl m57");
        s.pair();
        assert_eq!(s.outbox[0]["args"], json!(["box.local", 18000, "TG35TLM57"]));
    }
    #[test]
    fn engine_only_has_no_model_and_opens_models() {
        let mut s = State::default();
        s.go(Welcome);
        s.start_setup(true);
        assert_eq!(s.outbox[0]["args"][2], json!({"engine_only":true}));
        s.receive(json!({"id":1,"reply":{"ok":true,"value":{"state":"done","engine_only":true}}}));
        assert_eq!(s.page, Progress);
        s.advance();
        assert_eq!(s.page, Models);
        assert!(s.outbox.iter().all(|m| m["args"][0] == "GET" || m["id"] == 1));
    }
    #[test]
    fn counts_the_setups_own_version_and_its_partial_bytes() {
        let mut s = State::default();
        s.setup.choices = json!({"setups":[{"model":"Q","file":"Q-NVFP4.basalt"}]});
        s.setup.files = json!([
            {"file":"v/A-NVFP4.basalt","size":7_000_000_000u64},
            {"file":"nvfp4/Q-F8.basalt","size":30_000_000_000u64},
            {"file":"v/Q-NVFP4.basalt","size":18_000_000_000u64}
        ]);
        s.engine = json!({"cuda":true});
        assert_eq!(s.download_bytes(), 18_000_000_000.);
        s.models = json!({"paused":[{"file":"Q-NVFP4.basalt","done":3_000_000_000u64}]});
        assert_eq!(s.download_bytes(), 15_000_000_000.);
        // another version of the model on the machine is not the setup's: it still downloads
        s.models["local"] = json!([{"model":"Q","file":"Q-F8.basalt","path":"/m/Q-F8.basalt"}]);
        assert_eq!(s.download_bytes(), 15_000_000_000.);
        s.models["local"] = json!([{"model":"Q","file":"Q-NVFP4.basalt","path":"/m/Q-NVFP4.basalt"}]);
        assert_eq!(s.download_bytes(), 0.);
    }
}

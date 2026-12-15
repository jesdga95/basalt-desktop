use crate::state::*;
use Page::*;
use serde_json::{Value as V, json};
use std::time::Instant;

#[derive(Default)]
pub struct Setup {
    pub found: V,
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
    pub demo_id: String,
    pub demo_rate: f64,
    pub demo_text: String,
    pub demo_active: bool,
    pub first_token: Option<Instant>,
    pub demo_turns: Vec<V>,
    pub ready: bool,
    pub rechecking: bool,
    choice_revision: u64,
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
    pub fn cuda_bytes(&self) -> f64 {
        match (text(&self.machine["os"]), text(&self.machine["arch"])) {
            ("linux", "x64") => 838_952_932.,
            ("linux", "arm64") => 1_084_803_912.,
            ("windows", "x64") => 403_672_823.,
            _ => 0.,
        }
    }
}
pub fn pick_file<'a>(files: &'a V, model: &str) -> Option<&'a V> {
    let all = list(files);
    let mine = |f: &&V| text(&f["file"]).to_lowercase().starts_with(&model.to_lowercase());
    let nv = |f: &&V| text(&f["file"]).to_lowercase().contains("nvfp4");
    all.iter()
        .filter(mine)
        .find(nv)
        .or_else(|| all.iter().find(mine))
        .or_else(|| all.iter().find(nv))
        .or_else(|| all.first())
}
impl State {
    pub fn discover(&mut self) {
        self.page = Machines;
        self.setup.searching = true;
        self.request("machines:discover", json!([]), |s, r| {
            s.setup.searching = false;
            match r {
                Ok(v) => s.setup.found = v,
                Err(e) => s.error = format!("Could not look: {e}"),
            }
        });
    }
    pub fn address(&mut self) {
        let addr = self.field("address").trim();
        if addr.is_empty() {
            self.error = "Type the PC's address.".into();
            return;
        }
        let (host, port) =
            addr.rsplit_once(':').and_then(|(h, p)| p.parse::<u16>().ok().map(|n| (h, n))).unwrap_or((addr, 7443));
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
        let host = self.field("host").trim();
        if host.is_empty() {
            self.error = "Type the PC's host, such as server.local.".into();
            self.focus = Some("host");
            return;
        }
        let user = self.field("user").trim();
        let target = if user.is_empty() { host.to_owned() } else { format!("{user}@{host}") };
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
            s.get("/m/v1/recommend", |s, v| {
                s.setup.choices = v;
                s.get("/m/v1/models", |s, v| {
                    s.models = v;
                    if s.page != Checking {
                        return;
                    }
                    if s.engine["active"].is_null() {
                        s.get("/m/v1/engine/releases", |s, v| {
                            s.setup.release =
                                list(&v).iter().find(|r| r["pick"].is_object()).cloned().unwrap_or_default();
                            if s.page == Checking {
                                s.choose(0)
                            }
                        });
                    } else {
                        s.choose(0)
                    }
                });
            });
        });
    }
    pub fn catalog(&self, id: &str) -> &V {
        list(&self.models["catalog"]["models"]).iter().find(|m| m["id"] == id).unwrap_or(&V::Null)
    }
    pub fn local_pack(&self, id: &str) -> Option<&V> {
        list(&self.models["local"]).iter().find(|p| p["model"] == id)
    }
    pub fn choose(&mut self, index: usize) {
        let choice = &self.setup.choices["setups"][index];
        if choice["fit"] == "no" {
            if self.page == Checking {
                self.setup.ready = true;
                self.go(Choose);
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
        if self.local_pack(id).is_some() || repo.is_empty() {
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
    pub fn download_bytes(&self) -> f64 {
        let id = text(&self.setup.choice()["model"]);
        let mut n = number(&self.setup.release["pick"]["size"]);
        if self.engine["cuda"] != true {
            n += self.setup.cuda_bytes()
        }
        if self.local_pack(id).is_none()
            && let Some(f) = pick_file(&self.setup.files, id)
        {
            let done =
                list(&self.models["paused"]).iter().find(|p| p["file"] == f["file"]).map_or(0., |p| number(&p["done"]));
            n += (number(&f["size"]) - done).max(0.);
        }
        n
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
            Ready => {
                self.stop_demo();
                self.go(Chat)
            }
            _ => {}
        }
    }
    pub fn demo(&mut self) {
        if self.setup.demo_active {
            return;
        }
        self.setup.demo_active = true;
        self.setup.demo_text.clear();
        self.setup.first_token = None;
        self.setup.demo_rate = 0.;
        self.setup.demo_turns.clear();
        self.request("agent:request", json!(["POST","/a/v1/chats",{"ephemeral":true}]), |s, r| match r {
            Ok(v) => {
                s.setup.demo_id = text(&v["id"]).into();
                if s.page != Ready {
                    s.stop_demo();
                    return;
                }
                let route = format!("/a/v1/chats/{}/send", s.setup.demo_id);
                let args = json!(["POST",route,{"text":ASK,"agent":"none","think":"off","model":s.model()},true]);
                s.request("agent:request", args, |s, r| {
                    if let Err(e) = r {
                        s.setup.demo_text = e;
                        s.stop_demo()
                    }
                });
            }
            Err(e) => {
                s.setup.demo_active = false;
                s.setup.demo_text = e
            }
        });
    }
    pub fn stop_demo(&mut self) {
        let id = std::mem::take(&mut self.setup.demo_id);
        if !id.is_empty() {
            let path = format!("/a/v1/chats/{id}");
            if self.setup.demo_active {
                self.post(&format!("{path}/stop"), json!({}), move |s, _| {
                    s.call("agent:request", json!(["DELETE", path]), |_, _| {})
                })
            } else {
                self.call("agent:request", json!(["DELETE", path]), |_, _| {})
            }
        }
        self.setup.demo_active = false;
    }
}
#[cfg(test)]
mod tests {
    use super::*;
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
    fn prefers_the_models_own_pack_and_counts_partial_bytes() {
        let mut s = State::default();
        s.setup.choices = json!({"setups":[{"model":"Q"}]});
        s.setup.files = json!([{"file":"A-NVFP4","size":50},{"file":"Q","size":30},{"file":"Q-NVFP4","size":20}]);
        s.models = json!({"paused":[{"file":"Q-NVFP4","done":3}]});
        assert_eq!(s.download_bytes(), 17.);
    }
}

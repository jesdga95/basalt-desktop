use crate::{entry::config, state::*};
use basalt_common::packs;
use serde_json::{Value as V, json};
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

const MAX_AGE: Duration = Duration::from_secs(600);

#[derive(PartialEq)]
struct CardMemory {
    index: u64,
    name: String,
    total: u64,
    other: u64,
    unknown: bool,
}
impl CardMemory {
    fn shape(&self) -> (u64, &str, u64, bool) {
        (self.index, &self.name, self.total, self.unknown)
    }
}
#[derive(Default, PartialEq)]
struct Memory {
    ram: u64,
    available: u64,
    cards: Vec<CardMemory>,
}
impl Memory {
    fn read(hw: &V, running: bool) -> Self {
        let mib = |v: &V| v.as_u64().unwrap_or_default();
        let ram = mib(&hw["ram_total_mib"]);
        let cards = list(&hw["gpus"])
            .iter()
            .map(|g| {
                let unknown = running && g["engine_usage_unknown"] == true;
                let held = if running && !unknown { mib(&g["engine_mib"]) } else { 0 };
                CardMemory {
                    index: mib(&g["index"]),
                    name: text(&g["name"]).to_owned(),
                    total: mib(&g["vram_mib"]),
                    other: mib(&g["used_mib"]).saturating_sub(held),
                    unknown,
                }
            })
            .collect();
        Self { ram, available: ram.saturating_sub(mib(&hw["ram_used_mib"])), cards }
    }
    /// Cards or RAM came, went or changed size: every plan may change.
    fn moved(&self, other: &Self) -> bool {
        self.ram != other.ram
            || self.cards.len() != other.cards.len()
            || self.cards.iter().zip(&other.cards).any(|(a, b)| a.shape() != b.shape())
    }
    // Free memory moves all the time, and measuring moves it too. It matters only where it crosses
    // what a plan needs. Compare to the start of the sweep so small changes accumulate.
    fn flips(&self, other: &Self, answers: &HashMap<String, V>) -> bool {
        if self == other {
            return false;
        }
        answers.values().any(|answer| {
            let memory = &answer["memory"];
            let fits = |mib: u64, bytes: u64| mib.saturating_mul(1 << 20) >= bytes;
            if let Some(total) = memory["host"]["total"].as_u64()
                && fits(self.available, total) != fits(other.available, total)
            {
                return true;
            }
            list(&memory["cards"]).iter().any(|card| {
                let smi = list(&answer["cards"])
                    .iter()
                    .find(|c| c["visible"] == card["visible"])
                    .and_then(|c| c["smi"].as_u64());
                let (Some(index), Some(used), Some(free)) = (smi, card["used"].as_u64(), card["free"].as_u64()) else {
                    return false;
                };
                self.cards.iter().zip(&other.cards).any(|(a, b)| {
                    if a.index != index {
                        return false;
                    }
                    let delta = (a.other as i128 - b.other as i128) * (1 << 20);
                    (free >= used) != (free as i128 + delta >= used as i128)
                })
            })
        })
    }
}

#[derive(Default)]
pub struct Plans {
    pub answers: HashMap<String, V>,
    /// Rows whose answer is of the engine or memory as they were: measured again, and shown until then.
    stale: HashSet<String>,
    /// A plan was held back while the engine settled.
    held: bool,
    queue: VecDeque<String>,
    pub(crate) serial: u64,
    pub(crate) pending: bool,
    pub(crate) config_ready: bool,
    pub checking: Option<String>,
    /// Packs being added that wait for their plan, by path.
    pub(crate) adding: HashSet<String>,
    /// The plan a pack being added waited for, with its path, while its entry is written.
    pub(crate) asked: Option<(String, V)>,
    pub ranked_out: HashSet<String>,
    /// The version whose speed places a row, as it was known when the visit began, by model.
    placed: HashMap<String, String>,
    memory: Option<Memory>,
    /// The last sample taken while no plan ran.
    idle: Option<Memory>,
    started: Option<Instant>,
    visible: Vec<String>,
    pub(crate) inventory_ready: bool,
    pub(crate) waiting_frame: bool,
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

pub const DEFAULT_CONTEXT: u64 = 8192;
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
        "ram" if packs::reads_ssd(v) => format!("Reads from SSD · {ctx} context"),
        "ram" => format!("Experts in RAM · {ctx} context"),
        "no" => "Doesn’t fit".into(),
        _ => "No fit preview".into(),
    }
}
/// A running process may still own some of the memory a restart would release.
/// Keep the original rejection for the details and never turn uncertainty into a pass.
pub fn restart_warning(plan: &V) -> Option<&'static str> {
    let m = &plan["memory"];
    let info = &plan["restart"];
    if m["verdict"] != "no" || !text(&plan["error"]).is_empty() || !info.is_object() {
        return None;
    }
    let cards = list(&m["cards"]);
    let host = &m["host"];
    let unknown = list(&info["unknown_vram"]);
    let unmeasured = |card: &V| {
        let smi = list(&plan["cards"]).iter().find(|c| c["visible"] == card["visible"]).map(|c| &c["smi"]);
        unknown.contains(smi.filter(|v| v.is_number()).unwrap_or(&card["device"]))
    };
    // This is the mandatory startup allocation, not the elastic ceiling or the expert cache.
    // A peer cannot release memory on the main card.
    let floor = |c: &V| {
        ["weights", "workspace", "runtime", "vision", "reserve"].iter().map(|k| number(&c[*k])).sum::<f64>()
            + number(&c["kv"]["bytes"])
    };
    // Split placements redistribute layers and KV when any participating GPU frees memory.
    let redistributes = cards.iter().any(|c| c["role"] == "split") && cards.iter().any(unmeasured);
    let impossible = if redistributes {
        let capacity = |c: &V| {
            let total = number(&c["total"]);
            if unmeasured(c) { total } else { c["free"].as_f64().unwrap_or(total).min(total) }
        };
        cards.iter().all(|c| number(&c["total"]) > 0.)
            && cards.iter().map(floor).sum::<f64>() > cards.iter().map(capacity).sum::<f64>()
    } else {
        cards.iter().any(|c| {
            (number(&c["total"]) > 0. && floor(c) > number(&c["total"]))
                || (c["role"] == "main" && !unmeasured(c) && c["free"].is_number() && floor(c) > number(&c["free"]))
        })
    };
    if impossible
        || (number(&info["ram_total_mib"]) > 0. && number(&host["total"]) > number(&info["ram_total_mib"]) * 1048576.)
    {
        return None;
    }
    let gpu = cards.iter().any(|c| c["role"] != "peer" && unmeasured(c));
    let ram = info["ram_reclaimed"] == false
        && host["available"].is_number()
        && number(&host["total"]) > number(&host["available"]);
    match (gpu, ram) {
        (true, true) => Some("The estimate cannot count the VRAM and RAM the running engine may release."),
        (true, false) => Some("The estimate cannot count the VRAM the running engine may release."),
        (false, true) => Some("The estimate uses currently free RAM, before the running engine stops."),
        _ => None,
    }
}

pub fn rejected(plan: &V) -> bool {
    plan["memory"]["verdict"] == "no" && restart_warning(plan).is_none()
}
/// How many cards would hold a pack whose own settings give it one, where it does not fit: `across` is the Manager's
/// plan of the pack without those settings.
pub fn fits_on_more(plan: &V) -> Option<usize> {
    let across = &plan["across"]["memory"];
    let cards = list(&across["cards"]).len();
    (rejected(plan) && matches!(text(&across["verdict"]), "fits" | "ram") && cards > 1).then_some(cards)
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
    /// Resolve only on the server. The desktop may use another operating system.
    pub fn inventory_path<'a>(&'a self, entry: &'a V) -> Option<&'a str> {
        let raw = entry["model"].as_str()?;
        Some(self.models["configured"][raw].as_str().unwrap_or(raw))
    }
    /// Explicit live status takes precedence over a remembered model name.
    pub fn running_pack(&self) -> Option<String> {
        if self.plans.waiting_frame
            || self.stream_failed
            || self.server["state"] != "running"
            || matches!(text(&self.frame["live"]["state"]), "asleep" | "starting" | "loading" | "stopped")
        {
            return None;
        }
        if let Some(models) = self.frame["models"].as_array() {
            let active = models.iter().find(|m| m["status"]["value"] == "loaded")?;
            if active["asleep"] == true {
                return None;
            }
        }
        self.loaded_pack()
    }
    pub fn is_running(&self, id: &str) -> bool {
        self.running_pack().is_some_and(|path| self.local_pack(id).is_some_and(|p| p["path"] == path))
    }

    /// The engine starts, stops or loads a model, or the app asked it to start with one: memory moves until it has.
    fn settling(&self) -> bool {
        matches!(text(&self.server["state"]), "starting" | "stopping")
            || matches!(text(&self.frame["live"]["state"]), "loading" | "starting")
            || list(&self.frame["models"]).iter().any(|m| m["status"]["value"] == "loading")
            || !self.loading_model().is_empty()
            || !self.data("want-model").is_null() && self.data("want-started") == true
    }
    pub(crate) fn fit_hardware(&mut self, hw: V) {
        let memory = Memory::read(&hw, self.server["state"] == "running");
        self.hardware = hw;
        // What the memory settles to is measured once the engine has settled.
        if self.settling() {
            self.plans.idle = None;
            return;
        }
        if std::mem::take(&mut self.plans.held) {
            self.plan_models();
        }
        let Some(start) = &self.plans.memory else {
            self.plans.memory = Some(memory);
            return;
        };
        // A plan runs the engine, which holds memory while it measures. Judge free memory only on
        // samples taken while nothing measures, and only when two in a row cross a need, since a
        // sample taken during a plan can arrive after its answer.
        let idle = std::mem::take(&mut self.plans.idle);
        let measuring = self.plans.pending || self.measuring_version() || !self.plans.adding.is_empty();
        if start.moved(&memory)
            || (!measuring
                && start.flips(&memory, &self.plans.answers)
                && idle.is_some_and(|last| start.flips(&last, &self.plans.answers)))
        {
            self.remeasure_fit();
        } else if !measuring {
            self.plans.idle = Some(memory);
        }
    }
    pub(crate) fn enter_models(&mut self) {
        // Freeze the fit contribution to sorting until the next visit.
        self.plans.ranked_out = self
            .plans
            .answers
            .iter()
            .filter(|(_, a)| rejected(a) || packs::reads_ssd(a))
            .map(|(id, _)| id.clone())
            .collect();
        let ids = list(&self.models["catalog"]["models"]).iter().map(|m| text(&m["id"]));
        self.plans.placed = ids.filter_map(|id| Some((id.to_owned(), self.row_version(id)?.to_owned()))).collect();
        self.plans.visible.clear();
        self.refresh_models();
    }
    pub(crate) fn invalidate_fit(&mut self, refresh: bool) {
        self.invalidate_versions();
        self.plans.answers.clear();
        self.plans.stale.clear();
        self.plans.held = false;
        self.plans.started = None;
        self.plans.memory = None;
        self.plans.idle = None;
        self.plans.ranked_out.clear();
        self.stop_plans();
        if self.modal.as_deref() == Some("model-fit") {
            self.modal = None;
        }
        if self.modal.as_deref() == Some("model-settings") {
            self.editor.invalidate_preview();
            if refresh {
                self.preview_model();
            }
        } else if refresh {
            self.plan_models();
        }
    }
    /// The engine or the memory moved: measure every row again. Each row keeps its answer until the new one comes, and
    /// its place until the next visit.
    pub(crate) fn remeasure_fit(&mut self) {
        self.invalidate_versions();
        self.plans.stale.extend(self.plans.answers.keys().cloned());
        self.plans.started = None;
        self.plans.memory = None;
        self.plans.idle = None;
        self.stop_plans();
        if self.modal.as_deref() == Some("model-settings") {
            self.editor.invalidate_preview();
        }
        self.resume_fit();
    }
    pub(crate) fn resume_fit(&mut self) {
        if !self.plans.inventory_ready || !self.plans.config_ready || self.plans.waiting_frame {
            return;
        }
        if self.modal.as_deref() == Some("model-settings") { self.preview_model() } else { self.plan_models() }
    }
    pub(crate) fn stop_plans(&mut self) {
        if self.plans.pending {
            self.call("manager:abort", json!([self.plans.serial]), |_, _| {});
        }
        self.plans.serial += 1;
        self.plans.pending = false;
        self.plans.queue.clear();
        self.plans.checking = None;
    }
    pub(crate) fn ambiguous_legacy_pack(&self, id: &str) -> bool {
        !self.models["configured"].is_object()
            && list(&self.models["local"]).iter().filter(|p| p["model"] == id).nth(1).is_some()
    }
    pub fn prioritize_fit(&mut self, visible: Vec<String>) {
        if self.plans.visible == visible {
            return;
        }
        self.plans.visible = visible;
        self.order_checks();
    }
    /// The rows on screen first, top to bottom, then the rest as the list places them: the fastest first. Before any
    /// speed is known, the models here go first, then the ones with the fewest versions to plan.
    fn order_checks(&mut self) {
        let mut queue = std::mem::take(&mut self.plans.queue);
        queue.make_contiguous().sort_by_cached_key(|id| {
            let position = self.plans.visible.iter().position(|v| v == id);
            let speed = std::cmp::Reverse((self.placing_speed(id) * 1000.) as i64);
            (position.is_none(), position, speed, self.local_pack(id).is_none(), self.version_count(id))
        });
        self.plans.queue = queue;
    }
    pub(crate) fn plan_models(&mut self) {
        if self.bench.started.is_some()
            || self.modal.as_deref() == Some("model-settings")
            || self.page != Page::Models
            || self.tab() == ServerTab::Storage
            || self.plans.pending
            || self.plans.waiting_frame
            || !self.plans.inventory_ready
            || !self.plans.config_ready
        {
            return;
        }
        if self.settling() {
            self.plans.held = true;
            return;
        }
        if self.plans.started.is_some_and(|t| t.elapsed() >= MAX_AGE) {
            self.plans.stale.extend(self.plans.answers.keys().cloned());
            self.plans.started = None;
        }
        // An answer of another version than the row's now is not the row's. A failed one is asked again.
        for (id, answer) in std::mem::take(&mut self.plans.answers) {
            if answer["file"].as_str().is_some_and(|f| self.sure_version(&id).is_some_and(|v| v != f)) {
                self.plans.stale.remove(&id);
                continue;
            }
            if !answer["memory"].is_object() {
                self.plans.stale.insert(id.clone());
            }
            self.plans.answers.insert(id, answer);
        }
        self.plans.started.get_or_insert_with(Instant::now);
        if self.plans.memory.is_none() && self.hardware.is_object() {
            self.plans.memory = Some(Memory::read(&self.hardware, self.server["state"] == "running"));
        }
        let mut seen = HashSet::new();
        let ids: VecDeque<_> = list(&self.models["catalog"]["models"])
            .iter()
            .filter_map(|m| {
                let id = m["id"].as_str()?;
                let current = self.plans.answers.contains_key(id) && !self.plans.stale.contains(id);
                if id.is_empty() || !seen.insert(id) || current {
                    return None;
                }
                (m["repo"].is_string() || self.local_pack(id).is_some()).then(|| id.to_owned())
            })
            .collect();
        self.plans.queue = ids;
        self.order_checks();
        self.next_plan();
    }
    fn next_plan(&mut self) {
        let id = loop {
            let Some(id) = self.plans.queue.pop_front() else {
                return;
            };
            if !self.ambiguous_legacy_pack(&id) {
                break id;
            }
            self.plans.stale.remove(&id);
            self.plans.answers.insert(id, json!({"update":"Update the Manager to check a specific model file."}));
        };
        self.plans.checking = Some(id.clone());
        let mut body = json!({"model":id,"background":true});
        if let Some(path) = self.local_pack(&id).and_then(|p| p["path"].as_str()) {
            body["pack"] = json!(path);
            if let Ok(cfg) = config(text(&self.config["text"]))
                && let Some(entry) = list(&cfg["models"])
                    .iter()
                    .filter(|e| self.inventory_path(e) == Some(path))
                    .min_by_key(|e| !text(&e["alias"]).eq_ignore_ascii_case(self.model()))
            {
                body["entry"] = entry.clone();
            }
        }
        let mut bare = body.clone();
        let configured = bare.as_object_mut().is_some_and(|b| b.remove("entry").is_some());
        self.ask_plan(body, move |s, r| {
            let plan = r.unwrap_or_else(|e| json!({"error":e}));
            let one = list(&s.hardware["gpus"]).len() > 1 && list(&plan["memory"]["cards"]).len() == 1;
            // the Manager keeps an entry on the cards it names: without the entry it says whether more would do
            if configured && one && rejected(&plan) && basalt_common::packs::in_use(&plan).is_none() {
                s.ask_plan(bare, move |s, r| {
                    let mut plan = plan;
                    plan["across"] = r.unwrap_or_default();
                    s.plan_answered(id, plan);
                });
            } else {
                s.plan_answered(id, plan);
            }
        });
    }
    /// Ask the Manager for one plan of the list. An answer that comes after the list was left is dropped.
    fn ask_plan(&mut self, body: V, then: impl FnOnce(&mut State, Result<V, String>) + 'static) {
        self.plans.serial += 1;
        self.plans.pending = true;
        let serial = self.plans.serial;
        self.request("manager:request", json!(["POST", "/m/v1/models/fit", body, serial]), move |s, r| {
            if s.page == Page::Models && s.plans.serial == serial {
                then(s, r)
            }
        });
    }
    fn plan_answered(&mut self, id: String, plan: V) {
        self.plans.pending = false;
        self.plans.checking = None;
        self.plans.stale.remove(&id);
        self.plans.answers.insert(id, plan);
        self.next_plan();
    }
    /// The community speed of a model that runs here as the runs did: they have no expert on the SSD.
    pub fn model_speed(&self, id: &str) -> f64 {
        if self.plans.answers.get(id).is_some_and(|a| rejected(a) || packs::reads_ssd(a)) {
            return 0.;
        }
        self.reference_speed(id)
    }
    /// The version a row is of whatever its plan says: the one here, or the model's only one.
    fn sure_version(&self, id: &str) -> Option<&str> {
        self.local_pack(id).and_then(|p| p["file"].as_str()).or_else(|| {
            match packs::names(self.catalog(id))?.as_slice() {
                [only] => Some(*only),
                _ => None,
            }
        })
    }
    /// The speed that places a row in the list. Plans arrive while the list is read: the version they name changes the
    /// row, but its place only on the next visit.
    pub fn placing_speed(&self, id: &str) -> f64 {
        let placed = self.sure_version(id).or_else(|| self.plans.placed.get(id).map(String::as_str));
        self.speed_of(id, placed)
    }
    /// The version a catalog row shows: the one here (the loaded one first), else the recommended one, which the row's
    /// plan or the first setup names, else the one the row's plan is of.
    pub fn row_version(&self, id: &str) -> Option<&str> {
        let plan = self.plans.answers.get(id);
        self.sure_version(id)
            .or_else(|| plan?["recommended"].as_str())
            .or_else(|| list(&self.setup.choices["setups"]).iter().find(|s| s["model"] == id)?["file"].as_str())
            .or_else(|| plan?["file"].as_str())
            .filter(|f| !f.is_empty())
    }
    /// The community speed of the row's version (its quant as the runs name it); NVFP4's until the version is known.
    pub fn reference_speed(&self, id: &str) -> f64 {
        self.speed_of(id, self.row_version(id))
    }
    fn speed_of(&self, id: &str, version: Option<&str>) -> f64 {
        let quant = version.map(packs::quant_of);
        list(&self.data("/m/v1/speeds")["speeds"])
            .iter()
            .find(|v| {
                let q = text(&v["quant"]);
                text(&v["model"]).eq_ignore_ascii_case(id)
                    && quant.as_ref().map_or(q.to_ascii_lowercase().contains("nvfp4"), |w| q.eq_ignore_ascii_case(w))
            })
            .map_or(0., |v| number(&v["tps"]))
    }
    pub fn show_fit(&mut self, id: &str) {
        if self.is_running(id) || self.plans.answers.contains_key(id) {
            self.cache.insert("fit-model".into(), json!(id));
            self.modal = Some("model-fit".into());
        }
    }
}
#[cfg(test)]
mod tests;

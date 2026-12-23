//! Whose turn it is to plan, the cards a plan was made on, and the plans kept.
use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::{CHANGED, MARGIN_MIB};
use basalt_common::packs;

/// Who waits for a plan or a stub, the first served first: a person with a dialog open on it, a row of the Models list or
/// the version picker, or the recommendation over the whole catalog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Urgency {
    Now,
    Row,
    Sweep,
}

/// A number of slots, taken in the order of `Urgency` and in turn within one. The cards have a gate of one: each plan
/// opens a context on every card it plans.
pub struct Gate(Mutex<Waiting>);

struct Waiting {
    free: usize,
    queues: [VecDeque<tokio::sync::oneshot::Sender<Turn>>; 3],
}

/// The slot is this caller's until it is dropped; the next waiter gets it then.
pub struct Turn(&'static Gate);

impl Gate {
    pub const fn new(slots: usize) -> Gate {
        Gate(Mutex::new(Waiting { free: slots, queues: [const { VecDeque::new() }; 3] }))
    }

    pub async fn turn(&'static self, u: Urgency) -> Turn {
        let rx = {
            let mut w = self.0.lock().unwrap();
            if w.free > 0 {
                w.free -= 1;
                return Turn(self);
            }
            let (tx, rx) = tokio::sync::oneshot::channel();
            w.queues[u as usize].push_back(tx);
            rx
        };
        // a waiter's sender is only dropped once its turn is sent
        rx.await.expect("the gate sends each waiter its turn")
    }

    /// How many wait, those that gave up included until their turn comes.
    #[cfg(test)]
    pub fn waiting(&self) -> usize {
        self.0.lock().unwrap().queues.iter().map(VecDeque::len).sum()
    }

    fn pass(&'static self) {
        loop {
            let tx = {
                let mut w = self.0.lock().unwrap();
                match w.queues.iter_mut().find_map(VecDeque::pop_front) {
                    Some(tx) => tx,
                    None => {
                        w.free += 1;
                        return;
                    }
                }
            };
            // a waiter that gave up (its request ended) is skipped
            match tx.send(Turn(self)) {
                Ok(()) => return,
                Err(t) => std::mem::forget(t),
            }
        }
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        self.0.pass()
    }
}

/// The cards' gate.
pub(super) static GATE: Gate = Gate::new(1);

/// Expire plans even if the hardware stream stopped updating.
pub(super) const PLAN_TTL: Duration = Duration::from_secs(600);
/// Plans kept at most; the oldest goes first.
const KEEP: usize = 512;

/// The cards as a plan sees them: each card's (nvidia-smi number, MiB) free, the running engine's memory counted free,
/// and that memory, which the plan is told to count (`--plan-reclaim-mib`): a start replaces the running engine.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cards {
    pub free: Vec<(u32, u64)>,
    pub reclaim: Vec<(u32, u64)>,
    /// The engine runs: a plan then names the memory it counts free.
    pub engine: bool,
    pub pid: Option<u32>,
    pub(super) devices: Vec<(String, u64)>,
    pub available_ram_mib: Option<u64>,
    pub ram_total_mib: Option<u64>,
    pub unknown: Vec<u32>,
}

impl Cards {
    /// From a hardware sample; the engine's memory only while it runs.
    pub fn of(hw: Option<&crate::sample::Hardware>, engine_runs: bool) -> Cards {
        let gpus = hw.map(|h| h.gpus.as_slice()).unwrap_or_default();
        let held = |g: &crate::sample::GpuNow| {
            g.engine_mib
                .filter(|&m| engine_runs && !g.engine_usage_unknown && m <= g.used_mib && g.used_mib <= g.vram_mib)
                .unwrap_or(0)
        };
        Cards {
            free: gpus
                .iter()
                .map(|g| (g.index, (g.vram_mib.saturating_sub(g.used_mib) + held(g)).min(g.vram_mib)))
                .collect(),
            reclaim: gpus.iter().filter(|g| held(g) > 0).map(|g| (g.index, held(g))).collect(),
            engine: engine_runs,
            pid: None,
            devices: gpus.iter().map(|g| (g.name.clone(), g.vram_mib)).collect(),
            ram_total_mib: hw.map(|h| h.ram_total_mib),
            available_ram_mib: hw.map(|h| h.ram_total_mib.saturating_sub(h.ram_used_mib)),
            unknown: gpus
                .iter()
                .filter(|g| engine_runs && (g.engine_usage_unknown || g.engine_mib.is_some_and(|m| held(g) != m)))
                .map(|g| g.index)
                .collect(),
        }
    }

    /// `--plan-reclaim-mib`'s value; None when the engine holds nothing.
    pub fn reclaim_flag(&self) -> Option<String> {
        (!self.reclaim.is_empty())
            .then(|| self.reclaim.iter().map(|(i, m)| format!("{i}:{m}")).collect::<Vec<_>>().join(","))
    }

    /// Whether a plan made on these cards still answers on `now`. A dialog's plan holds for the same figures only. A row
    /// or the recommendation keeps it while the free memory, which moves all the time, stays on the same side of what
    /// the plan needs, on each of its cards and in RAM.
    pub(super) fn reusable(&self, now: &Self, answer: &Value, urgency: Urgency) -> bool {
        if self == now {
            return true;
        }
        if urgency == Urgency::Now
            || self.engine != now.engine
            || self.pid != now.pid
            || self.devices != now.devices
            || self.unknown != now.unknown
            || self.ram_total_mib != now.ram_total_mib
        {
            return false;
        }
        // a refusal is of the engine or the settings, whatever is free
        if !answer["memory"].is_object() {
            return true;
        }
        let Some(lost) = self.vram_lost(now, answer) else { return false };
        let (Some(old), Some(new), Some(needed)) =
            (self.available_ram_mib, now.available_ram_mib, answer["memory"]["host"]["total"].as_u64())
        else {
            return false;
        };
        let fits = |mib: u64| mib.saturating_mul(1 << 20) >= needed;
        // the experts a card has less room for go to RAM
        let tier = |less: u64| {
            let mut plan = answer.clone();
            if let Some(free) = answer["memory"]["host"]["available"].as_u64() {
                let free = free.saturating_add(new << 20).saturating_sub(old << 20);
                plan["memory"]["host"]["available"] = json!(free.saturating_sub(less));
            }
            packs::fit(&plan).map(|f| f.tier)
        };
        let planned = packs::fit(answer).map(|f| f.tier);
        fits(old) == fits(new) && tier(0) == planned && tier(lost) == planned
    }

    /// The bytes of VRAM the plan's cards have lost since; None when a card moved by more than the margin a setup keeps,
    /// or by enough to change what the plan says.
    fn vram_lost(&self, now: &Self, answer: &Value) -> Option<u64> {
        if self.free == now.free {
            return Some(0);
        }
        let memory = &answer["memory"];
        let verdict = memory["verdict"].as_str()?;
        let margin = (MARGIN_MIB << 20) as f64;
        // a setup is shortened inside the margin
        let same =
            |room: f64, delta: f64| [0., margin].iter().all(|limit| (room >= *limit) == (room + delta >= *limit));
        let cards = memory["cards"].as_array()?;
        let (mut lost, mut gained, mut rooms) = (0., 0., 0.);
        for card in cards {
            let named = answer["cards"].as_array()?.iter().find(|c| c["visible"] == card["visible"])?;
            let index = named["smi"].as_u64()?;
            let free = |c: &Self| c.free.iter().find(|(i, _)| *i as u64 == index).map(|(_, mib)| (mib << 20) as f64);
            let delta = free(now)? - free(self)?;
            let bytes = |v: &Value| v.as_f64().unwrap_or(0.);
            // the caches still have to grow to the whole context
            let grow = (bytes(&card["kv"]["full"]) - bytes(&card["kv"]["bytes"])).max(0.);
            let room = card["free"].as_f64()? - card["used"].as_f64()? - bytes(&card["reserve"]);
            let experts = bytes(&card["experts"]["bytes"]);
            let holds = match verdict {
                // experts make way for the rest: to RAM, or to another card
                "ram" => delta >= 0. || room + experts + delta >= margin,
                "fits" if experts > 0. && cards.len() > 1 => delta >= 0. || room - grow + experts + delta >= margin,
                "fits" => same(room - grow, delta),
                _ => delta <= 0. || room + delta < 0.,
            };
            if delta.abs() > margin || !holds {
                return None;
            }
            lost += (-delta).max(0.);
            gained += delta.max(0.);
            rooms += room - grow;
        }
        if verdict == "fits" && !same(rooms, gained - lost) {
            return None;
        }
        let off = packs::fit(answer).map_or(0, |f| f.off_cards) as f64;
        (verdict != "ram" || gained == 0. || gained < off).then_some(lost as u64)
    }

    pub(super) fn check_session(&self, other: &Cards) -> Result<(), String> {
        if self.pid != other.pid || self.engine != other.engine {
            return Err(CHANGED.into());
        }
        Ok(())
    }

    // Do not credit resident RAM: shared and file-backed pages are not necessarily released.
    // Keep the engine's verdict intact for clients that need the raw startup estimate.
    pub(super) fn describe_restart(&self, answer: &mut Value) {
        if self.engine && answer["memory"].is_object() {
            let mut unknown = self.unknown.clone();
            // CUDA may see devices even when nvidia-smi is unavailable or returned only some rows.
            for index in answer["cards"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| c["smi"].as_u64().and_then(|i| u32::try_from(i).ok()))
            {
                if !self.free.iter().any(|(i, _)| *i == index) && !unknown.contains(&index) {
                    unknown.push(index);
                }
            }
            answer["restart"] =
                json!({"unknown_vram":unknown,"ram_reclaimed":false,"ram_total_mib": self.ram_total_mib});
        }
    }
}

/// A file as the cache tells its versions apart: its path, size and modification time.
pub(super) fn stamp(p: &Path) -> String {
    let m = std::fs::metadata(p).ok();
    let t = m.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
    format!("{}:{}:{}", p.display(), m.map_or(0, |m| m.len()), t.map_or(0, |t| t.as_nanos()))
}

/// The key of a plan: the engine build, the pack and the flags. A switched engine, a pack downloaded (the stub gives
/// way to it) or deleted, or other flags make another key.
pub fn key(bin: &Path, pack: &Path, args: &[String]) -> String {
    format!("{}\u{0}{}\u{0}{}", stamp(bin), stamp(pack), args.join(" "))
}

/// Plans by key, each with the cards it was made on, kept for the Manager's life: the one cache behind the rows, the
/// version picker, the recommendation and the dialogs.
#[derive(Default)]
pub struct Plans(pub(super) Mutex<HashMap<String, (Instant, Cards, Value)>>);

impl Plans {
    pub fn get(&self, key: &str, cards: &Cards, urgency: Urgency) -> Option<Value> {
        self.0
            .lock()
            .unwrap()
            .get(key)
            .filter(|(at, c, answer)| at.elapsed() < PLAN_TTL && c.reusable(cards, answer, urgency))
            .map(|(_, _, v)| v.clone())
    }

    pub fn put(&self, key: String, cards: Cards, v: Value) {
        let mut m = self.0.lock().unwrap();
        if m.len() >= KEEP && !m.contains_key(&key) {
            if let Some(old) = m.iter().min_by_key(|(_, (t, _, _))| *t).map(|(k, _)| k.clone()) {
                m.remove(&old);
            }
        }
        m.insert(key, (Instant::now(), cards, v));
    }
}

pub(super) fn plans() -> &'static Plans {
    static P: OnceLock<Plans> = OnceLock::new();
    P.get_or_init(Plans::default)
}

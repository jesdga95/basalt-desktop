//! Whose turn it is to plan, the cards a plan was made on, and the plans kept.
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::CHANGED;

/// Who waits for a plan: a person, with a dialog open on it, or the Models list planning its rows in the background.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Urgency {
    Now,
    Background,
}

/// The cards, one plan at a time: each plan opens a context on every card it plans. A plan someone waits for takes the
/// next turn, ahead of the list's.
#[derive(Default)]
pub struct Gate {
    state: Mutex<Waiting>,
}

#[derive(Default)]
struct Waiting {
    busy: bool,
    now: std::collections::VecDeque<tokio::sync::oneshot::Sender<Turn>>,
    later: std::collections::VecDeque<tokio::sync::oneshot::Sender<Turn>>,
}

/// The cards are this plan's until it is dropped; the next waiter, the urgent first, gets them then.
pub struct Turn(&'static Gate);

impl Gate {
    pub async fn turn(&'static self, u: Urgency) -> Turn {
        let rx = {
            let mut w = self.state.lock().unwrap();
            if !w.busy {
                w.busy = true;
                return Turn(self);
            }
            let (tx, rx) = tokio::sync::oneshot::channel();
            if u == Urgency::Now {
                w.now.push_back(tx)
            } else {
                w.later.push_back(tx)
            }
            rx
        };
        // a waiter's sender is only dropped once its turn is sent
        rx.await.expect("the gate sends each waiter its turn")
    }

    fn pass(&'static self) {
        loop {
            let tx = {
                let mut w = self.state.lock().unwrap();
                match w.now.pop_front().or_else(|| w.later.pop_front()) {
                    Some(tx) => tx,
                    None => {
                        w.busy = false;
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

pub(super) fn gate() -> &'static Gate {
    static G: OnceLock<Gate> = OnceLock::new();
    G.get_or_init(Gate::default)
}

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

    // Catalog checks survive any change of available RAM that leaves the RAM the plan needs on the same side of it.
    // Keep exact measurements for the editor and when a change could flip the verdict.
    pub(super) fn reusable(&self, now: &Self, answer: &Value, urgency: Urgency) -> bool {
        if self == now {
            return true;
        }
        if urgency == Urgency::Now
            || self.engine != now.engine
            || self.pid != now.pid
            || self.devices != now.devices
            || self.free != now.free
            || self.unknown != now.unknown
            || self.ram_total_mib != now.ram_total_mib
            || self.reclaim != now.reclaim
        {
            return false;
        }
        let host = &answer["memory"]["host"];
        let (Some(old), Some(new), Some(needed)) =
            (self.available_ram_mib, now.available_ram_mib, host["total"].as_u64())
        else {
            return false;
        };
        let fits = |mib: u64| mib.saturating_mul(1 << 20) >= needed;
        fits(old) == fits(new)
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
fn stamp(p: &Path) -> String {
    let m = std::fs::metadata(p).ok();
    let t = m.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
    format!("{}:{}:{}", p.display(), m.map_or(0, |m| m.len()), t.map_or(0, |t| t.as_nanos()))
}

/// The key of a plan: the engine build, the pack and the flags. A switched engine, a pack downloaded (the stub gives
/// way to it) or deleted, or other flags make another key.
pub fn key(bin: &Path, pack: &Path, args: &[String]) -> String {
    format!("{}\u{0}{}\u{0}{}", stamp(bin), stamp(pack), args.join(" "))
}

/// Plans by key, each with the cards it was made on, kept for the Manager's life.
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

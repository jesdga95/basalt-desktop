//! The box's hardware as it is now, sampled by the Manager every few seconds whether the engine runs or not: every GPU
//! (VRAM, load, power, temperature, and the VRAM the engine holds on it), RAM (and what the engine holds), the CPU's
//! load, and the free space of the models folder. One sampler feeds the Engine page (the `hardware` stream message)
//! and Salty's live state (GET /m/v1/hardware).
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use serde::Serialize;
use serde_json::json;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

use crate::hw::{nvidia_smi, temperature};

#[cfg(any(windows, test))]
mod wddm;

/// How often the hardware is read.
pub const EVERY: Duration = Duration::from_secs(2);

#[derive(Debug, Serialize, Clone, PartialEq)]
pub struct GpuNow {
    pub index: u32,
    pub name: String,
    pub vram_mib: u64,
    pub used_mib: u64,
    /// Percent of the time a kernel ran, over the last sample period.
    pub util: Option<u32>,
    pub power_w: Option<f64>,
    pub temp_c: Option<u32>,
    /// Dedicated VRAM attributed to the engine. Unknown usage is distinct from measured zero.
    pub engine_usage_unknown: bool,
    pub engine_mib: Option<u64>,
}

#[derive(Debug, Serialize, Clone, PartialEq)]
pub struct DiskNow {
    pub path: PathBuf,
    pub total_mib: u64,
    pub free_mib: u64,
}

#[derive(Debug, Serialize, Clone, PartialEq)]
pub struct Hardware {
    pub gpus: Vec<GpuNow>,
    pub cpu: String,
    pub cores: usize,
    /// Percent over every core.
    pub cpu_load: f64,
    pub ram_total_mib: u64,
    pub ram_used_mib: u64,
    /// RAM the engine's processes hold (experts in RAM, parked models); None while it is stopped.
    pub engine_ram_mib: Option<u64>,
    /// The models folder's disk.
    pub disk: Option<DiskNow>,
    /// What could not be read, in a sentence each.
    pub problems: Vec<String>,
}

/// The query for the live card rows.
pub const GPU_QUERY: &str =
    "--query-gpu=index,uuid,name,memory.total,memory.used,utilization.gpu,power.draw,temperature.gpu";

/// A number nvidia-smi printed, None for "[N/A]" and the like.
fn num<T: std::str::FromStr>(s: &str) -> Option<T> {
    s.trim().parse().ok()
}

/// Rows of `nvidia-smi GPU_QUERY --format=csv,noheader,nounits`, each with its uuid.
pub fn parse_gpus(csv: &str) -> Vec<(GpuNow, String)> {
    csv.lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split(',').map(str::trim).collect();
            if f.len() < 8 {
                return None;
            }
            Some((
                GpuNow {
                    index: num(f[0])?,
                    name: f[2].trim_start_matches("NVIDIA ").trim_start_matches("GeForce ").to_string(),
                    vram_mib: num(f[3]).unwrap_or(0),
                    used_mib: num(f[4]).unwrap_or(0),
                    util: num(f[5]),
                    power_w: num(f[6]),
                    temp_c: temperature(f[7]),
                    engine_mib: None,
                    engine_usage_unknown: false,
                },
                f[1].to_string(),
            ))
        })
        .collect()
}

/// Rows of `nvidia-smi --query-compute-apps=pid,gpu_uuid,used_memory --format=csv,noheader,nounits`.
type AppUsage = (u32, String, Option<u64>);
pub fn parse_apps(csv: &str) -> Vec<AppUsage> {
    csv.lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split(',').map(str::trim).collect();
            (f.len() >= 3).then(|| Some((num(f[0])?, f[1].to_string(), num(f[2]))))?
        })
        .collect()
}

/// The cards with the VRAM the engine's processes (`pids`) hold on each.
pub fn mark_engine(gpus: Vec<(GpuNow, String)>, apps: &[AppUsage], pids: &HashSet<u32>) -> Vec<GpuNow> {
    gpus.into_iter()
        .map(|(mut g, uuid)| {
            let mut mine = apps.iter().filter(|(pid, u, _)| *u == uuid && pids.contains(pid)).peekable();
            if mine.peek().is_some() {
                // WDDM can list a PID with no byte count. A partial sum is not a measurement.
                g.engine_mib = mine
                    .try_fold(0u64, |total, (_, _, m)| total.checked_add((*m)?))
                    .filter(|&m| m <= g.used_mib && g.used_mib <= g.vram_mib);
                g.engine_usage_unknown = g.engine_mib.is_none();
            }
            g
        })
        .collect()
}

pub struct Sampler {
    sys: Mutex<System>,
    last: RwLock<Option<Hardware>>,
}

impl Default for Sampler {
    fn default() -> Self {
        let mut sys = System::new().expect("system info");
        sys.refresh_cpu_all();
        Sampler { sys: Mutex::new(sys), last: RwLock::new(None) }
    }
}

impl Sampler {
    /// The last sample; None before the first one.
    pub fn last(&self) -> Option<Hardware> {
        self.last.read().unwrap().clone()
    }

    /// Read the hardware now. The engine's processes are the ones started from `engines` (the Manager's engines
    /// folder), and the children of `engine_pid`. Blocking: nvidia-smi runs here.
    pub fn sample(&self, engines: &Path, engine_pid: Option<u32>, models: Option<&Path>) -> Hardware {
        self.sample_with(engines, engine_pid, models, &nvidia_smi)
    }

    /// `sample` with the nvidia-smi runner given.
    fn sample_with(
        &self,
        engines: &Path,
        engine_pid: Option<u32>,
        models: Option<&Path>,
        smi: &dyn Fn(&[&str]) -> Option<String>,
    ) -> Hardware {
        let mut problems = Vec::new();
        let gpus_csv = smi(&[GPU_QUERY, "--format=csv,noheader,nounits"]);
        if gpus_csv.is_none() {
            problems.push("nvidia-smi did not run: no NVIDIA driver, or no NVIDIA GPU".into());
        }
        let mut sys = self.sys.lock().unwrap();
        sys.refresh_memory();
        sys.refresh_cpu_usage();
        sys.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing()
                .with_memory()
                .with_cmd(UpdateKind::OnlyIfNotSet)
                .with_exe(UpdateKind::OnlyIfNotSet),
        );
        let pids = engine_pids(&sys, engines, engine_pid);
        let engine_ram = resident_mib(&sys, &pids);
        // With no engine process there is no VRAM to attribute, so the per-process query is not run.
        let apps_csv = (!pids.is_empty())
            .then(|| smi(&["--query-compute-apps=pid,gpu_uuid,used_memory", "--format=csv,noheader,nounits"]))
            .flatten();
        let apps = apps_csv.as_deref().map(parse_apps).unwrap_or_default();
        #[cfg(windows)]
        let apps = wddm::complete(apps, &pids, wddm::dedicated);
        let mut gpus = mark_engine(gpus_csv.as_deref().map(parse_gpus).unwrap_or_default(), &apps, &pids);
        if apps_csv.is_none() && !pids.is_empty() {
            for g in &mut gpus {
                g.engine_usage_unknown = true;
            }
        }
        let hw = Hardware {
            gpus,
            cpu: sys.cpus().first().map(|c| c.brand().trim().to_string()).unwrap_or_default(),
            cores: sys.cpus().len(),
            cpu_load: (sys.global_cpu_usage() as f64 * 10.0).round() / 10.0,
            ram_total_mib: sys.total_memory() >> 20,
            ram_used_mib: (sys.total_memory() - sys.available_memory()) >> 20,
            engine_ram_mib: (!pids.is_empty()).then_some(engine_ram),
            disk: models.and_then(disk_of),
            problems,
        };
        drop(sys);
        *self.last.write().unwrap() = Some(hw.clone());
        hw
    }
}

/// The RAM the processes `pids` hold resident, in MiB. On Linux every thread of a process is listed as a process of its
/// own with the memory of the whole, so threads are left out: counting them multiplies the figure by the thread count.
fn resident_mib(sys: &System, pids: &HashSet<u32>) -> u64 {
    pids.iter()
        .filter_map(|p| sys.processes().get(&Pid::from_u32(*p)))
        .filter(|p| p.thread_kind().is_none())
        .map(|p| p.memory() >> 20)
        .sum()
}

/// The engine's processes: those whose program or first words are under the engines folder (a wrapper such as
/// systemd-run starts it outside the Manager's tree), and every descendant of `root`.
fn engine_pids(sys: &System, engines: &Path, root: Option<u32>) -> HashSet<u32> {
    let under = |p: &sysinfo::Process| {
        p.exe().is_some_and(|e| e.starts_with(engines))
            || p.cmd().iter().take(2).any(|a| Path::new(a).starts_with(engines))
    };
    let mut set: HashSet<u32> = sys.processes().iter().filter(|(_, p)| under(p)).map(|(pid, _)| pid.as_u32()).collect();
    if let Some(r) = root {
        set.insert(r);
    }
    // children of anything in the set, until nothing is added
    loop {
        let more: Vec<u32> = sys
            .processes()
            .iter()
            .filter(|(pid, p)| !set.contains(&pid.as_u32()) && p.parent().is_some_and(|pp| set.contains(&pp.as_u32())))
            .map(|(pid, _)| pid.as_u32())
            .collect();
        if more.is_empty() {
            break;
        }
        set.extend(more);
    }
    // only processes that exist
    set.retain(|p| sys.processes().contains_key(&Pid::from_u32(*p)));
    set
}

/// The disk holding `path`: the mount point with the longest match.
fn disk_of(path: &Path) -> Option<DiskNow> {
    let disks = basalt_common::browse::disks_raw();
    let d = basalt_common::browse::disk_holding(&disks, path)?;
    Some(DiskNow { path: path.to_path_buf(), total_mib: d.3 >> 20, free_mib: d.2 >> 20 })
}

/// Sample every EVERY and send each sample to the stream as `{"type": "hardware", "data": ...}`.
pub fn spawn(app: Arc<crate::api::App>) {
    tokio::spawn(async move {
        loop {
            let a = app.clone();
            let hw = tokio::task::spawn_blocking(move || {
                let models =
                    crate::models::writable_dir(&a.settings.read().unwrap().model_dirs).map(|d| d.path.clone());
                a.hardware.sample(&a.paths.engines(), a.sup.status().pid, models.as_deref())
            })
            .await;
            if let Ok(hw) = hw {
                app.hub.send(json!({"type": "hardware", "data": hw}));
            }
            tokio::time::sleep(EVERY).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const GPUS: &str = "0, GPU-aaa, NVIDIA GeForce RTX 5090, 32607, 27648, 41, 92.30, 41\n1, GPU-bbb, NVIDIA GeForce RTX 5060 Ti, 16311, 2, 0, [N/A], 33.75\n";

    /// A process with many threads holds its memory once: the threads Linux lists as processes of their own are not summed.
    #[cfg(target_os = "linux")]
    #[test]
    fn resident_memory_counts_a_process_once_not_per_thread() {
        let mut block = vec![0u8; 256 << 20];
        block.iter_mut().step_by(4096).for_each(|b| *b = 1); // touched: resident
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let threads: Vec<_> = (0..8)
            .map(|_| {
                let stop = stop.clone();
                std::thread::spawn(move || {
                    while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                })
            })
            .collect();
        let mut sys = System::new().expect("system info");
        sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing().with_memory());
        let me = std::process::id();
        let tids: HashSet<u32> = std::fs::read_dir("/proc/self/task")
            .unwrap()
            .filter_map(|e| e.ok()?.file_name().to_str()?.parse().ok())
            .collect();
        assert!(tids.len() > 8 && tids.contains(&me));
        let listed = tids.iter().filter(|t| sys.processes().contains_key(&Pid::from_u32(**t))).count();
        assert!(listed > 1, "the threads are listed as processes, which is what is guarded");
        let own = sys.process(Pid::from_u32(me)).unwrap().memory() >> 20;
        assert!(own >= 256, "the block is resident: {own}");
        assert_eq!(resident_mib(&sys, &tids), own);
        assert_eq!(resident_mib(&sys, &HashSet::from([me])), own);
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        threads.into_iter().for_each(|t| t.join().unwrap());
        drop(block);
    }

    /// With no engine process there is nothing to attribute, so only the card query runs; a running engine adds the
    /// per-process one.
    #[test]
    fn the_process_query_runs_only_while_an_engine_process_exists() {
        let dir = tempfile::tempdir().unwrap();
        let queries = Mutex::new(Vec::new());
        let smi = |args: &[&str]| {
            queries.lock().unwrap().push(args[0].to_string());
            Some(if args[0] == GPU_QUERY {
                GPUS.to_string()
            } else {
                format!("{}, GPU-aaa, 100\n", std::process::id())
            })
        };
        let sampler = Sampler::default();
        let hw = sampler.sample_with(dir.path(), None, None, &smi);
        assert_eq!(*queries.lock().unwrap(), [GPU_QUERY]);
        assert!(hw.gpus.iter().all(|g| g.engine_mib.is_none() && !g.engine_usage_unknown));
        queries.lock().unwrap().clear();
        sampler.sample_with(dir.path(), Some(std::process::id()), None, &smi);
        assert_eq!(queries.lock().unwrap().len(), 2);
    }

    #[test]
    fn windows_dedicated_bytes_count_only_within_the_card_reading() {
        let pids = HashSet::from([42, 43]);
        let apps = parse_apps("42, GPU-aaa, [N/A]\n43, GPU-aaa, 20\n99, GPU-aaa, 300");
        for (mib, expected) in [(14733, Some(14753)), (27640, None)] {
            let filled = wddm::complete(apps.clone(), &pids, || Some(vec![(42, Some(mib << 20))]));
            let g = mark_engine(parse_gpus(GPUS), &filled, &pids);
            assert_eq!(g[0].engine_mib, expected);
            assert_eq!(g[0].engine_usage_unknown, expected.is_none());
            assert_eq!(g[1].engine_mib, None);
        }
    }

    #[test]
    fn two_cards_where_the_engine_uses_one() {
        let apps = parse_apps("4242, GPU-aaa, 27000\n999, GPU-bbb, 2\n");
        let g = mark_engine(parse_gpus(GPUS), &apps, &HashSet::from([4242, 4243]));
        assert_eq!(
            g[0],
            GpuNow {
                index: 0,
                name: "RTX 5090".into(),
                vram_mib: 32607,
                used_mib: 27648,
                util: Some(41),
                power_w: Some(92.3),
                temp_c: Some(41),
                engine_mib: Some(27000),
                engine_usage_unknown: false,
            }
        );
        assert_eq!(g[1].temp_c, Some(34));
        assert_eq!((g[1].name.as_str(), g[1].engine_mib, g[1].power_w), ("RTX 5060 Ti", None, None));
    }

    #[test]
    fn missing_partial_or_inconsistent_usage_is_not_zero() {
        for count in ["[N/A]", "bad", "28000"] {
            let apps = parse_apps(&format!("1, GPU-aaa, {count}\n2, GPU-aaa, 20\n1, GPU-bbb, 0\n3, GPU-bbb, 2"));
            let g = mark_engine(parse_gpus(GPUS), &apps, &HashSet::from([1, 2]));
            assert!(g[0].engine_usage_unknown);
            assert_eq!(g[0].engine_mib, None);
            assert_eq!(g[1].engine_mib, Some(0));
            assert!(!g[1].engine_usage_unknown);
        }
    }

    #[test]
    fn with_the_engine_stopped_no_card_is_marked() {
        let apps = parse_apps("999, GPU-bbb, 2\n");
        let g = mark_engine(parse_gpus(GPUS), &apps, &HashSet::new());
        assert!(g.iter().all(|x| x.engine_mib.is_none()));
        assert_eq!(g.len(), 2);
        assert!(parse_apps("").is_empty());
    }
}

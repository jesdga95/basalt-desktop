//! What this machine has: GPUs and driver (from nvidia-smi), cuBLAS 13 on the loader path, CPU, RAM, disks, OS, glibc.
use std::process::Command;

use serde::Serialize;

#[derive(Debug, Serialize, Clone, PartialEq)]
pub struct Gpu {
    pub index: u32,
    pub name: String,
    /// Compute capability as "12.0".
    pub sm: String,
    pub vram_mib: u64,
    pub used_mib: u64,
}

#[derive(Debug, Serialize, Clone)]
pub struct Disk {
    pub mount: String,
    pub total_mib: u64,
    pub free_mib: u64,
}

#[derive(Debug, Serialize, Clone)]
pub struct Machine {
    pub os: String,
    pub os_name: String,
    pub arch: String,
    pub glibc: Option<String>,
    pub cpu: String,
    pub cores: usize,
    pub ram_mib: u64,
    pub ram_free_mib: u64,
    pub disks: Vec<Disk>,
    pub gpus: Vec<Gpu>,
    pub driver: Option<String>,
    pub cuda: Option<String>,
    pub problems: Vec<String>,
}

pub fn os() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    }
}

pub fn arch() -> &'static str {
    if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x64"
    }
}

fn run(cmd: &str, args: &[&str]) -> Option<String> {
    let mut command = Command::new(cmd);
    // The desktop Manager has no console. Don't open one on each hardware refresh.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let out = command.args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

pub(crate) fn nvidia_smi(args: &[&str]) -> Option<String> {
    run("nvidia-smi", args)
}

/// The card's highest memory clock in MHz (`nvidia-smi --query-gpu=clocks.max.memory`); None when the driver does not say.
pub fn max_memory_clock(index: u32) -> Option<u32> {
    let id = index.to_string();
    let out = nvidia_smi(&["-i", &id, "--query-gpu=clocks.max.memory", "--format=csv,noheader,nounits"])?;
    out.lines().next()?.trim().parse().ok()
}

/// Some drivers report fractional degrees. Both hardware views return whole degrees.
pub(crate) fn temperature(s: &str) -> Option<u32> {
    let c = s.parse::<f64>().ok()?;
    (0.0..=u32::MAX as f64).contains(&c).then(|| c.round() as u32)
}

/// The name nvidia-smi gives the NPU of a Windows on Arm machine: a row beside the GPU, not a card to use.
pub(crate) const NPU: &str = "NVIDIA NPU";

/// Rows of `nvidia-smi --query-gpu=index,name,compute_cap,memory.total,memory.used,driver_version`.
pub fn parse_gpus(csv: &str) -> (Vec<Gpu>, Option<String>) {
    let mut driver = None;
    let gpus = csv
        .lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split(',').map(str::trim).collect();
            if f.len() < 6 || f[1] == NPU {
                return None;
            }
            driver.get_or_insert_with(|| f[5].to_string());
            Some(Gpu {
                index: f[0].parse().ok()?,
                name: f[1].trim_start_matches("NVIDIA ").trim_start_matches("GeForce ").to_string(),
                sm: f[2].to_string(),
                vram_mib: f[3].parse().unwrap_or(0),
                used_mib: f[4].parse().unwrap_or(0),
            })
        })
        .collect();
    (gpus, driver)
}

/// "CUDA Version: 13.0" from nvidia-smi's header: the newest CUDA the driver runs.
pub fn parse_cuda(header: &str) -> Option<String> {
    let rest = header.split("CUDA Version:").nth(1).or_else(|| header.split("CUDA UMD Version:").nth(1))?;
    rest.split_whitespace().next().map(|s| s.trim_end_matches('|').to_string())
}

fn glibc() -> Option<String> {
    if cfg!(target_os = "linux") {
        run("getconf", &["GNU_LIBC_VERSION"]).map(|s| s.trim().trim_start_matches("glibc ").to_string())
    } else {
        None
    }
}

/// The cards and the driver's version alone; None when nvidia-smi does not run.
pub fn cards() -> Option<(Vec<Gpu>, Option<String>)> {
    let query = "--query-gpu=index,name,compute_cap,memory.total,memory.used,driver_version";
    nvidia_smi(&[query, "--format=csv,noheader,nounits"]).as_deref().map(parse_gpus)
}

pub fn probe() -> Machine {
    use sysinfo::System;
    let mut sys = System::new().expect("system info");
    sys.refresh_memory();
    sys.refresh_cpu_all();
    let cpu = sys.cpus().first().map(|c| c.brand().trim().to_string()).unwrap_or_default();
    let mut problems = Vec::new();
    let (gpus, driver) = cards().unwrap_or_else(|| {
        problems.push("nvidia-smi did not run: no NVIDIA driver, or no NVIDIA GPU".into());
        (Vec::new(), None)
    });
    let cuda = nvidia_smi(&[]).as_deref().and_then(parse_cuda);
    let mut disks: Vec<Disk> = basalt_common::browse::disks_raw()
        .into_iter()
        .map(|(_, mount, free, total)| Disk {
            mount: mount.display().to_string(),
            total_mib: total >> 20,
            free_mib: free >> 20,
        })
        .filter(|d| d.total_mib > 1024 && !d.mount.starts_with("/snap") && !d.mount.starts_with("/boot"))
        .collect();
    disks.dedup_by(|a, b| a.mount == b.mount);
    Machine {
        os: os().into(),
        os_name: System::long_os_version().unwrap_or_default(),
        arch: arch().into(),
        glibc: glibc(),
        cpu,
        cores: sys.cpus().len(),
        ram_mib: sys.total_memory() >> 20,
        ram_free_mib: sys.available_memory() >> 20,
        disks,
        gpus,
        driver,
        cuda,
        problems,
    }
}

/// Free space of the disk holding `path`, from the longest matching mount point.
pub fn free_mib_at(machine: &Machine, path: &std::path::Path) -> Option<u64> {
    let p = path.display().to_string();
    machine.disks.iter().filter(|d| p.starts_with(&d.mount)).max_by_key(|d| d.mount.len()).map(|d| d.free_mib)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn background_probe_captures_output_only_on_success() {
        let output = run("cmd.exe", &["/d", "/c", "echo gpu"]).unwrap();
        assert_eq!(output.trim(), "gpu");
        assert_eq!(run("cmd.exe", &["/d", "/c", "echo failed & exit /b 1"]), None);
    }

    #[test]
    fn invalid_temperatures_are_unavailable() {
        for s in ["-1", "NaN", "inf"] {
            assert_eq!(temperature(s), None);
        }
    }

    #[test]
    fn windows_on_arm_npu_row_is_not_a_card() {
        let csv = "0, NVIDIA RTX Spark N1X (6144-core Blackwell RTX GPU), 12.1, 16384, 15589, 621.47\n\
                   1, NVIDIA NPU, [N/A], [N/A], [N/A], 621.47";
        let (gpus, driver) = parse_gpus(csv);
        assert_eq!(gpus.len(), 1);
        assert_eq!(gpus[0].name, "RTX Spark N1X (6144-core Blackwell RTX GPU)");
        assert_eq!(driver.as_deref(), Some("621.47"));
    }

    #[test]
    fn parses_nvidia_smi() {
        let csv = "0, NVIDIA GeForce RTX 5090, 12.0, 32607, 24362, 580.95.05\n1, NVIDIA GeForce RTX 5060 Ti, 12.0, 16311, 2, 580.95.05\n";
        let (gpus, driver) = parse_gpus(csv);
        assert_eq!(driver.as_deref(), Some("580.95.05"));
        assert_eq!(gpus.len(), 2);
        assert_eq!(
            gpus[0],
            Gpu { index: 0, name: "RTX 5090".into(), sm: "12.0".into(), vram_mib: 32607, used_mib: 24362 }
        );
        assert_eq!(gpus[1].name, "RTX 5060 Ti");
        assert_eq!(
            parse_cuda("| NVIDIA-SMI 580.95.05   Driver Version: 580.95.05   CUDA Version: 13.0     |"),
            Some("13.0".into())
        );
    }
}

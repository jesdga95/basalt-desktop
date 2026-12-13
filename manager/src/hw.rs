//! What this machine has: GPUs and driver (from nvidia-smi), cuBLAS 13 on the loader path, CPU, RAM, disks, OS, glibc.
use std::path::PathBuf;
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
    /// Where libcublas 13 was found, or None.
    pub cublas: Option<String>,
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
    let out = Command::new(cmd).args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Rows of `nvidia-smi --query-gpu=index,name,compute_cap,memory.total,memory.used,driver_version`.
pub fn parse_gpus(csv: &str) -> (Vec<Gpu>, Option<String>) {
    let mut driver = None;
    let gpus = csv
        .lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split(',').map(str::trim).collect();
            if f.len() < 6 {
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

fn cublas() -> Option<String> {
    let (name, var) = if cfg!(windows) { ("cublas64_13.dll", "PATH") } else { ("libcublas.so.13", "LD_LIBRARY_PATH") };
    let mut dirs: Vec<PathBuf> = std::env::var_os(var).map(|v| std::env::split_paths(&v).collect()).unwrap_or_default();
    if let Some(cuda) = std::env::var_os("CUDA_PATH") {
        dirs.push(PathBuf::from(&cuda).join("bin"));
        dirs.push(PathBuf::from(&cuda).join("bin").join("x64"));
    }
    if !cfg!(windows) {
        dirs.extend(
            ["/usr/local/cuda/lib64", "/usr/local/cuda-13/lib64", "/usr/lib/x86_64-linux-gnu"].map(PathBuf::from),
        );
        if let Some(p) = run("ldconfig", &["-p"]).and_then(|t| {
            t.lines().find(|l| l.contains(name)).and_then(|l| l.split("=>").nth(1)).map(|p| p.trim().to_string())
        }) {
            return Some(p);
        }
    }
    dirs.into_iter().map(|d| d.join(name)).find(|p| p.exists()).map(|p| p.display().to_string())
}

fn glibc() -> Option<String> {
    if cfg!(target_os = "linux") {
        run("getconf", &["GNU_LIBC_VERSION"]).map(|s| s.trim().trim_start_matches("glibc ").to_string())
    } else {
        None
    }
}

pub fn probe() -> Machine {
    use sysinfo::{Disks, System};
    let mut sys = System::new().expect("system info");
    sys.refresh_memory();
    sys.refresh_cpu_all();
    let cpu = sys.cpus().first().map(|c| c.brand().trim().to_string()).unwrap_or_default();
    let mut problems = Vec::new();
    let query = "--query-gpu=index,name,compute_cap,memory.total,memory.used,driver_version";
    let (gpus, driver) = match run("nvidia-smi", &[query, "--format=csv,noheader,nounits"]) {
        Some(csv) => parse_gpus(&csv),
        None => {
            problems.push("nvidia-smi did not run: no NVIDIA driver, or no NVIDIA GPU".into());
            (Vec::new(), None)
        }
    };
    let cuda = run("nvidia-smi", &[]).as_deref().and_then(parse_cuda);
    let disk_list = Disks::new_with_refreshed_list().ok();
    let mut disks: Vec<Disk> = disk_list
        .iter()
        .flat_map(|d| d.iter())
        .map(|d| Disk {
            mount: d.mount_point().display().to_string(),
            total_mib: d.total_space() >> 20,
            free_mib: d.available_space() >> 20,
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
        cublas: cublas(),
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

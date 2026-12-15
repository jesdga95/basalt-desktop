//! Where things live: the app's data folder (the Electron app's `userData`, so chats and machines carry over),
//! and the bundled agent and Manager binaries next to this executable or in the checkout.

use std::path::PathBuf;

/// The paired-machine and binary layout name for this OS and architecture, as in `resources/bin/<os>-<arch>/`.
pub fn platform_name() -> (&'static str, &'static str) {
    let os = match std::env::consts::OS {
        "macos" => "macos",
        "windows" => "windows",
        _ => "linux",
    };
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        _ => "x64",
    };
    (os, arch)
}

/// The app's data folder: `$BASALT_USER_DATA`, else `$XDG_CONFIG_HOME/Basalt`, else `~/.config/Basalt`
/// (the Electron app's userData on Linux, so existing chats and paired machines are found).
pub fn user_data_dir() -> PathBuf {
    if let Ok(d) = std::env::var("BASALT_USER_DATA") {
        if !d.is_empty() {
            return PathBuf::from(d);
        }
    }
    if let Ok(d) = std::env::var("BASALT_E2E_USER_DATA") {
        if !d.is_empty() {
            return PathBuf::from(d);
        }
    }
    if let Ok(x) = std::env::var("XDG_CONFIG_HOME") {
        if !x.is_empty() {
            return PathBuf::from(x).join("Basalt");
        }
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join(".config").join("Basalt")
}

pub fn exe_dir() -> PathBuf {
    std::env::current_exe().ok().and_then(|p| p.parent().map(|p| p.to_path_buf())).unwrap_or_else(|| PathBuf::from("."))
}

/// Candidate `resources` folders, in order: an explicit override, beside the executable (the packaged layout),
/// then the checkout's `app/resources` for `cargo run` from `target/<profile>/`.
pub fn resource_dirs() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(d) = std::env::var("BASALT_RESOURCES_DIR") {
        if !d.is_empty() {
            out.push(PathBuf::from(d));
        }
    }
    let exe = exe_dir();
    out.push(exe.join("resources"));
    out.push(exe.clone());
    out.push(exe.join("..").join("resources"));
    // The AppImage layout: usr/bin/basalt-desktop with resources/ at the AppDir root.
    out.push(exe.join("..").join("..").join("resources"));
    // target/release/basalt-desktop in a checkout: ../../.. is the repo root.
    out.push(exe.join("..").join("..").join("..").join("app").join("resources"));
    out.push(PathBuf::from("app").join("resources"));
    out
}

/// The bundled binary `basalt-agent` or `basalt-manager` for this machine, honouring the
/// `BASALT_AGENT_BIN` / `BASALT_MANAGER_BIN` overrides the Electron app honoured.
pub fn binary_path(kind: &str) -> Option<PathBuf> {
    let env_name = if kind == "agent" { "BASALT_AGENT_BIN" } else { "BASALT_MANAGER_BIN" };
    if let Ok(p) = std::env::var(env_name) {
        if !p.is_empty() {
            return Some(PathBuf::from(p));
        }
    }
    let (os, arch) = platform_name();
    let file = if kind == "agent" { "basalt-agent" } else { "basalt-manager" };
    let file = if os == "windows" { format!("{file}.exe") } else { file.to_string() };
    for dir in resource_dirs() {
        for cand in
            [dir.join("bin").join(format!("{os}-{arch}")).join(&file), dir.join(format!("{os}-{arch}")).join(&file)]
        {
            if cand.exists() {
                return Some(cand);
            }
        }
    }
    None
}

/// Every platform's copy of a bundled binary, for the SSH install: `resources/bin/<os>-<arch>/<file>` for each
/// folder present. The first match for `os-arch` wins, in `resource_dirs` order.
pub fn bundled_for(os: &str, arch: &str, kind: &str) -> Option<PathBuf> {
    let file = if kind == "agent" { "basalt-agent" } else { "basalt-manager" };
    let file = if os == "windows" { format!("{file}.exe") } else { file.to_string() };
    for dir in resource_dirs() {
        let cand = dir.join("bin").join(format!("{os}-{arch}")).join(&file);
        if cand.exists() {
            return Some(cand);
        }
    }
    None
}

pub fn hostname() -> String {
    std::fs::read_to_string("/etc/hostname")
        .map(|s| s.trim().to_string())
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| std::env::var("HOSTNAME").ok())
        .unwrap_or_else(|| "this computer".into())
}

/// The extra arguments for the local Manager, from `BASALT_MANAGER_ARGS` (space-split, as the Electron app did).
pub fn manager_args() -> Vec<String> {
    std::env::var("BASALT_MANAGER_ARGS").unwrap_or_default().split_whitespace().map(|s| s.to_string()).collect()
}

/// The port the local Manager answers on: `--port` from `BASALT_MANAGER_ARGS`, else 7443.
pub fn local_manager_port() -> u16 {
    let args = manager_args();
    if let Some(at) = args.iter().position(|a| a == "--port") {
        if let Some(p) = args.get(at + 1).and_then(|p| p.parse().ok()) {
            return p;
        }
    }
    7443
}

pub fn home_dir() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into()))
}

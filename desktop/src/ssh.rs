//! Install the Manager over SSH with the system ssh and scp and the user's own keys, and tunnel to it.
//! A faithful port of `app/src/main/ssh.ts`, steps and checks included.

use std::path::Path;

use base64::{engine::general_purpose::STANDARD, Engine};
use sha2::{Digest, Sha256};
use tokio::io::AsyncReadExt;
use tokio::process::Command;

use crate::manager::PairResult;
use crate::model::InstallProgress;

#[derive(Debug, Clone)]
pub struct SshTarget {
    pub target: String,
    /// Extra ssh arguments, such as `-p 2222` or `-o UserKnownHostsFile=...`.
    pub args: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteOs {
    Linux,
    Windows,
}

#[derive(Debug, Clone, Copy)]
pub struct RemoteSystem {
    pub os: RemoteOs,
    pub arch: &'static str,
}

pub struct InstallOptions {
    pub target: SshTarget,
    pub name: String,
}

const LINUX_DIR: &str = ".local/share/basalt-manager/bin";
const LINUX_BIN: &str = ".local/share/basalt-manager/bin/basalt-manager";
const UNIT: &str = "[Unit]\nDescription=Basalt Manager\nAfter=network-online.target\n\n[Service]\nExecStart=%h/.local/share/basalt-manager/bin/basalt-manager serve\nRestart=on-failure\n\n[Install]\nWantedBy=default.target\n";

struct Output {
    stdout: String,
}

async fn run(file: &str, args: &[&str]) -> Result<Output, String> {
    let out = Command::new(file).args(args).output().await.map_err(|e| format!("{file} failed: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    if out.status.success() {
        Ok(Output { stdout })
    } else {
        Err(format!("{file} failed: {}", String::from_utf8_lossy(&out.stderr).trim()))
    }
}

/// Quote for a POSIX shell.
pub fn shq(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Quote for a PowerShell single-quoted string.
fn psq(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

fn ssh_base(t: &SshTarget) -> Vec<String> {
    let mut v = vec!["-o".to_string(), "BatchMode=yes".to_string()];
    v.extend(t.args.iter().cloned());
    v
}

/// scp takes the port as -P where ssh takes -p; everything else is shared.
fn scp_args(args: &[String]) -> Vec<String> {
    args.iter().map(|a| if a == "-p" { "-P".to_string() } else { a.clone() }).collect()
}

async fn sh(t: &SshTarget, script: &str) -> Result<Output, String> {
    let mut args = ssh_base(t);
    args.push(t.target.clone());
    args.push(format!("sh -c {}", shq(script)));
    let refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    run("ssh", &refs).await
}

async fn powershell(t: &SshTarget, script: &str) -> Result<Output, String> {
    let utf16: Vec<u8> = script.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    let encoded = STANDARD.encode(&utf16);
    let mut args = ssh_base(t);
    args.push(t.target.clone());
    args.push(format!("powershell -NoProfile -NonInteractive -EncodedCommand {encoded}"));
    let refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    run("ssh", &refs).await
}

async fn upload(t: &SshTarget, local: &Path, remote: &str) -> Result<(), String> {
    let mut args: Vec<String> = vec!["-o".into(), "BatchMode=yes".into()];
    args.extend(scp_args(&t.args));
    args.push(local.to_string_lossy().to_string());
    args.push(format!("{}:{remote}", t.target));
    let refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    run("scp", &refs).await.map(|_| ())
}

fn arch_of(machine: &str) -> Result<&'static str, String> {
    let m = machine.to_ascii_lowercase();
    if m == "x86_64" || m == "amd64" {
        Ok("x64")
    } else if m == "aarch64" || m == "arm64" {
        Ok("arm64")
    } else {
        Err(format!("The Manager has no build for the {machine} processor."))
    }
}

pub async fn detect_system(t: &SshTarget) -> Result<RemoteSystem, String> {
    let unix_error = match sh(t, "uname -sm").await {
        Ok(unix) => {
            let mut parts = unix.stdout.split_whitespace();
            let kernel = parts.next().unwrap_or_default();
            let machine = parts.next().unwrap_or_default();
            if kernel != "Linux" {
                return Err(format!("The Manager supports Linux and Windows machines; {} reports {kernel}.", t.target));
            }
            return Ok(RemoteSystem { os: RemoteOs::Linux, arch: arch_of(machine)? });
        }
        Err(e) => e,
    };
    match powershell(t, "[Environment]::OSVersion.Platform; $env:PROCESSOR_ARCHITECTURE").await {
        Ok(win) => {
            let parts: Vec<&str> = win.stdout.split_whitespace().collect();
            if parts.first() != Some(&"Win32NT") {
                return Err(format!("unexpected platform {}", parts.first().copied().unwrap_or_default()));
            }
            Ok(RemoteSystem { os: RemoteOs::Windows, arch: arch_of(parts.get(1).copied().unwrap_or_default())? })
        }
        Err(e) => Err(format!(
            "Could not tell what {} runs. Check that `ssh {} {}` logs in without a password prompt. ({unix_error}; {e})",
            t.target,
            t.args.join(" "),
            t.target
        )),
    }
}

/// Parse the one JSON line `basalt-manager pair --direct` prints.
pub fn parse_pair_output(stdout: &str) -> Result<PairResult, String> {
    let line = stdout.trim().lines().last().unwrap_or_default();
    let v: serde_json::Value = serde_json::from_str(line)
        .map_err(|_| format!("basalt-manager pair printed something unexpected: {}", &line[..line.len().min(200)]))?;
    Ok(PairResult {
        token: v["token"].as_str().unwrap_or_default().to_string(),
        device: v["device"].as_str().unwrap_or_default().to_string(),
        fingerprint: v["fingerprint"].as_str().unwrap_or_default().to_string(),
        port: v["port"].as_u64().unwrap_or(7443) as u16,
        name: v["name"].as_str().unwrap_or_default().to_string(),
    })
}

async fn pair_with_retry<F, Fut>(mut attempt: F, tries: usize, delay_ms: u64) -> Result<PairResult, String>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<Output, String>>,
{
    let mut last = "not tried".to_string();
    for _ in 0..tries {
        match attempt().await {
            Ok(out) => match parse_pair_output(&out.stdout) {
                Ok(p) => return Ok(p),
                Err(e) => last = e,
            },
            Err(e) => last = e,
        }
        tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
    }
    Err(format!("The Manager was installed but did not answer a pairing request: {last}"))
}

fn sha256_file(file: &Path) -> Result<String, String> {
    let bytes = std::fs::read(file).map_err(|e| e.to_string())?;
    Ok(Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect())
}

/// Install the Manager on the remote machine, start it, and pair with it inside the SSH session.
/// `binary_for` resolves the bundled Manager for the detected system; progress is reported per step.
pub async fn install_over_ssh<F>(
    o: &InstallOptions,
    binary_for: &[(&'static str, &'static str, std::path::PathBuf)],
    on_progress: &F,
    pair_delay_ms: u64,
) -> Result<(PairResult, RemoteSystem), String>
where
    F: Fn(InstallProgress),
{
    let step = |name: &str| on_progress(InstallProgress { step: name.to_string(), output: String::new() });
    step("Detect the system");
    let system = detect_system(&o.target).await?;
    on_progress(InstallProgress {
        step: "Detect the system".into(),
        output: format!("{:?} {}", system.os, system.arch),
    });
    step("Find the bundled Manager");
    let os_name = match system.os {
        RemoteOs::Linux => "linux",
        RemoteOs::Windows => "windows",
    };
    let binary = binary_for
        .iter()
        .find(|(os, arch, _)| *os == os_name && *arch == system.arch)
        .map(|(_, _, p)| p.clone())
        .ok_or_else(|| {
            format!("no bundled Manager for {os_name} {} (package the app with resources/bin)", system.arch)
        })?;
    let paired = match system.os {
        RemoteOs::Linux => install_linux(o, &binary, on_progress, pair_delay_ms).await?,
        RemoteOs::Windows => install_windows(o, &binary, on_progress, pair_delay_ms).await?,
    };
    Ok((paired, system))
}

async fn install_linux<F>(
    o: &InstallOptions,
    binary: &Path,
    on_progress: &F,
    pair_delay_ms: u64,
) -> Result<PairResult, String>
where
    F: Fn(InstallProgress),
{
    // scp may start in a different folder than the shell's home, so the upload names the folder in full.
    on_progress(InstallProgress { step: "Create folders".into(), output: String::new() });
    let dir = sh(&o.target, &format!("mkdir -p ~/{LINUX_DIR} ~/.config/systemd/user && cd ~/{LINUX_DIR} && pwd"))
        .await?
        .stdout
        .trim()
        .to_string();
    if !dir.starts_with('/') {
        return Err(format!(
            "The remote machine did not report its install folder ({}).",
            if dir.is_empty() { "nothing" } else { &dir }
        ));
    }
    on_progress(InstallProgress { step: "Upload the Manager".into(), output: String::new() });
    upload(&o.target, binary, &format!("{dir}/basalt-manager.new")).await?;
    on_progress(InstallProgress { step: "Check the upload".into(), output: String::new() });
    let want = sha256_file(binary)?;
    let got = sh(&o.target, &format!("sha256sum ~/{LINUX_BIN}.new")).await?.stdout;
    let got = got.split_whitespace().next().unwrap_or_default();
    if got != want {
        return Err(format!("The upload to {} arrived damaged (checksum {got} instead of {want}).", o.target.target));
    }
    on_progress(InstallProgress { step: "Install the Manager".into(), output: String::new() });
    sh(&o.target, &format!("chmod 755 ~/{LINUX_BIN}.new && mv -f ~/{LINUX_BIN}.new ~/{LINUX_BIN}")).await?;
    on_progress(InstallProgress { step: "Start the service".into(), output: String::new() });
    let script = format!(
        "cat > ~/.config/systemd/user/basalt-manager.service <<'EOF'\n{UNIT}EOF\n\
         export XDG_RUNTIME_DIR=\"${{XDG_RUNTIME_DIR:-/run/user/$(id -u)}}\"\n\
         systemctl --user daemon-reload && systemctl --user enable basalt-manager && systemctl --user restart basalt-manager"
    );
    sh(&o.target, &script).await?;
    on_progress(InstallProgress { step: "Keep it running after logout".into(), output: String::new() });
    match sh(&o.target, "loginctl enable-linger \"$USER\"").await {
        Ok(_) => on_progress(InstallProgress { step: "Keep it running after logout".into(), output: "enabled".into() }),
        Err(e) => on_progress(InstallProgress {
            step: "Keep it running after logout".into(),
            output: format!("Not enabled ({e}). The Manager stops when you log out of that machine; run `sudo loginctl enable-linger <user>` there to keep it running."),
        }),
    }
    on_progress(InstallProgress { step: "Pair".into(), output: String::new() });
    let name = o.name.clone();
    let target = o.target.clone();
    let p = pair_with_retry(
        || {
            let target = target.clone();
            let name = name.clone();
            async move { sh(&target, &format!("~/{LINUX_BIN} pair --direct --name {}", shq(&name))).await }
        },
        10,
        pair_delay_ms,
    )
    .await?;
    on_progress(InstallProgress { step: "Pair".into(), output: format!("device {}", p.device) });
    Ok(p)
}

async fn install_windows<F>(
    o: &InstallOptions,
    binary: &Path,
    on_progress: &F,
    pair_delay_ms: u64,
) -> Result<PairResult, String>
where
    F: Fn(InstallProgress),
{
    on_progress(InstallProgress { step: "Create folders".into(), output: String::new() });
    let dir = powershell(
        &o.target,
        "$d = Join-Path $env:LOCALAPPDATA 'Basalt\\Manager'; New-Item -ItemType Directory -Force $d | Out-Null; $d",
    )
    .await?
    .stdout
    .trim()
    .to_string();
    if dir.is_empty() {
        return Err("The remote machine did not report its LOCALAPPDATA folder.".into());
    }
    on_progress(InstallProgress { step: "Stop the running Manager".into(), output: String::new() });
    // The task does not exist on a first install, so a failed stop is expected and only shown.
    let _ = powershell(&o.target, "schtasks --% /End /TN \"Basalt Manager\"").await;
    on_progress(InstallProgress { step: "Upload the Manager".into(), output: String::new() });
    upload(&o.target, binary, &format!("/{}/basalt-manager.exe", dir.replace('\\', "/"))).await?;
    on_progress(InstallProgress { step: "Check the upload".into(), output: String::new() });
    let want = sha256_file(binary)?;
    let got = powershell(
        &o.target,
        "(Get-FileHash -Algorithm SHA256 (Join-Path $env:LOCALAPPDATA 'Basalt\\Manager\\basalt-manager.exe')).Hash",
    )
    .await?
    .stdout
    .trim()
    .to_ascii_lowercase();
    if got != want {
        return Err(format!("The upload to {} arrived damaged (checksum {got} instead of {want}).", o.target.target));
    }
    on_progress(InstallProgress { step: "Start the task".into(), output: String::new() });
    powershell(
        &o.target,
        "schtasks --% /Create /SC ONLOGON /TN \"Basalt Manager\" /TR \"\\\"%LOCALAPPDATA%\\Basalt\\Manager\\basalt-manager.exe\\\" serve\" /F; \
         schtasks --% /Run /TN \"Basalt Manager\"",
    )
    .await?;
    on_progress(InstallProgress { step: "Pair".into(), output: String::new() });
    let pair_script = format!(
        "& (Join-Path $env:LOCALAPPDATA 'Basalt\\Manager\\basalt-manager.exe') pair --direct --name {}",
        psq(&o.name)
    );
    let target = o.target.clone();
    let p = pair_with_retry(
        || {
            let target = target.clone();
            let pair_script = pair_script.clone();
            async move { powershell(&target, &pair_script).await }
        },
        10,
        pair_delay_ms,
    )
    .await?;
    on_progress(InstallProgress { step: "Pair".into(), output: format!("device {}", p.device) });
    Ok(p)
}

/// An unused local TCP port.
async fn free_port() -> Result<u16, String> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.map_err(|e| e.to_string())?;
    Ok(listener.local_addr().map_err(|e| e.to_string())?.port())
}

async fn accepts(port: u16) -> bool {
    tokio::net::TcpStream::connect(("127.0.0.1", port)).await.is_ok()
}

pub struct Tunnel {
    pub port: u16,
    child: tokio::process::Child,
}

impl Tunnel {
    pub fn close(&mut self) {
        let _ = self.child.start_kill();
    }
}

/// Forward a free local port to the Manager's port on the remote machine; resolves when the local port accepts.
pub async fn open_tunnel(t: &SshTarget, remote_port: u16, timeout_ms: u64) -> Result<Tunnel, String> {
    let port = free_port().await?;
    let mut args: Vec<String> =
        vec!["-N".into(), "-o".into(), "ExitOnForwardFailure=yes".into(), "-o".into(), "ServerAliveInterval=15".into()];
    args.extend(ssh_base(t));
    args.push("-L".into());
    args.push(format!("127.0.0.1:{port}:127.0.0.1:{remote_port}"));
    args.push(t.target.clone());
    let mut cmd = Command::new("ssh");
    cmd.args(&args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| format!("could not start ssh: {e}"))?;
    let stderr_buf = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    if let Some(mut pipe) = child.stderr.take() {
        let buf = stderr_buf.clone();
        tokio::spawn(async move {
            let mut chunk = vec![0u8; 4096];
            loop {
                match pipe.read(&mut chunk).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let mut s = buf.lock().unwrap();
                        s.push_str(&String::from_utf8_lossy(&chunk[..n]));
                        if s.len() > 2000 {
                            let cut = s.len() - 2000;
                            s.drain(..cut);
                        }
                    }
                }
            }
        });
    }
    let mut tunnel = Tunnel { port, child };
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_millis(timeout_ms);
    loop {
        if let Ok(Some(_)) = tunnel.child.try_wait() {
            let err = stderr_buf.lock().unwrap().clone();
            return Err(format!(
                "The SSH tunnel to {} closed: {}. Check that the machine is reachable and your key is loaded.",
                t.target,
                if err.trim().is_empty() { "no message".to_string() } else { err.trim().to_string() }
            ));
        }
        if accepts(port).await {
            return Ok(tunnel);
        }
        if tokio::time::Instant::now() > deadline {
            let _ = tunnel.child.start_kill();
            return Err(format!(
                "The SSH tunnel to {} did not open within {} seconds. {}",
                t.target,
                timeout_ms / 1000,
                stderr_buf.lock().unwrap().trim()
            ));
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
}

/// The concrete `Host` entries of an ssh config file (no wildcards or negations).
pub fn list_ssh_hosts(config_path: &Path) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(config_path) else { return Vec::new() };
    let mut hosts: Vec<String> = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim_start();
        let Some(rest) = trimmed.to_ascii_lowercase().strip_prefix("host ").map(|_| trimmed[5..].to_string()) else {
            continue;
        };
        for h in rest.split_whitespace() {
            if !h.contains(['*', '?', '!']) && !hosts.iter().any(|x| x == h) {
                hosts.push(h.to_string());
            }
        }
    }
    hosts
}

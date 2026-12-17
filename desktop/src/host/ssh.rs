pub(super) mod upgrade;
use super::process::{asset, command, pair_reply};
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use std::path::Path;
use tokio::net::{TcpListener, TcpStream};
use tokio::process::{Child, Command};
const DETECT: &str = "Detect the system";
const FIND: &str = "Find the bundled Manager";
const LINUX: [&str; 9] = [
    DETECT,
    FIND,
    "Create folders",
    "Upload the Manager",
    "Check the upload",
    "Install the Manager",
    "Start the service",
    "Keep it running after logout",
    "Pair",
];
const WINDOWS: [&str; 8] = [
    DETECT,
    FIND,
    "Create folders",
    "Upload the Manager",
    "Check the upload",
    "Install the Manager",
    "Start the task",
    "Pair",
];
const DIR: &str = ".local/share/basalt-manager/bin";
const SERVICE: &str = r#"cat > ~/.config/systemd/user/basalt-manager.service <<'EOF'
[Unit]
Description=Basalt Manager
After=network-online.target

[Service]
ExecStart=%h/.local/share/basalt-manager/bin/basalt-manager serve
Restart=on-failure

[Install]
WantedBy=default.target
EOF
export XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"
systemctl --user daemon-reload && systemctl --user enable basalt-manager && systemctl --user restart basalt-manager"#;
const CREATE_DIR: &str =
    r#"$d = Join-Path $env:LOCALAPPDATA 'Basalt\Manager'; New-Item -ItemType Directory -Force $d | Out-Null; $d"#;
const CHECK_FILE: &str =
    r#"(Get-FileHash -Algorithm SHA256 (Join-Path $env:LOCALAPPDATA 'Basalt\Manager\basalt-manager.new')).Hash"#;
const START_TASK: &str = r#"$ErrorActionPreference='Stop';
$a=New-ScheduledTaskAction -Execute (Join-Path $env:LOCALAPPDATA 'Basalt\Manager\basalt-manager.exe') -Argument 'serve';
Register-ScheduledTask -TaskName 'Basalt Manager' -Action $a -Trigger (New-ScheduledTaskTrigger -AtLogOn) -Force | Out-Null;
Start-ScheduledTask -TaskName 'Basalt Manager'"#;
fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}
fn ps(script: &str) -> String {
    let bytes = script.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>();
    format!("powershell -NoProfile -NonInteractive -EncodedCommand {}", STANDARD.encode(bytes))
}
struct Target<'a> {
    name: &'a str,
    args: Vec<&'a str>,
}
impl<'a> Target<'a> {
    fn new(name: &'a str, args: &'a V) -> Result<Self> {
        ensure!(!name.is_empty() && !name.starts_with('-') && !name.contains(['\r', '\n', '\0']), "Invalid SSH host.");
        Ok(Self { name, args: list(args).iter().map(text).collect() })
    }
    fn cmd(&self, scp: bool) -> Command {
        let mut c = command(if scp { "scp" } else { "ssh" });
        c.args(["-o", "BatchMode=yes"]).args(self.args.iter().map(|&a| if scp && a == "-p" { "-P" } else { a }));
        c
    }
    async fn execute(&self, script: &str, windows: bool) -> Result<std::process::Output> {
        let line = if windows { ps(script) } else { format!("sh -c {}", quote(script)) };
        Ok(self.cmd(false).arg(self.name).arg(line).output().await?)
    }
    fn answer(&self, o: std::process::Output) -> Result<String> {
        if !o.status.success() {
            let stderr = String::from_utf8_lossy(&o.stderr);
            let host = self.name.rsplit('@').next().unwrap_or(self.name);
            if o.status.code() == Some(255) {
                let reason = stderr.to_ascii_lowercase();
                if reason.contains("could not resolve hostname") {
                    bail!("Couldn’t find “{host}”. Check the hostname or try its IP address.");
                }
                if reason.contains("permission denied") {
                    bail!("SSH couldn’t sign in to “{host}”. Check the username and SSH key.");
                }
                if reason.contains("connection timed out") || reason.contains("operation timed out") {
                    bail!("The connection to “{host}” timed out. Check the address and network.");
                }
                if reason.contains("connection refused") {
                    bail!("“{host}” refused the connection. Check that SSH is running and the port is correct.");
                }
            }
            ensure!(!stderr.trim().is_empty(), "SSH failed on “{host}” ({}).", o.status);
            bail!("{}", stderr.trim());
        }
        Ok(String::from_utf8(o.stdout)?.trim().into())
    }
    async fn run(&self, script: &str, windows: bool) -> Result<String> {
        self.answer(self.execute(script, windows).await?)
    }
    async fn upload(&self, bin: &Path, path: &str) -> Result<()> {
        let o = self.cmd(true).arg(bin).arg(format!("{}:{path}", self.name)).output().await?;
        ensure!(o.status.success(), "Upload failed. {}", String::from_utf8_lossy(&o.stderr).trim());
        Ok(())
    }
    async fn detect(&self) -> Result<(&'static str, &'static str)> {
        let probe = self.execute("uname -sm", false).await?;
        // OpenSSH exits with 255 on connection failure. Only try PowerShell if the remote command ran.
        let answer = match probe.status.code() {
            Some(0 | 255) | None => self.answer(probe)?,
            _ => self.run("[Environment]::OSVersion.Platform; $env:PROCESSOR_ARCHITECTURE", true).await?,
        };
        let mut parts = answer.split_whitespace();
        let os = match parts.next() {
            Some("Linux") => "linux",
            Some("Win32NT") => "windows",
            _ => bail!("Unsupported system: {answer}"),
        };
        let arch = match parts.next().unwrap_or_default().to_lowercase().as_str() {
            "x86_64" | "amd64" => "x64",
            "arm64" | "aarch64" => "arm64",
            _ => bail!("Unsupported processor: {answer}"),
        };
        Ok((os, arch))
    }
}
pub async fn tunnel(m: &V) -> Result<(u16, Child)> {
    let target = Target::new(text(&m["sshTarget"]), &m["sshArgs"])?;
    let bind = TcpListener::bind("127.0.0.1:0").await?;
    let local = bind.local_addr()?.port();
    drop(bind);
    let forward = format!("127.0.0.1:{local}:127.0.0.1:{}", port(&m["port"])?);
    let mut child = target
        .cmd(false)
        .args(["-N", "-o", "ExitOnForwardFailure=yes", "-o", "ServerAliveInterval=15", "-L", &forward, target.name])
        .spawn()?;
    for _ in 0..200 {
        ensure!(child.try_wait()?.is_none(), "The SSH tunnel closed. Check the host and your SSH key.");
        if TcpStream::connect(("127.0.0.1", local)).await.is_ok() {
            return Ok((local, child));
        }
        sleep(Duration::from_millis(100)).await;
    }
    bail!("The SSH tunnel did not open in time.")
}
pub async fn install(host: &Host, a: &V) -> Result<V> {
    let t = Target::new(text(&a[0]), &a[1])?;
    let report = |step: &str, done: bool, output: &str, plan: &[&str]| {
        push(&host.out, "pair:progress", json!({"progressId":a[2],"step":step,"done":done,"output":output,"plan":plan}))
    };
    report(DETECT, false, "", &[]).await?;
    let (os, arch) = t.detect().await?;
    let win = os == "windows";
    let plan: &[&str] = if win { &WINDOWS } else { &LINUX };
    report(DETECT, true, &format!("{os} {arch}"), plan).await?;
    // A second computer pairing to an installed Manager must not replace a live or newer binary.
    let existing = if win {
        t.run(
            r#"if (Test-Path (Join-Path $env:LOCALAPPDATA 'Basalt\Manager\basalt-manager.exe')) { 'installed' }"#,
            true,
        )
        .await?
    } else {
        t.run(&format!("if test -x ~/{DIR}/basalt-manager; then echo installed; fi"), false).await?
    } == "installed";
    let target = format!("{os}-{arch}");
    report(FIND, false, "", &[]).await?;
    let bin = asset(&host.profile, "manager", &target).await?;
    let sha = crate::bundle::find("manager", &target)?.sha;
    report(FIND, true, "", &[]).await?;
    let mut dir = String::new();
    let staged = format!("install-{:032x}.new", rand::random::<u128>());
    for &step in &plan[2..] {
        report(step, false, "", &[]).await?;
        let output = match step {
            "Start the service" if existing => t.run("systemctl --user start basalt-manager.service",false).await?,
            "Start the task" if existing => t.run("$ErrorActionPreference='Stop'; if ((Get-ScheduledTask -TaskName 'Basalt Manager').State -ne 'Running') { Start-ScheduledTask -TaskName 'Basalt Manager' }",true).await?,
            _ if existing && step != "Pair" => "Already installed".into(),
            "Create folders" => {
                dir = if win {
                    t.run(CREATE_DIR, true).await?
                } else {
                    t.run(&format!("mkdir -p ~/{DIR} ~/.config/systemd/user && cd ~/{DIR} && pwd"), false).await?
                };
                ensure!(
                    !dir.contains(['\n', '\r'])
                        && if win { dir.as_bytes().get(1) == Some(&b':') } else { dir.starts_with('/') },
                    "Invalid install directory."
                );
                dir.clone()
            }
            "Upload the Manager" => {
                let path = if win {
                    format!("/{}/{staged}", dir.replace('\\', "/"))
                } else {
                    format!("{dir}/{staged}")
                };
                t.upload(&bin, &path).await?;
                String::new()
            }
            "Check the upload" => {
                let got = if win {
                    t.run(&CHECK_FILE.replace("basalt-manager.new",&staged), true).await?
                } else {
                    t.run(&format!("sha256sum ~/{DIR}/{staged}"), false).await?
                };
                ensure!(
                    got.split_whitespace().next().is_some_and(|s| s.eq_ignore_ascii_case(sha)),
                    "The uploaded Manager failed the checksum check."
                );
                "checksum matches".into()
            }
            "Install the Manager" if win => t.run(&format!(r#"$ErrorActionPreference='Stop'; $d=Join-Path $env:LOCALAPPDATA 'Basalt\Manager'; Move-Item -LiteralPath (Join-Path $d '{staged}') -Destination (Join-Path $d 'basalt-manager.exe')"#),true).await?,
            "Install the Manager" => {
                let command =
                    format!("cd ~/{DIR} && chmod 700 {staged} && ln {staged} basalt-manager && rm {staged}");
                t.run(&command, false).await?
            }
            "Start the service" => t.run(SERVICE, false).await?,
            "Keep it running after logout" => match t.run("loginctl enable-linger \"$USER\"", false).await {
                Ok(_) => "enabled".into(),
                Err(e) => format!("Not enabled ({e}). The Manager stops when you log out."),
            },
            "Start the task" => t.run(START_TASK, true).await?,
            "Pair" => {
                let script = if win {
                    format!(
                        r#"& (Join-Path $env:LOCALAPPDATA 'Basalt\Manager\basalt-manager.exe') pair --direct --name '{}'"#,
                        host.name.replace('\'', "''")
                    )
                } else {
                    format!("~/{DIR}/basalt-manager pair --direct --name {}", quote(&host.name))
                };
                for attempt in 0..10 {
                    match t.run(&script, win).await.and_then(|v| pair_reply(v.as_bytes())) {
                        Ok(mut m) => {
                            m["kind"] = json!("ssh");
                            m["host"] = json!(t.name.rsplit('@').next());
                            m["sshTarget"] = a[0].clone();
                            m["sshArgs"] = a[1].clone();
                            report(step, true, "", &[]).await?;
                            return Ok(m);
                        }
                        Err(e) if attempt == 9 => return Err(e),
                        _ => sleep(Duration::from_secs(1)).await,
                    }
                }
                unreachable!()
            }
            _ => bail!("Unknown installation step."),
        };
        report(step, true, &output, &[]).await?;
    }
    bail!("The installation did not pair.")
}

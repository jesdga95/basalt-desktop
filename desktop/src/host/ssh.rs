pub(super) mod upgrade;
use super::process::{asset, command, pair_reply};
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use std::path::Path;
use tokio::net::{TcpListener, TcpStream};
use tokio::process::{Child, Command};
use upgrade::{USER_SYSTEMD, WINDOWS_PRINCIPAL};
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
/// What the check of a staged Manager prints when one already listens here, and what the step then reports.
const RUNNING_MARK: &str = "BASALT_RUNNING_HERE";
const RUNNING: &str = "A Basalt Manager is already running here; pairing with it";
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
@USER_SYSTEMD@
systemctl --user daemon-reload && systemctl --user enable basalt-manager && systemctl --user restart basalt-manager"#;
const CREATE_DIR: &str =
    r#"$d = Join-Path $env:LOCALAPPDATA 'Basalt\Manager'; New-Item -ItemType Directory -Force $d | Out-Null; $d"#;
const CHECK_FILE: &str =
    r#"(Get-FileHash -Algorithm SHA256 (Join-Path $env:LOCALAPPDATA 'Basalt\Manager\basalt-manager.new')).Hash"#;
/// Starts at boot, so the Manager runs while nobody is signed in.
const START_TASK: &str = r#"$ErrorActionPreference='Stop';
@PRINCIPAL@;
$a=New-ScheduledTaskAction -Execute (Join-Path $env:LOCALAPPDATA 'Basalt\Manager\basalt-manager.exe') -Argument 'serve';
Register-ScheduledTask -TaskName 'Basalt Manager' -Action $a -Trigger (New-ScheduledTaskTrigger -AtStartup) -Principal $principal -Force | Out-Null;
Start-ScheduledTask -TaskName 'Basalt Manager'"#;
/// Prints the installed Manager's `--version` when its task exists, else nothing. The task's own settings are the
/// user's: a working install is never replaced for them.
const PROBE_TASK: &str = r#"$e = Join-Path $env:LOCALAPPDATA 'Basalt\Manager\basalt-manager.exe'
$t = Get-ScheduledTask -TaskName 'Basalt Manager' -ErrorAction SilentlyContinue
if ($t -and (Test-Path -LiteralPath $e -PathType Leaf)) {
    try { & $e --version } catch {}
}"#;
const START_EXISTING_TASK: &str = r#"$ErrorActionPreference='Stop'
if ((Get-ScheduledTask -TaskName 'Basalt Manager').State -ne 'Running') {
    Start-ScheduledTask -TaskName 'Basalt Manager'
}"#;
/// Stop a running task first: Windows cannot replace a running executable.
const INSTALL_WINDOWS: &str = r#"$ErrorActionPreference='Stop'
$d = Join-Path $env:LOCALAPPDATA 'Basalt\Manager'
if (Get-ScheduledTask -TaskName 'Basalt Manager' -ErrorAction SilentlyContinue) {
    Stop-ScheduledTask -TaskName 'Basalt Manager'
    Start-Sleep -Seconds 1
}
Move-Item -Force -LiteralPath (Join-Path $d '@STAGED@') -Destination (Join-Path $d 'basalt-manager.exe')"#;
/// Prints the installed Manager's `--version` when its unit exists, else nothing. The unit's text is the user's:
/// a working install is never replaced for it.
fn linux_probe() -> String {
    format!(
        "b=~/{DIR}/basalt-manager; \
         if test -f ~/.config/systemd/user/basalt-manager.service && test -f \"$b\" && test -x \"$b\"; \
         then \"$b\" --version 2>/dev/null || true; fi"
    )
}
/// An atomic rename over a file an earlier attempt left at the target path. POSIX `mv` renames over a file in place
/// (rename(2)); only a directory there would take the file inside it, so that fails instead.
fn linux_install(staged: &str) -> String {
    format!(
        "cd ~/{DIR} && chmod 700 {staged} && if test -d basalt-manager; \
         then echo 'A folder named basalt-manager is in the way.' >&2; exit 1; fi && mv -f {staged} basalt-manager"
    )
}
/// The installed version from a probe's output: a complete install the app keeps and updates in place.
fn installed(probe: &str) -> Option<semver::Version> {
    semver::Version::parse(probe.trim().strip_prefix("basalt-manager ")?).ok()
}
fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}
fn ps(script: &str) -> String {
    let bytes = script.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>();
    format!("powershell -NoProfile -NonInteractive -EncodedCommand {}", STANDARD.encode(bytes))
}
/// What PowerShell said on stderr. Over SSH it writes its errors as CLIXML; keep the message, without the position and
/// category lines after it.
fn powershell_error(stderr: &str) -> String {
    let Some((_, xml)) = stderr.split_once("#< CLIXML") else { return stderr.trim().into() };
    let said: String =
        xml.split("<S S=\"Error\">").skip(1).filter_map(|part| part.split_once("</S>")).map(|(s, _)| s).collect();
    let said = said.replace("_x000D_", "").replace("_x000A_", "\n");
    let said = said.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&amp;", "&");
    let lines = said.lines().map(str::trim).take_while(|l| !l.starts_with("At line:") && !l.starts_with('+'));
    lines.filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ")
}
/// Start the Manager's installed service, or print NO_SERVICE where there is none: the Manager runs inside the app there.
/// Printed, as a PowerShell login shell turns every exit code of a command into 1.
const NO_SERVICE: &str = "no-service";
const START_SERVICE_WINDOWS: &str = r#"$ErrorActionPreference='Stop'
if (Get-ScheduledTask -TaskName 'Basalt Manager' -ErrorAction SilentlyContinue) {
    Start-ScheduledTask -TaskName 'Basalt Manager'
} else { 'no-service' }"#;
/// Selecting a server starts it. After a disconnect only a failed unit needs a start.
fn linux_start(reconnecting: bool) -> String {
    let start = if reconnecting {
        r#"state=$(systemctl --user show basalt-manager.service -p ActiveState --value) || exit 1
case "$state" in
    inactive|deactivating) echo stopped;;
    failed) systemctl --user start basalt-manager.service;;
    active|activating|reloading) :;;
    *) exit 1;;
esac"#
    } else {
        "systemctl --user start basalt-manager.service"
    };
    format!(
        "{USER_SYSTEMD}; if systemctl --user cat basalt-manager.service >/dev/null 2>&1; then\n{start}\nelse echo no-service; fi"
    )
}

#[derive(Debug, Clone)]
pub(super) struct Stopped(String);
impl std::fmt::Display for Stopped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "The Manager on “{}” is stopped. Select it in Servers to start it again.", self.0)
    }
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
            let said = powershell_error(&stderr);
            ensure!(!said.is_empty(), "SSH failed on “{host}” ({}).", o.status);
            bail!("{said}");
        }
        Ok(String::from_utf8(o.stdout)?.trim().into())
    }
    async fn run(&self, script: &str, windows: bool) -> Result<String> {
        self.answer(self.execute(script, windows).await?)
    }
    /// Start the Manager's installed service on the machine called `name`.
    async fn start_service(&self, windows: bool, name: &str, reconnecting: bool) -> Result<()> {
        let script = if windows { START_SERVICE_WINDOWS.into() } else { linux_start(reconnecting) };
        let o = self.execute(&script, windows).await?;
        let connected = !matches!(o.status.code(), Some(255) | None);
        match self.answer(o) {
            Ok(said) if said == "stopped" => bail!(Stopped(name.into())),
            Ok(said) => ensure!(said != NO_SERVICE, "Basalt is not running on “{name}”. Open it on that computer."),
            Err(e) if connected => {
                eprintln!("Start the Manager on {name}: {e}");
                bail!("The Manager on “{name}” did not start. Its service log on that computer says why.");
            }
            Err(e) => return Err(e),
        }
        Ok(())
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
        if child.try_wait()?.is_some() {
            break;
        }
        if TcpStream::connect(("127.0.0.1", local)).await.is_ok() {
            return Ok((local, child));
        }
        sleep(Duration::from_millis(100)).await;
    }
    bail!("“{}” does not answer over SSH. Check that it is on and that your SSH key works.", text(&m["name"]))
}
pub async fn install(host: &Host, a: &V) -> Result<V> {
    let t = Target::new(text(&a[0]), &a[1])?;
    let report = |step: &str, done: bool, output: &str, plan: &[&str]| {
        push(&host.out, "pair:progress", json!({"progressId":a[2],"step":step,"done":done,"output":output,"plan":plan}))
    };
    let finish = |step: &str, output: &str, warn: bool| {
        push(
            &host.out,
            "pair:progress",
            json!({"progressId":a[2],"step":step,"done":true,"warn":warn,"output":output,"plan":[]}),
        )
    };
    report(DETECT, false, "", &[]).await?;
    let (os, arch) = t.detect().await?;
    let win = os == "windows";
    let plan: &[&str] = if win { &WINDOWS } else { &LINUX };
    report(DETECT, true, &format!("{os} {arch}"), plan).await?;
    // A complete install stays: a second computer must not replace a live or newer Manager, and an older one updates
    // in place once paired. Anything less (no service, a leftover file, a binary that does not run) is installed again.
    let probe = if win { t.run(PROBE_TASK, true).await? } else { t.run(&linux_probe(), false).await? };
    let existing = installed(&probe);
    let target = format!("{os}-{arch}");
    report(FIND, false, "", &[]).await?;
    let bin = asset(&host.profile, "manager", &target).await?;
    let sha = crate::bundle::find("manager", &target)?.sha;
    report(FIND, true, "", &[]).await?;
    let mut dir = String::new();
    // a Manager already listens on this computer (the app's own local one): the upload pairs with it, nothing is installed
    let mut running = false;
    let suffix = if win { "exe" } else { "new" };
    let staged = format!("install-{:032x}.{suffix}", rand::random::<u128>());
    for &step in &plan[2..] {
        let mut warn = false;
        report(step, false, "", &[]).await?;
        let output = match step {
            "Install the Manager" | "Start the service" | "Start the task" | "Keep it running after logout"
                if running =>
            {
                RUNNING.into()
            }
            "Start the service" if existing.is_some() => {
                t.run(&format!("{USER_SYSTEMD}; systemctl --user start basalt-manager.service"), false).await?
            }
            "Start the task" if existing.is_some() => t.run(START_EXISTING_TASK, true).await?,
            "Create folders" | "Upload the Manager" | "Check the upload" | "Install the Manager"
                if let Some(version) = &existing =>
            {
                format!("Already installed ({version})")
            }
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
                let path =
                    if win { format!("/{}/{staged}", dir.replace('\\', "/")) } else { format!("{dir}/{staged}") };
                t.upload(&bin, &path).await?;
                String::new()
            }
            "Check the upload" => {
                let got = if win {
                    t.run(&CHECK_FILE.replace("basalt-manager.new", &staged), true).await?
                } else {
                    t.run(&format!("sha256sum ~/{DIR}/{staged}"), false).await?
                };
                if !got.split_whitespace().next().is_some_and(|s| s.eq_ignore_ascii_case(sha)) {
                    if !win {
                        let _ = t.run(&format!("rm -f ~/{DIR}/{staged}"), false).await;
                    }
                    bail!("The uploaded Manager failed the checksum check.");
                }
                // Ask the verified upload to check the configured listeners before installing a service.
                if win {
                    let check = r#"$p = Join-Path $env:LOCALAPPDATA 'Basalt\Manager\@STAGED@'
& $p check-port
if ($LASTEXITCODE -eq 3) { 'BASALT_RUNNING_HERE' } elseif ($LASTEXITCODE -ne 0) { Remove-Item -LiteralPath $p; exit 1 }"#;
                    running = t.run(&check.replace("@STAGED@", &staged), true).await?.contains(RUNNING_MARK);
                } else {
                    let check = format!(
                        "cd ~/{DIR} && chmod 700 {staged} && (./{staged} check-port; rc=$?; if [ $rc -eq 3 ]; then echo {RUNNING_MARK}; elif [ $rc -ne 0 ]; then rm -f {staged}; exit 1; fi)"
                    );
                    running = t.run(&check, false).await?.contains(RUNNING_MARK);
                }
                if running { RUNNING.into() } else { "checksum matches".into() }
            }
            "Install the Manager" if win => t.run(&INSTALL_WINDOWS.replace("@STAGED@", &staged), true).await?,
            "Install the Manager" => t.run(&linux_install(&staged), false).await?,
            "Start the service" => t.run(&SERVICE.replace("@USER_SYSTEMD@", USER_SYSTEMD), false).await?,
            "Keep it running after logout" => match t.run("loginctl enable-linger \"$USER\"", false).await {
                Ok(_) => "enabled".into(),
                Err(e) => {
                    warn = true;
                    format!("Not enabled ({e}). The Manager stops when you log out.")
                }
            },
            "Start the task" => t.run(&START_TASK.replace("@PRINCIPAL@", WINDOWS_PRINCIPAL), true).await?,
            "Pair" => {
                let script = if win {
                    format!(
                        r#"& (Join-Path $env:LOCALAPPDATA 'Basalt\Manager\{}') pair --direct --name '{}'"#,
                        if running { &staged } else { "basalt-manager.exe" },
                        host.name.replace('\'', "''")
                    )
                } else {
                    format!(
                        "~/{DIR}/{} pair --direct --name {}",
                        if running { &staged } else { "basalt-manager" },
                        quote(&host.name)
                    )
                };
                for attempt in 0..10 {
                    match t.run(&script, win).await.and_then(|v| pair_reply(v.as_bytes())) {
                        Ok(mut m) => {
                            if running {
                                let rm = if win {
                                    format!(
                                        r"Remove-Item -LiteralPath (Join-Path $env:LOCALAPPDATA 'Basalt\Manager\{staged}')"
                                    )
                                } else {
                                    format!("rm -f ~/{DIR}/{staged}")
                                };
                                let _ = t.run(&rm, win).await;
                            }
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
        finish(step, &output, warn).await?;
    }
    bail!("The installation did not pair.")
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn sh(home: &Path, script: &str) -> String {
        let o = std::process::Command::new("sh").arg("-c").arg(script).env("HOME", home).output().unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap().trim().into()
    }

    fn executable(path: &Path, body: &str) {
        std::fs::write(path, body).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
    }

    #[test]
    fn reconnect_respects_a_clean_stop_but_recovers_a_failed_service() {
        let dir = tempfile::tempdir().unwrap();
        let run = |state: &str, reconnecting| {
            let systemctl = r#"
systemctl() {
    case "$2" in
        cat) test "$unit" != missing;;
        show) echo "$unit";;
        start) echo started;;
        *) exit 2;;
    esac
}"#;
            sh(dir.path(), &format!("unit={state}\n{systemctl}\n{}", linux_start(reconnecting)))
        };
        assert_eq!(run("inactive", true), "stopped");
        assert_eq!(run("deactivating", true), "stopped");
        assert_eq!(run("failed", true), "started");
        assert_eq!(run("active", true), "");
        assert_eq!(run("activating", true), "");
        assert_eq!(run("inactive", false), "started");
        assert_eq!(run("missing", true), NO_SERVICE);
    }

    #[test]
    fn powershell_errors_are_shown_without_their_xml() {
        let xml = concat!(
            "#< CLIXML\r\n<Objs Version=\"1.1.0.1\" xmlns=\"http://schemas.microsoft.com/powershell/2004/04\">",
            "<Obj S=\"progress\" RefId=\"0\"><MS><PR N=\"Record\"><AV>Preparing modules for first use.</AV></PR></MS></Obj>",
            "<S S=\"Error\">Start-ScheduledTask : The system cannot find the file &quot;a&amp;b&quot;._x000D__x000A_</S>",
            "<S S=\"Error\">At line:1 char:32_x000D__x000A_</S><S S=\"Error\">+ ... Start-ScheduledTask_x000D__x000A_</S>",
            "<S S=\"Error\">    + CategoryInfo          : ObjectNotFound_x000D__x000A_</S></Objs>"
        );
        assert_eq!(powershell_error(xml), "Start-ScheduledTask : The system cannot find the file \"a&b\".");
        assert_eq!(powershell_error(" plain text\n"), "plain text");
    }
    #[test]
    fn only_a_complete_install_is_kept_and_anything_less_is_repaired() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let bin = home.join(DIR);
        let units = home.join(".config/systemd/user");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&units).unwrap();
        let manager = bin.join("basalt-manager");
        let probe = || installed(&sh(home, &linux_probe()));
        // An upload that stopped before the binary was installed: nothing to keep.
        assert_eq!(probe(), None);
        // A leftover that is not executable, then a binary without its service.
        std::fs::write(&manager, b"partial").unwrap();
        let unit = SERVICE.split("<<'EOF'\n").nth(1).unwrap().split("\nEOF").next().unwrap();
        std::fs::write(units.join("basalt-manager.service"), unit).unwrap();
        assert_eq!(probe(), None);
        std::fs::remove_file(units.join("basalt-manager.service")).unwrap();
        executable(&manager, "#!/bin/sh\necho basalt-manager 0.1.0\n");
        assert_eq!(probe(), None);
        // The service and a working binary: kept.
        std::fs::write(units.join("basalt-manager.service"), unit).unwrap();
        assert_eq!(probe(), Some(semver::Version::new(0, 1, 0)));
        // So is a working install whose unit the user changed: it updates through the upgrade's own checks.
        let custom = format!(
            "[Service]\nEnvironment=RUST_LOG=debug\nExecStart={}/basalt-manager serve --lan\nNice=5\n",
            bin.display()
        );
        std::fs::write(units.join("basalt-manager.service"), custom).unwrap();
        assert_eq!(probe(), Some(semver::Version::new(0, 1, 0)));
        // A binary that does not run is installed again.
        executable(&manager, "#!/bin/sh\nexit 1\n");
        assert_eq!(probe(), None);
        // The install replaces a leftover in one rename.
        std::fs::set_permissions(&manager, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::fs::write(bin.join("install-1.new"), b"new").unwrap();
        sh(home, &linux_install("install-1.new"));
        assert_eq!(std::fs::read(&manager).unwrap(), b"new");
        assert_eq!(std::fs::metadata(&manager).unwrap().permissions().mode() & 0o777, 0o700);
        assert!(!bin.join("install-1.new").exists());
        // A folder in its place is not moved into.
        std::fs::remove_file(&manager).unwrap();
        std::fs::create_dir(&manager).unwrap();
        std::fs::write(bin.join("install-2.new"), b"new").unwrap();
        let script = linux_install("install-2.new");
        let o = std::process::Command::new("sh").arg("-c").arg(script).env("HOME", home).output().unwrap();
        assert!(!o.status.success());
        assert!(bin.join("install-2.new").exists() && std::fs::read_dir(&manager).unwrap().next().is_none());
    }
}

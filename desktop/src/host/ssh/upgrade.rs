//! Only an actual connection can update a Manager. Peeking at the machine list and uninstalling never do.
//! Connecting only checks the version; the update itself runs beside the connection and reports `manager:update`.
use super::*;
use semver::Version;

const VERSION: &str = env!("CARGO_PKG_VERSION");
/// How often a machine that is in use is asked again.
const RETRY: Duration = Duration::from_secs(15);
/// The exit code of a Manager upgrade that did not start because the machine is in use (manager/src/upgrade.rs).
const BUSY_EXIT: i32 = 75;

/// The Manager version to update from, or None when the running Manager can stay. Only a Manager speaking a newer
/// protocol than this Desktop blocks: an older one is replaced from the bundle (docs/protocol.md, "Updates").
fn upgrade_from(hello: &V, current: &str) -> Result<Option<Version>> {
    ensure!(hello["product"] == "basalt-manager", "This is not a Basalt Manager.");
    let ours = u64::from(basalt_common::MANAGER_PROTOCOL);
    let protocol = hello["protocol"].as_u64().context("This is not a Basalt Manager.")?;
    ensure!(protocol <= ours, "This Manager is newer than Basalt Desktop. Update Basalt Desktop to use it.");
    let running = Version::parse(text(&hello["version"])).context("This is not a Basalt Manager.")?;
    let older = running < Version::parse(current)?;
    // An older protocol always ships with an older version. Anything else is a build the bundle cannot replace.
    ensure!(
        protocol == ours || older,
        "This Manager does not match Basalt Desktop. Add the machine again to reinstall it."
    );
    Ok(older.then_some(running))
}

async fn hello(remote: &Remote) -> Result<V> {
    tokio::time::timeout(Duration::from_secs(10), remote.call("GET", "/m/v1/hello", &V::Null)).await?
}

/// systemd's user manager needs XDG_RUNTIME_DIR, which SSH sessions on hosts without pam_systemd lack.
pub(super) const USER_SYSTEMD: &str = r#"export XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}""#;

/// Check the Manager behind a new connection, starting its stopped service, and queue an update when it is older.
pub(in crate::host) async fn negotiate(host: &Host, m: &V, remote: &Remote) -> Result<()> {
    let ssh = m["kind"] == "ssh" && m["lan"] != true;
    let updating = host.upgrading.lock().unwrap().contains(text(&m["id"]));
    let info = match hello(remote).await {
        Ok(info) => info,
        // The update stops the service for a moment. Starting it here would race the swap.
        Err(_) if updating => bail!("Updating the Manager."),
        Err(e)
            if ssh
                && e.downcast_ref::<reqwest::Error>().is_some_and(|e| e.is_connect())
                && !e.chain().any(|cause| cause.is::<rustls::Error>()) =>
        {
            // Start only a previously installed service. Never overwrite an unreachable server.
            let target = Target::new(text(&m["sshTarget"]), &m["sshArgs"])?;
            let (os, _) = target.detect().await?;
            if os == "windows" {
                target
                    .run("$ErrorActionPreference='Stop'; Start-ScheduledTask -TaskName 'Basalt Manager'", true)
                    .await?;
            } else {
                target.run(&format!("{USER_SYSTEMD}; systemctl --user start basalt-manager.service"), false).await?;
            }
            let mut result = Err(e);
            for _ in 0..10 {
                sleep(Duration::from_millis(250)).await;
                result = hello(remote).await;
                if result.is_ok() {
                    break;
                }
            }
            result?
        }
        Err(e) => return Err(e),
    };
    if upgrade_from(&info, VERSION)?.is_some() && ssh {
        host.queue_upgrade(m);
    }
    Ok(())
}

/// One round of an update: the Manager is current, was busy, or was just replaced.
#[derive(Debug, PartialEq)]
enum Round {
    Current,
    Busy,
    Replaced,
}

/// What the update reports to the window, sent only when it changes: "updating", "waiting", then "done" or "failed".
#[derive(Default)]
struct Shown(Option<&'static str>);
impl Shown {
    /// The state to send for this round, if it differs from the last one sent.
    fn next(&mut self, state: &'static str) -> Option<&'static str> {
        (self.0 != Some(state)).then(|| {
            self.0 = Some(state);
            state
        })
    }
}

/// Removes a machine from [`Host::upgrading`] when its update task ends, also when it panics.
struct Upgrading<'a>(&'a Host, String);
impl Drop for Upgrading<'_> {
    fn drop(&mut self) {
        self.0.upgrading.lock().unwrap().remove(&self.1);
    }
}

impl Host {
    /// Start one update task per machine. The task keeps the connection usable and waits while the engine runs.
    fn queue_upgrade(&self, m: &V) {
        let id = text(&m["id"]).to_owned();
        let Some(host) = self.this.upgrade() else { return };
        if !self.upgrading.lock().unwrap().insert(id.clone()) {
            return;
        }
        let m = m.clone();
        tokio::spawn(async move {
            let _done = Upgrading(&host, id.clone());
            host.update_manager(&id, &m).await;
        });
    }

    async fn update_manager(&self, id: &str, m: &V) {
        let mut shown = Shown::default();
        let mut replaced = false;
        loop {
            if self.removing() || self.store.lock().await.find(id).is_err() {
                return;
            }
            let (state, message) = match self.update_round(id, m, replaced, &mut shown).await {
                Ok(Round::Current) if shown.0.is_none() => return,
                Ok(Round::Current) => ("done", String::new()),
                Ok(Round::Replaced) => {
                    replaced = true;
                    continue;
                }
                Ok(Round::Busy) => ("waiting", String::new()),
                Err(e) => ("failed", message(&e)),
            };
            if let Some(state) = shown.next(state)
                && push(&self.out, "manager:update", json!({"id":id,"state":state,"message":message})).await.is_err()
            {
                return;
            }
            if state != "waiting" {
                return;
            }
            sleep(RETRY).await;
        }
    }

    async fn update_round(&self, id: &str, m: &V, replaced: bool, shown: &mut Shown) -> Result<Round> {
        let remote = self.link(id).await?;
        let info = hello(&remote).await?;
        let Some(from) = upgrade_from(&info, VERSION)? else { return Ok(Round::Current) };
        ensure!(!replaced, "The previous version is still running.");
        // The Manager repeats this check under its maintenance lock right before it stops.
        let status = remote.call("GET", "/m/v1/server", &V::Null).await?;
        if !matches!(text(&status["state"]), "stopped" | "failed") || !status["pid"].is_null() {
            return Ok(Round::Busy);
        }
        if let Some(state) = shown.next("updating") {
            push(&self.out, "manager:update", json!({"id":id,"state":state,"message":""})).await?;
        }
        let target = Target::new(text(&m["sshTarget"]), &m["sshArgs"])?;
        let platform = format!("{}-{}", text(&info["os"]), text(&info["arch"]));
        match tokio::time::timeout(Duration::from_secs(180), target.upgrade(self, &platform, &from)).await {
            Ok(result) => Ok(if result? { Round::Replaced } else { Round::Busy }),
            Err(_) => bail!("The update took too long. Basalt tries again on the next connection."),
        }
    }
}

/// The line of a failed remote script that says why: the Manager's last error line, or PowerShell's first.
fn reason(stderr: &str, windows: bool) -> String {
    let mut lines = stderr.lines().map(str::trim).filter(|l| !l.is_empty());
    let line = if windows { lines.next() } else { lines.next_back() };
    let line = line.unwrap_or("The update did not finish.");
    line.strip_prefix("basalt-manager: error: ").unwrap_or(line).to_owned()
}

impl Target<'_> {
    /// Upload the bundled Manager and run its upgrade transaction outside the SSH session. Ok(false): it was busy.
    async fn upgrade(&self, host: &Host, platform: &str, from: &Version) -> Result<bool> {
        ensure!(matches!(platform, "linux-x64" | "windows-x64"), "Unsupported SSH Manager platform.");
        let bin = asset(&host.profile, "manager", platform).await?;
        let sha = crate::bundle::find("manager", platform)?.sha;
        let win = platform == "windows-x64";
        let id = format!("{:032x}", rand::random::<u128>());
        let name = format!("upgrade-{id}");
        let dir = if win {
            self.run(
                r#"$ErrorActionPreference='Stop'; (Get-Item (Join-Path $env:LOCALAPPDATA 'Basalt\Manager')).FullName"#,
                true,
            )
            .await?
        } else {
            self.run(&format!("cd ~/{DIR} && pwd"), false).await?
        };
        ensure!(!dir.is_empty() && !dir.contains(['\r', '\n', '\0']), "Invalid Manager directory.");
        let path = if win { format!("/{}/{name}.exe", dir.replace('\\', "/")) } else { format!("{dir}/{name}") };
        self.upload(&bin, &path).await?;
        let script = if win {
            WINDOWS_UPGRADE.replace("@ID@", &id).replace("@HASH@", sha).replace("@FROM@", &from.to_string())
        } else {
            linux_upgrade(&name, sha, from)
        };
        let o = self.execute(&script, win).await?;
        if o.status.code() == Some(BUSY_EXIT) {
            return Ok(false);
        }
        if !o.status.success() && o.status.code() != Some(255) {
            bail!("{}", reason(&String::from_utf8_lossy(&o.stderr), win));
        }
        self.answer(o)?;
        Ok(true)
    }
}

/// The transient unit belongs to the user's service manager, not the SSH session: a dropped connection neither stops
/// it nor deletes the binary it runs, because the Manager opens its own executable before anything else.
fn linux_upgrade(name: &str, sha: &str, from: &Version) -> String {
    format!(
        r#"set -eu
{USER_SYSTEMD}
cd ~/{DIR}
trap 'rm -f {name}' EXIT
trap 'exit 129' HUP INT TERM
if ! echo '{sha}  {name}' | sha256sum -c --status -; then
    echo 'The uploaded Manager failed the checksum check.' >&2
    exit 1
fi
chmod 700 {name}
systemd-run --user --quiet --wait --collect -p Type=exec "$PWD/{name}" upgrade '{from}'"#
    )
}

// A separate task can finish or restore the previous binary even if the SSH transport goes away.
// Start-ScheduledTask returns before the task runs, so wait for a result other than "not yet run" (0x41303) or
// "running" (0x41301), with a deadline.
const WINDOWS_UPGRADE: &str = r#"$ErrorActionPreference='Stop'
$exe = Join-Path $env:LOCALAPPDATA 'Basalt\Manager\upgrade-@ID@.exe'
$name = 'Basalt Upgrade @ID@'
if ((Get-FileHash -Algorithm SHA256 $exe).Hash -ne '@HASH@') { throw 'The uploaded Manager failed the checksum check.' }
$action = New-ScheduledTaskAction -Execute $exe -Argument 'upgrade @FROM@'
Register-ScheduledTask -TaskName $name -Action $action | Out-Null
$result = $null
try {
    Start-ScheduledTask -TaskName $name
    $deadline = (Get-Date).AddSeconds(150)
    do {
        Start-Sleep -Milliseconds 500
        $state = (Get-ScheduledTask -TaskName $name).State
        $result = (Get-ScheduledTaskInfo -TaskName $name).LastTaskResult
        if ((Get-Date) -gt $deadline) {
            # A task for an account without a signed-in session never starts.
            if ($result -eq 0x41303) { throw 'Windows did not start the update. Sign in on that PC and try again.' }
            throw 'The update took too long.'
        }
    } while ($state -in @('Running', 'Queued') -or $result -in @(0x41301, 0x41303))
} finally {
    Unregister-ScheduledTask -TaskName $name -Confirm:$false
    # Keep the binary only while the task still runs it.
    if ($result -ne 0x41301) { Remove-Item -LiteralPath $exe -Force -ErrorAction SilentlyContinue }
}
if ($result -eq 75) { exit 75 }
if ($result -ne 0) { throw "The new Manager did not start (code $result)." }"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn older_protocols_upgrade_and_only_newer_ones_block() {
        let ours = basalt_common::MANAGER_PROTOCOL;
        let current = "1.5.0";
        let run = |protocol: u32, version: &str| {
            let h = json!({"product":"basalt-manager","protocol":protocol,"version":version});
            upgrade_from(&h, current).map(|v| v.map(|v| v.to_string()))
        };
        for version in ["1.4.0", current, "1.6.0"] {
            assert!(run(ours + 1, version).is_err(), "newer protocol, {version}");
        }
        assert_eq!(run(ours, "1.4.0").unwrap().as_deref(), Some("1.4.0"));
        assert_eq!(run(ours, current).unwrap(), None);
        assert_eq!(run(ours, "1.6.0").unwrap(), None);
        assert_eq!(run(ours - 1, "1.4.0").unwrap().as_deref(), Some("1.4.0"));
        assert!(run(ours - 1, current).is_err());
        assert!(run(ours - 1, "1.6.0").is_err());
        let mut h = json!({"product":"basalt-manager","protocol":ours,"version":"0.9.0;invalid"});
        assert!(upgrade_from(&h, current).is_err());
        h["version"] = json!("1.0.0");
        h["product"] = json!("other");
        assert!(upgrade_from(&h, current).is_err());
    }

    #[test]
    fn each_state_is_sent_once_until_it_changes() {
        let mut shown = Shown::default();
        let sent: Vec<_> = ["waiting", "waiting", "updating", "waiting", "waiting", "updating", "done"]
            .into_iter()
            .filter_map(|s| shown.next(s))
            .collect();
        assert_eq!(sent, ["waiting", "updating", "waiting", "updating", "done"]);
    }

    #[test]
    fn failures_read_as_one_line() {
        let linux = "Warning: something\nbasalt-manager: error: Manager 0.2.0 did not become healthy. Restored Manager \
                     0.1.0.\n";
        assert_eq!(reason(linux, false), "Manager 0.2.0 did not become healthy. Restored Manager 0.1.0.");
        let windows = "The uploaded Manager failed the checksum check.\nAt line:4 char:84\n+ CategoryInfo";
        assert_eq!(reason(windows, true), "The uploaded Manager failed the checksum check.");
        assert_eq!(reason("", false), "The update did not finish.");
    }

    #[test]
    fn the_linux_script_keeps_the_service_environment() {
        let script = linux_upgrade("upgrade-ab", &"0".repeat(64), &Version::new(0, 1, 0));
        assert!(script.contains(USER_SYSTEMD) && script.contains("-p Type=exec") && script.contains("'0.1.0'"));
    }
}

//! Only an actual connection can update a Manager. Peeking at the machine list and uninstalling never do.
//! Connecting checks the version. A Manager speaking this Desktop's protocol stays usable while its update runs
//! beside the connection; one speaking an older protocol gets no other request until its update finished. The update
//! reports `manager:update`, and one that failed is not tried again in this session.
use super::*;
use semver::Version;
use tokio::sync::Notify;

const VERSION: &str = env!("CARGO_PKG_VERSION");
/// How often a machine that is in use is asked again.
const RETRY: Duration = Duration::from_secs(15);
/// The exit code of a Manager upgrade that did not start because the machine is in use (manager/src/upgrade.rs).
const BUSY_EXIT: i32 = 75;

/// Manager updates of this session, by machine.
#[derive(Default)]
pub(in crate::host) struct Upgrades {
    running: HashMap<String, Arc<Notify>>,
    /// Updates that failed. The working version stays, and the same update is not tried again.
    failed: HashMap<String, Failed>,
}
struct Failed {
    from: Version,
    to: &'static str,
    reason: String,
}
impl Upgrades {
    pub(in crate::host) fn running(&self, id: &str) -> bool {
        self.running.contains_key(id)
    }
    /// Why the update of `id` from `from` to this build failed in this session, if it did.
    fn failed(&self, id: &str, from: &Version) -> Option<&str> {
        self.failed.get(id).filter(|f| f.from == *from && f.to == VERSION).map(|f| f.reason.as_str())
    }
}

/// What a Manager that answered `hello` may do.
#[derive(Debug, PartialEq)]
enum Plan {
    /// Current: use it.
    Use,
    /// Same protocol, older version: use it, and update it beside the connection.
    Update(Version),
    /// Older protocol: update it before anything else talks to it.
    UpdateFirst(Version),
}

/// Only a Manager speaking a newer protocol than this Desktop blocks for good: an older one is replaced from the
/// bundle (docs/protocol.md, "Updates").
fn plan(hello: &V, current: &str) -> Result<Plan> {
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
    Ok(match (older, protocol == ours) {
        (false, _) => Plan::Use,
        (true, true) => Plan::Update(running),
        (true, false) => Plan::UpdateFirst(running),
    })
}

/// Only startup reads and the stream wait for this condition. Other requests fail immediately.
#[derive(Debug)]
pub(in crate::host) struct Updating;
impl std::fmt::Display for Updating {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Updating the Manager.")
    }
}

/// Whether requests may reach this Manager now, given its plan and this session's updates. `queue` starts a due
/// update over SSH.
fn decide(host: &Host, m: &V, plan: &Plan, queue: bool) -> Result<()> {
    let id = text(&m["id"]);
    let ssh = m["kind"] == "ssh" && m["lan"] != true;
    let (from, first) = match plan {
        Plan::Use => return Ok(()),
        Plan::Update(from) => (from, false),
        Plan::UpdateFirst(from) => (from, true),
    };
    if let Some(reason) = host.upgrades.lock().unwrap().failed(id, from) {
        // The working version stays. One too old to talk to stays blocked until the machine is added again.
        ensure!(!first, "Manager not updated. {reason} Add the machine again to retry.");
        return Ok(());
    }
    ensure!(ssh || !first, "This Manager is older than Basalt Desktop. Update it on that machine.");
    if ssh && queue {
        host.queue_upgrade(m, from.clone());
    }
    ensure!(!first, Updating);
    Ok(())
}

async fn hello(remote: &Remote) -> Result<V> {
    tokio::time::timeout(Duration::from_secs(10), remote.call("GET", "/m/v1/hello", &V::Null)).await?
}

/// systemd's user manager needs XDG_RUNTIME_DIR, which SSH sessions on hosts without pam_systemd lack.
/// A scheduled task for this user that runs whether or not they are signed in (S4U), with no stored password.
pub(super) const WINDOWS_PRINCIPAL: &str = "$principal = New-ScheduledTaskPrincipal -UserId ([Security.Principal.WindowsIdentity]::GetCurrent().Name) -LogonType S4U";
pub(super) const USER_SYSTEMD: &str = r#"export XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}""#;

/// Refuse a Manager that this Desktop cannot talk to yet, without starting its update.
pub(in crate::host) async fn admit(host: &Host, m: &V, remote: &Remote) -> Result<()> {
    decide(host, m, &plan(&hello(remote).await?, VERSION)?, false)
}

/// Check the Manager behind a new connection, starting its stopped service, and start an update when it is older.
pub(in crate::host) async fn negotiate(host: &Host, m: &V, remote: &Remote) -> Result<()> {
    let ssh = m["kind"] == "ssh" && m["lan"] != true;
    let updating = host.upgrades.lock().unwrap().running(text(&m["id"]));
    let info = match hello(remote).await {
        Ok(info) => info,
        // The update stops the service for a moment. Starting it here would race the swap.
        Err(_) if updating => bail!(Updating),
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
    decide(host, m, &plan(&info, VERSION)?, true)
}

fn engine_pid(status: &V) -> Option<u64> {
    match text(&status["state"]) {
        "running" | "starting" => status["pid"].as_u64(),
        _ => None,
    }
}

/// One round of an update: the Manager is current, was busy, or was just replaced.
#[derive(Debug, PartialEq)]
enum Round {
    Current,
    Engine { pid: u64, blocked: bool },
    Busy,
    Replaced,
}

/// Report changes to the window, including a change of the engine awaiting confirmation.
#[derive(Default)]
struct Shown(Option<(&'static str, Option<u64>)>);
impl Shown {
    /// The state to send for this round, if it differs from the last one sent.
    fn next(&mut self, state: &'static str, pid: Option<u64>) -> Option<&'static str> {
        (self.0 != Some((state, pid))).then(|| {
            self.0 = Some((state, pid));
            state
        })
    }
}

/// Ends a machine's entry in [`Upgrades`] when its update task ends, also when it panics, and wakes connections
/// waiting for it.
struct Upgrading<'a>(&'a Host, String);
impl Drop for Upgrading<'_> {
    fn drop(&mut self) {
        self.0.upgrades.lock().unwrap().running.remove(&self.1);
        self.0.upgraded.notify_waiters();
    }
}

impl Host {
    /// Start one update task per machine. The task waits while the engine runs.
    fn queue_upgrade(&self, m: &V, from: Version) {
        let id = text(&m["id"]).to_owned();
        let Some(host) = self.this.upgrade() else { return };
        let wake = Arc::new(Notify::new());
        {
            let mut updates = self.upgrades.lock().unwrap();
            if updates.running(&id) || updates.failed(&id, &from).is_some() {
                return;
            }
            updates.running.insert(id.clone(), wake.clone());
        }
        let m = m.clone();
        tokio::spawn(async move {
            let _done = Upgrading(&host, id.clone());
            host.update_manager(&id, &m, from, &wake).await;
        });
    }

    /// The only user action allowed during an older-protocol update. Recheck the paired
    /// machine and the engine the user confirmed before sending the fixed stop request.
    pub(in crate::host) async fn stop_for_update(&self, args: &V) -> Result<V> {
        let m = self.store.lock().await.current();
        let id = text(&m["id"]);
        ensure!(m["kind"] == "ssh" && m["lan"] != true && args[0] == id, "The machine changed.");
        let wake = self.upgrades.lock().unwrap().running.get(id).cloned().context("The update ended.")?;
        let remote = self.open(id, Checked::No).await?;
        ensure!(matches!(plan(&hello(&remote).await?, VERSION)?, Plan::UpdateFirst(_)), "The Manager changed.");
        let status = remote.call("GET", "/m/v1/server", &V::Null).await?;
        ensure!(engine_pid(&status).is_some() && status["pid"] == args[1], "The engine changed.");
        remote.call("POST", "/m/v1/server/stop", &V::Null).await?;
        wake.notify_one();
        Ok(V::Null)
    }

    async fn update_manager(&self, id: &str, m: &V, mut tried: Version, wake: &Notify) {
        let mut shown = Shown::default();
        let mut replaced = false;
        loop {
            if self.removing() || self.store.lock().await.find(id).is_err() {
                return;
            }
            let mut pid = None;
            let (state, message) = match self.update_round(id, m, replaced, &mut tried, &mut shown).await {
                Ok(Round::Current) if shown.0.is_none() => return,
                Ok(Round::Current) => ("done", String::new()),
                Ok(Round::Replaced) => {
                    replaced = true;
                    continue;
                }
                Ok(Round::Engine { pid: engine, blocked }) => {
                    pid = Some(engine);
                    (if blocked { "blocked" } else { "waiting" }, String::new())
                }
                Ok(Round::Busy) => ("busy", String::new()),
                Err(e) => {
                    let reason = message(&e);
                    // Negotiation already identified the version, even if the first status read failed.
                    let failed = Failed { from: tried.clone(), to: VERSION, reason: reason.clone() };
                    self.upgrades.lock().unwrap().failed.insert(id.into(), failed);
                    ("failed", reason)
                }
            };
            if let Some(state) = shown.next(state, pid)
                && push(&self.out, "manager:update", json!({"id":id,"state":state,"message":message,"pid":pid}))
                    .await
                    .is_err()
            {
                return;
            }
            if !matches!(state, "waiting" | "blocked" | "busy") {
                return;
            }
            tokio::select! {
                _ = sleep(RETRY) => {}
                _ = wake.notified() => {}
            }
        }
    }

    async fn update_round(
        &self,
        id: &str,
        m: &V,
        replaced: bool,
        tried: &mut Version,
        shown: &mut Shown,
    ) -> Result<Round> {
        // Only the routes every protocol keeps: hello, server and the reservation the staged binary makes.
        let mut remote = self.open(id, Checked::No).await?;
        let info = match hello(&remote).await {
            Ok(info) => info,
            Err(_) => {
                // A connection made meanwhile may have replaced the tunnel this one used: ask through the current one.
                remote = self.open(id, Checked::No).await?;
                hello(&remote).await?
            }
        };
        let (from, blocked) = match plan(&info, VERSION)? {
            Plan::Use => return Ok(Round::Current),
            Plan::Update(from) => (from, false),
            Plan::UpdateFirst(from) => (from, true),
        };
        ensure!(!replaced, "The previous version is still running.");
        *tried = from.clone();
        // The Manager repeats this check under its maintenance lock right before it stops.
        let status = remote.call("GET", "/m/v1/server", &V::Null).await?;
        if !matches!(text(&status["state"]), "stopped" | "failed") || !status["pid"].is_null() {
            return Ok(engine_pid(&status).map_or(Round::Busy, |pid| Round::Engine { pid, blocked }));
        }
        if let Some(state) = shown.next("updating", None) {
            push(&self.out, "manager:update", json!({"id":id,"state":state,"message":""})).await?;
        }
        let target = Target::new(text(&m["sshTarget"]), &m["sshArgs"])?;
        let platform = format!("{}-{}", text(&info["os"]), text(&info["arch"]));
        match tokio::time::timeout(Duration::from_secs(180), target.upgrade(self, &platform, &from)).await {
            Ok(result) => Ok(if result? { Round::Replaced } else { Round::Busy }),
            Err(_) => bail!("The update took too long."),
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
            WINDOWS_UPGRADE
                .replace("@PRINCIPAL@", WINDOWS_PRINCIPAL)
                .replace("@ID@", &id)
                .replace("@HASH@", sha)
                .replace("@FROM@", &from.to_string())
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
/// it nor deletes the binary it runs, because the Manager opens its own executable before anything else. Its error
/// output goes to a file rather than the session, and is passed on once it ended.
fn linux_upgrade(name: &str, sha: &str, from: &Version) -> String {
    format!(
        r#"set -eu
{USER_SYSTEMD}
cd ~/{DIR}
trap 'rm -f {name} {name}.err' EXIT
trap 'exit 129' HUP INT TERM
if ! echo '{sha}  {name}' | sha256sum -c --status -; then
    echo 'The uploaded Manager failed the checksum check.' >&2
    exit 1
fi
chmod 700 {name}
status=0
systemd-run --user --quiet --wait --collect -p Type=exec -p "StandardError=file:$PWD/{name}.err" \
    "$PWD/{name}" upgrade '{from}' || status=$?
if [ -s {name}.err ]; then cat {name}.err >&2; fi
exit "$status""#
    )
}

// A separate task can finish or restore the previous binary even if the SSH transport goes away.
// Start-ScheduledTask returns before the task runs, so wait for a result other than "not yet run" (0x41303) or
// "running" (0x41301), with a deadline.
const WINDOWS_UPGRADE: &str = r#"$ErrorActionPreference='Stop'
@PRINCIPAL@
$exe = Join-Path $env:LOCALAPPDATA 'Basalt\Manager\upgrade-@ID@.exe'
$name = 'Basalt Upgrade @ID@'
if ((Get-FileHash -Algorithm SHA256 $exe).Hash -ne '@HASH@') { throw 'The uploaded Manager failed the checksum check.' }
$action = New-ScheduledTaskAction -Execute $exe -Argument 'upgrade @FROM@'
Register-ScheduledTask -TaskName $name -Action $action -Principal $principal | Out-Null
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
    fn both_windows_tasks_run_as_this_user_without_a_signed_in_session() {
        assert!(WINDOWS_PRINCIPAL.ends_with("-LogonType S4U"));
        for script in [WINDOWS_UPGRADE, super::super::START_TASK] {
            let registers: Vec<_> = script.lines().filter(|l| l.contains("Register-ScheduledTask")).collect();
            assert_eq!(registers.len(), 1);
            assert!(registers[0].contains("-Principal $principal"), "{registers:?}");
            assert!(script.contains("@PRINCIPAL@"));
        }
        assert!(super::super::START_TASK.contains("-AtStartup"));
        assert!(!super::super::START_TASK.contains("-AtLogOn"));
    }

    #[test]
    fn older_protocols_update_first_and_only_newer_ones_block() {
        let ours = basalt_common::MANAGER_PROTOCOL;
        let current = "1.5.0";
        let run = |protocol: u32, version: &str| {
            let h = json!({"product":"basalt-manager","protocol":protocol,"version":version});
            plan(&h, current)
        };
        let v = |s: &str| Version::parse(s).unwrap();
        for version in ["1.4.0", current, "1.6.0"] {
            assert!(run(ours + 1, version).is_err(), "newer protocol, {version}");
        }
        assert_eq!(run(ours, "1.4.0").unwrap(), Plan::Update(v("1.4.0")));
        assert_eq!(run(ours, current).unwrap(), Plan::Use);
        assert_eq!(run(ours, "1.6.0").unwrap(), Plan::Use);
        assert_eq!(run(ours - 1, "1.4.0").unwrap(), Plan::UpdateFirst(v("1.4.0")));
        assert!(run(ours - 1, current).is_err());
        assert!(run(ours - 1, "1.6.0").is_err());
        let mut h = json!({"product":"basalt-manager","protocol":ours,"version":"0.9.0;invalid"});
        assert!(plan(&h, current).is_err());
        h["version"] = json!("1.0.0");
        h["product"] = json!("other");
        assert!(plan(&h, current).is_err());
    }

    #[test]
    fn a_dev_build_manager_of_0_1_0_is_older_than_this_build() {
        let ours = basalt_common::MANAGER_PROTOCOL;
        let v = |s: &str| Version::parse(s).unwrap();
        for protocol in [ours, ours - 1] {
            let h = json!({"product":"basalt-manager","protocol":protocol,"version":"0.1.0"});
            let plan = plan(&h, VERSION).unwrap();
            assert_eq!(plan, if protocol == ours { Plan::Update(v("0.1.0")) } else { Plan::UpdateFirst(v("0.1.0")) });
        }
    }

    #[test]
    fn a_failed_update_is_final_for_that_manager_and_build_only() {
        let v = |s: &str| Version::parse(s).unwrap();
        let mut u = Upgrades::default();
        u.failed.insert("a".into(), Failed { from: v("0.1.0"), to: VERSION, reason: "No space left.".into() });
        assert_eq!(u.failed("a", &v("0.1.0")), Some("No space left."));
        // Another Manager version on that machine, another machine, or another build tries again.
        assert_eq!(u.failed("a", &v("0.1.1")), None);
        assert_eq!(u.failed("b", &v("0.1.0")), None);
        u.failed.get_mut("a").unwrap().to = "0.0.0-other";
        assert_eq!(u.failed("a", &v("0.1.0")), None);
    }

    #[test]
    fn each_state_is_sent_once_until_it_changes() {
        let mut shown = Shown::default();
        let sent: Vec<_> = ["waiting", "waiting", "updating", "waiting", "waiting", "updating", "done"]
            .into_iter()
            .filter_map(|s| shown.next(s, None))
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
        // The worker's own error reaches the caller although it does not run in the SSH session.
        assert!(script.contains("StandardError=file:$PWD/upgrade-ab.err") && script.contains("cat upgrade-ab.err >&2"));
    }
}

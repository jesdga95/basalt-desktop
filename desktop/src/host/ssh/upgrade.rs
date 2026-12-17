//! Only an actual connection can update a Manager. Peeking at the machine list and uninstalling never do.
use super::*;
use semver::Version;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn upgrade_from(hello: &V, current: &str) -> Result<Option<Version>> {
    ensure!(hello["product"] == "basalt-manager", "This is not a Basalt Manager.");
    ensure!(
        hello["protocol"] == basalt_common::MANAGER_PROTOCOL,
        "Unsupported Manager protocol. Update Basalt Desktop and the Manager."
    );
    let running = Version::parse(text(&hello["version"]))?;
    Ok((running < Version::parse(current)?).then_some(running))
}

async fn hello(remote: &Remote) -> Result<V> {
    tokio::time::timeout(Duration::from_secs(10), remote.call("GET", "/m/v1/hello", &V::Null)).await?
}

pub(in crate::host) async fn synchronize(host: &Host, m: &V, remote: &Remote) -> Result<()> {
    let ssh = m["kind"] == "ssh" && m["lan"] != true;
    let t = || Target::new(text(&m["sshTarget"]), &m["sshArgs"]);
    let info = match hello(remote).await {
        Ok(info) => info,
        Err(e)
            if ssh
                && e.downcast_ref::<reqwest::Error>().is_some_and(|e| e.is_connect())
                && !e.chain().any(|cause| cause.is::<rustls::Error>()) =>
        {
            // Start only a previously installed service. Never overwrite an unreachable server.
            let target = t()?;
            let (os, _) = target.detect().await?;
            if os == "windows" {
                target
                    .run("$ErrorActionPreference='Stop'; Start-ScheduledTask -TaskName 'Basalt Manager'", true)
                    .await?;
            } else {
                target.run("systemctl --user start basalt-manager.service", false).await?;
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
    let Some(from) = upgrade_from(&info, VERSION)? else { return Ok(()) };
    if !ssh {
        return Ok(());
    }
    // The Manager repeats the check under its maintenance lock immediately before stopping.
    let status = remote.call("GET", "/m/v1/server", &V::Null).await?;
    if !matches!(text(&status["state"]), "stopped" | "failed") || !status["pid"].is_null() {
        return Ok(());
    }
    let target = t()?;
    let platform = format!("{}-{}", text(&info["os"]), text(&info["arch"]));
    let result = tokio::time::timeout(Duration::from_secs(180), target.upgrade(host, &platform, &from)).await;
    let error = match result {
        Ok(Ok(())) => None,
        Ok(Err(e)) => Some(message(&e)),
        Err(_) => Some("The upgrade did not finish in time.".to_string()),
    };
    // A rollback or a busy service can still be used. Never replace its pinned certificate or re-pair.
    let after = hello(remote).await?;
    if upgrade_from(&after, VERSION)?.is_some() {
        let reason = error.unwrap_or_else(|| "The previous version is still running.".into());
        push(&host.out, "manager:update", json!({"id":m["id"],"message":format!("Manager update deferred. {reason}")}))
            .await?;
    }
    Ok(())
}

impl Target<'_> {
    async fn upgrade(&self, host: &Host, platform: &str, from: &Version) -> Result<()> {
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
            format!(
                r#"set -eu
cd ~/{DIR}
trap 'rm -f {name}' EXIT
echo '{sha}  {name}' | sha256sum -c -
chmod 700 {name}
systemd-run --user --quiet --wait --collect "$PWD/{name}" upgrade '{from}'"#
            )
        };
        self.run(&script, win).await?;
        Ok(())
    }
}

// A separate task can finish or restore the previous binary even if the SSH transport goes away.
const WINDOWS_UPGRADE: &str = r#"$ErrorActionPreference='Stop'
$exe = Join-Path $env:LOCALAPPDATA 'Basalt\Manager\upgrade-@ID@.exe'
$name = 'Basalt Upgrade @ID@'
if ((Get-FileHash -Algorithm SHA256 $exe).Hash -ne '@HASH@') { throw 'Manager checksum mismatch' }
$action = New-ScheduledTaskAction -Execute $exe -Argument 'upgrade @FROM@'
Register-ScheduledTask -TaskName $name -Action $action | Out-Null
try {
    Start-ScheduledTask -TaskName $name
    do { Start-Sleep -Milliseconds 500 } while ((Get-ScheduledTask -TaskName $name).State -in @('Running','Queued'))
    if ((Get-ScheduledTaskInfo -TaskName $name).LastTaskResult -ne 0) { throw 'Manager was busy or the upgrade failed' }
} finally {
    Unregister-ScheduledTask -TaskName $name -Confirm:$false
    Remove-Item -LiteralPath $exe -Force
}"#;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn never_downgrade_or_guess_a_protocol() {
        let mut h = json!({"product":"basalt-manager","protocol":1,"version":"0.9.1"});
        assert!(upgrade_from(&h, "0.10.0").unwrap().is_some());
        for v in ["0.9.1", "0.8.0"] {
            assert!(upgrade_from(&h, v).unwrap().is_none());
        }
        h["protocol"] = json!(2);
        assert!(upgrade_from(&h, "0.10.0").is_err());
        h["protocol"] = json!(1);
        h["version"] = json!("0.9.0;invalid");
        assert!(upgrade_from(&h, "0.10.0").is_err());
    }
}

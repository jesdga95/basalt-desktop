use super::*;
use futures_util::StreamExt;
use std::path::Path;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
pub fn command(path: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut c = Command::new(path);
    c.kill_on_drop(true).stdin(Stdio::null());
    #[cfg(windows)]
    c.creation_flags(0x08000000);
    c
}
pub async fn gpu() -> bool {
    if cfg!(target_os = "macos") {
        return false;
    }
    matches!(tokio::time::timeout(Duration::from_secs(5),command("nvidia-smi").arg("-L").output()).await,Ok(Ok(o)) if o.status.success() && String::from_utf8_lossy(&o.stdout).lines().any(|l|l.starts_with("GPU ")))
}
pub async fn asset(profile: &Path, kind: &str, target: &str) -> Result<PathBuf> {
    let bin = crate::bundle::find(kind, target)?;
    let dir = profile.to_owned();
    tokio::task::spawn_blocking(move || bin.extract(&dir)).await?
}
/// This computer's Manager as the app starts it: the port it answers on and the options before its command.
pub struct LocalManager {
    pub port: u16,
    pub options: Vec<std::ffi::OsString>,
}
impl Default for LocalManager {
    fn default() -> Self {
        Self { port: 7443, options: Vec::new() }
    }
}
pub struct Agent {
    child: Child,
    port: u16,
    token: String,
    client: reqwest::Client,
}
impl Host {
    async fn agent(&self, method: &str, path: &str, body: &V) -> Result<reqwest::Response> {
        ensure!(path.starts_with("/a/v1/"), "Invalid Agent route.");
        ensure!(!self.removing(), "Basalt is being removed.");
        let request = {
            let mut slot = self.agent.lock().await;
            ensure!(!self.removing(), "Basalt is closing.");
            if let Some(agent) = slot.as_mut()
                && agent.child.try_wait()?.is_some()
            {
                *slot = None;
            }
            if slot.is_none() {
                let bin = asset(&self.profile, "agent", LOCAL).await?;
                let mut child = command(bin)
                    .arg("--data-dir")
                    .arg(self.profile.join("agent"))
                    .arg("--chats-dir")
                    .arg(self.profile.join("chats"))
                    .args(["--name", &self.name, "--stop-with-stdin"])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .spawn()?;
                let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
                let hello: V = tokio::time::timeout(Duration::from_secs(20), async {
                    loop {
                        let line = lines.next_line().await?.context("Agent stopped before startup.")?;
                        if line.starts_with('{') {
                            return Ok::<V, anyhow::Error>(serde_json::from_str(&line)?);
                        }
                    }
                })
                .await
                .context("Agent startup timed out.")??;
                let token = tokio::fs::read_to_string(text(&hello["token_file"])).await?.trim().to_owned();
                ensure!(!token.is_empty(), "The Agent did not supply a token.");
                *slot =
                    Some(Agent { child, port: port(&hello["agent_port"])?, token, client: transport::http().build()? });
            }
            let a = slot.as_ref().unwrap();
            a.client.request(method.parse()?, format!("http://127.0.0.1:{}{path}", a.port)).bearer_auth(&a.token)
        };
        Ok(if body.is_null() { request } else { request.json(body) }.send().await?)
    }
    pub async fn agent_request(&self, args: &V) -> Result<V> {
        let mut body = args[2].clone();
        if args[3] == true {
            let current = self.store.lock().await.current();
            body["endpoint"] =
                if current.is_null() { V::Null } else { self.connection(text(&current["id"])).await?.ep.clone() };
        }
        transport::decode(self.agent(text(&args[0]), text(&args[1]), &body).await?).await
    }
    pub async fn events(&self) -> Result<()> {
        let mut stream = self.agent("GET", "/a/v1/events", &V::Null).await?.error_for_status()?.bytes_stream();
        let mut buf = Vec::new();
        while let Some(chunk) = stream.next().await {
            buf.extend_from_slice(&chunk?);
            while let Some(at) = buf.windows(2).position(|p| p == b"\n\n") {
                let data = std::str::from_utf8(&buf[..at])?
                    .lines()
                    .filter_map(|l| l.strip_prefix("data:"))
                    .map(str::trim_start)
                    .collect::<Vec<_>>()
                    .join("\n");
                if !data.is_empty() {
                    push(&self.out, "agent:event", serde_json::from_str(&data)?).await?;
                }
                buf.drain(..at + 2);
            }
        }
        Ok(())
    }
    pub async fn local(&self) -> Result<PathBuf> {
        let mut slot = self.local.lock().await;
        let bin = asset(&self.profile, "manager", LOCAL).await?;
        let port = self.local_manager.port;
        let probe = Remote::new(json!({"host":"127.0.0.1","port":port}))?;
        let running = || async {
            matches!(
                tokio::time::timeout(Duration::from_secs(2), probe.call("GET", "/m/v1/hello", &V::Null)).await,
                Ok(Ok(_))
            )
        };
        if !running().await {
            if let Some(c) = slot.as_mut()
                && c.try_wait()?.is_some()
            {
                *slot = None;
            }
            if slot.is_none() {
                *slot = Some(command(&bin).args(&self.local_manager.options).arg("serve").spawn()?);
            }
            for _ in 0..100 {
                if let Some(status) = slot.as_mut().unwrap().try_wait()? {
                    *slot = None;
                    bail!("The local Manager stopped ({status}).")
                }
                if running().await {
                    return Ok(bin);
                }
                sleep(Duration::from_millis(200)).await;
            }
            *slot = None;
            bail!("The local Manager did not answer on port {port}.");
        }
        Ok(bin)
    }
    /// End the Agent and wait until it has exited.
    pub async fn stop_agent(&self) {
        if let Some(mut a) = self.agent.lock().await.take() {
            drop(a.child.stdin.take());
            if tokio::time::timeout(Duration::from_secs(8), a.child.wait()).await.is_err() {
                let _ = a.child.kill().await;
            }
        }
    }
    /// End the Agent and the local Manager this app started, and wait until they have exited. The connections to this
    /// computer's Manager go too, so the next one starts it again when it is not running.
    pub async fn stop_children(&self) {
        self.stop_agent().await;
        if let Some(mut c) = self.local.lock().await.take() {
            let _ = c.kill().await;
        }
        let here: Vec<String> = {
            let store = self.store.lock().await;
            list(&store.doc["machines"])
                .iter()
                .filter(|m| m["kind"] == "local")
                .map(|m| text(&m["id"]).into())
                .collect()
        };
        let mut connections = self.connections.lock().await;
        for id in here {
            connections.remove(&id);
        }
    }
    /// Leave nothing of this computer's Basalt running: end the Agent, then ask the local Manager (started by this
    /// run or found already running) to stop its engine and exit, and wait until it has. Other machines are left alone.
    pub async fn stop_local(&self) {
        self.stop_agent().await;
        let ids: Vec<(String, V)> = {
            let mut store = self.store.lock().await;
            let local: Vec<V> = list(&store.doc["machines"]).iter().filter(|m| m["kind"] == "local").cloned().collect();
            local
                .into_iter()
                .filter_map(|m| {
                    let token = store.token(text(&m["id"])).ok()?;
                    Some((
                        text(&m["id"]).to_owned(),
                        json!({"host":m["host"],"port":m["port"],"fingerprint":m["fingerprint"],"token":token}),
                    ))
                })
                .collect()
        };
        for (_, ep) in &ids {
            let asked = async {
                let remote = Remote::new(ep.clone())?;
                tokio::time::timeout(Duration::from_secs(40), remote.call("POST", "/m/v1/shutdown", &V::Null))
                    .await
                    .context("The local Manager did not stop its engine in time.")?
            };
            if let Err(e) = asked.await {
                eprintln!("Could not stop the local Manager: {e:#}");
            }
        }
        let child = self.local.lock().await.take();
        if let Some(mut c) = child {
            if tokio::time::timeout(Duration::from_secs(10), c.wait()).await.is_err() {
                let _ = c.kill().await;
            }
        } else if let Some((_, ep)) = ids.first() {
            // a Manager this run did not start: wait until its port stops answering
            let probe = Remote::new(json!({"host":ep["host"],"port":ep["port"]}));
            for _ in 0..50 {
                match &probe {
                    Ok(p) if p.call("GET", "/m/v1/hello", &V::Null).await.is_ok() => {
                        sleep(Duration::from_millis(200)).await
                    }
                    _ => break,
                }
            }
        }
        let mut connections = self.connections.lock().await;
        for (id, _) in ids {
            connections.remove(&id);
        }
    }
    pub async fn pair_local(&self) -> Result<V> {
        self.store.lock().await.prepare()?;
        let output = command(self.local().await?)
            .args(&self.local_manager.options)
            .args(["pair", "--direct", "--name", &self.name])
            .output()
            .await?;
        ensure!(output.status.success(), "Local pairing failed. {}", String::from_utf8_lossy(&output.stderr));
        let mut m = pair_reply(&output.stdout)?;
        m["host"] = json!("127.0.0.1");
        m["kind"] = json!("local");
        let saved = self.store.lock().await.add(m.clone());
        if let Err(e) = saved {
            // The keyring can still refuse a write after unlock. Revoke only the new device.
            let device = text(&m["device"]);
            ensure!(!device.is_empty(), "{e} Could not identify the new pairing to remove it.");
            let path = format!("/m/v1/devices/{device}");
            Remote::new(m)?
                .call("DELETE", &path, &V::Null)
                .await
                .with_context(|| format!("{e} Could not undo the new pairing."))?;
            return Err(e);
        }
        saved
    }
}
pub fn pair_reply(bytes: &[u8]) -> Result<V> {
    let reply: V = serde_json::from_str(std::str::from_utf8(bytes)?.trim().lines().last().unwrap_or_default())
        .context("The Manager returned an invalid pairing reply.")?;
    port(&reply["port"])?;
    Ok(
        json!({"name":reply["name"],"device":reply["device"],"port":reply["port"],"fingerprint":reply["fingerprint"],"token":reply["token"]}),
    )
}

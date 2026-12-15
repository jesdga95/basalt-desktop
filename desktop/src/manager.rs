//! The Manager protocol client and local mode: JSON requests over pinned HTTPS, the event stream, pairing by
//! code (SPAKE2) or through the owner secret (`pair --direct` here and over SSH), and keeping the bundled
//! Manager running on this machine. Mirrors `app/src/main/client.ts`, `local.ts` and `pair.ts`.

use std::process::Stdio;

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde_json::{json, Value};
use tokio::process::Command;

use crate::paths;
use crate::pinned::{self, Pin, Ws};
use crate::spake;

pub struct ManagerClient {
    pub host: String,
    pub port: u16,
    pub pin: Pin,
    token: Option<String>,
}

impl ManagerClient {
    pub fn new(host: &str, port: u16, fingerprint: Option<String>, token: Option<String>) -> Self {
        ManagerClient { host: host.to_string(), port, pin: Pin::new(fingerprint), token }
    }

    fn headers(&self, auth: bool, json_body: bool) -> Vec<(String, String)> {
        let mut h = Vec::new();
        if auth {
            if let Some(t) = &self.token {
                h.push(("authorization".into(), format!("Bearer {t}")));
            }
        }
        if json_body {
            h.push(("content-type".into(), "application/json".into()));
        }
        h
    }

    /// One JSON request. A non-2xx answer errors with the Manager's `error` text.
    pub async fn request(&self, method: &str, path: &str, body: Option<Value>, auth: bool) -> Result<Value, String> {
        let bytes = body.as_ref().map(|b| b.to_string());
        let resp = pinned::request(
            &self.host,
            self.port,
            self.pin.clone(),
            method,
            path,
            &self.headers(auth, bytes.is_some()),
            bytes.as_deref().map(|s| s.as_bytes()),
        )
        .await?;
        resp.json()
    }

    pub async fn hello(&self) -> Result<Value, String> {
        self.request("GET", "/m/v1/hello", None, false).await
    }

    /// The fingerprint this connection actually presented (for first-contact pairing).
    pub fn seen_fingerprint(&self) -> Option<String> {
        self.pin.seen()
    }

    /// Subscribe to `GET /m/v1/stream`; each text message is one stream frame as JSON.
    pub async fn connect_stream(&self) -> Result<Ws<tokio_rustls::client::TlsStream<tokio::net::TcpStream>>, String> {
        pinned::connect_ws(&self.host, self.port, self.pin.clone(), "/m/v1/stream", &self.headers(true, false)).await
    }
}

fn b64url(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

fn b64url_decode(s: &str) -> Result<Vec<u8>, String> {
    URL_SAFE_NO_PAD.decode(s.trim()).map_err(|e| e.to_string())
}

fn hex_decode(s: &str) -> Result<Vec<u8>, String> {
    if !s.len().is_multiple_of(2) {
        return Err("odd-length fingerprint".into());
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).map_err(|_| "bad fingerprint".to_string()))
        .collect()
}

/// Pair with a Manager on the network by the code it shows (`docs/pairing.md`). The certificate fingerprint is
/// the one this connection presented, and both confirmations bind it, so a relay fails.
pub async fn pair_lan(host: &str, port: u16, code_raw: &str, name: &str) -> Result<(String, String, String), String> {
    let code = spake::normalize(code_raw)
        .ok_or_else(|| "That is not a pairing code: 9 characters from the box's screen.".to_string())?;
    let client = ManagerClient::new(host, port, None, None);
    let x = spake::random_scalar();
    let x_msg = spake::client_message(&code, x);
    let started =
        client.request("POST", "/m/v1/pair/start", Some(json!({"X": b64url(&x_msg), "name": name})), false).await?;
    let session = started["session"].as_str().ok_or("the Manager did not start pairing")?.to_string();
    let y_msg = b64url_decode(started["Y"].as_str().ok_or("the Manager sent no Y")?)?;
    let server_confirm = b64url_decode(started["confirm"].as_str().ok_or("the Manager sent no confirmation")?)?;
    let fp_hex = client.seen_fingerprint().ok_or_else(|| "the Manager presented no certificate".to_string())?;
    let fp = hex_decode(&fp_hex)?;
    let fp32: [u8; 32] = fp.as_slice().try_into().map_err(|_| "bad certificate fingerprint".to_string())?;
    let ke = spake::client_key(&code, x, &x_msg, &y_msg)
        .ok_or_else(|| "the Manager sent something unreadable".to_string())?;
    if !spake::confirm_matches(&ke, "server", &fp32, &server_confirm) {
        return Err(
            "The code does not match, or something is between you and the box. Check the code on its screen and try again."
                .into(),
        );
    }
    let client_confirm = spake::confirm(&ke, "client", &fp32);
    let pinned = ManagerClient::new(host, port, Some(fp_hex.clone()), None);
    let done = pinned
        .request(
            "POST",
            "/m/v1/pair/finish",
            Some(json!({"session": session, "confirm": b64url(&client_confirm)})),
            false,
        )
        .await?;
    let token = done["token"].as_str().ok_or("the Manager did not finish pairing")?.to_string();
    let device = done["device"].as_str().unwrap_or_default().to_string();
    Ok((token, device, fp_hex))
}

/// What `basalt-manager pair --direct` prints.
#[derive(Debug, Clone)]
pub struct PairResult {
    pub token: String,
    pub device: String,
    pub fingerprint: String,
    pub port: u16,
    pub name: String,
}

/// Run `basalt-manager pair --direct` and read its one JSON line. Used here and inside the SSH session.
pub async fn pair_direct(binary: &std::path::Path, name: &str, extra_args: &[String]) -> Result<PairResult, String> {
    let mut cmd = Command::new(binary);
    cmd.arg("pair").arg("--direct").arg("--name").arg(name);
    cmd.args(extra_args);
    let out = cmd.output().await.map_err(|e| format!("basalt-manager pair failed: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("basalt-manager pair failed: {}", err.trim()));
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let line = stdout.lines().last().unwrap_or_default();
    let v: Value =
        serde_json::from_str(line).map_err(|_| format!("basalt-manager pair printed something unexpected: {line}"))?;
    Ok(PairResult {
        token: v["token"].as_str().unwrap_or_default().to_string(),
        device: v["device"].as_str().unwrap_or_default().to_string(),
        fingerprint: v["fingerprint"].as_str().unwrap_or_default().to_string(),
        port: v["port"].as_u64().unwrap_or(7443) as u16,
        name: v["name"].as_str().unwrap_or(name).to_string(),
    })
}

/// Local mode: keep the bundled Manager running on this machine and pair with it.
pub struct LocalManager {
    child: Option<tokio::process::Child>,
    binary: std::path::PathBuf,
    extra_args: Vec<String>,
    port: u16,
}

impl LocalManager {
    pub fn new(binary: std::path::PathBuf) -> Self {
        LocalManager { child: None, binary, extra_args: paths::manager_args(), port: paths::local_manager_port() }
    }

    /// True when something answers hello on the local port.
    pub async fn running(&self) -> bool {
        let client = ManagerClient::new("127.0.0.1", self.port, None, None);
        client.hello().await.is_ok()
    }

    /// Start the Manager unless one already answers; resolves when hello works.
    pub async fn ensure_running(&mut self) -> Result<(), String> {
        if self.running().await {
            return Ok(());
        }
        let mut cmd = Command::new(&self.binary);
        cmd.arg("serve").args(&self.extra_args);
        cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
        cmd.kill_on_drop(false);
        let mut child = cmd.spawn().map_err(|e| format!("could not start the Manager: {e}"))?;
        let mut stderr_pipe = child.stderr.take();
        let errbuf = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let errbuf2 = errbuf.clone();
        tokio::spawn(async move {
            if let Some(pipe) = stderr_pipe.as_mut() {
                use tokio::io::AsyncReadExt;
                let mut buf = vec![0u8; 4096];
                loop {
                    match pipe.read(&mut buf).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            let mut s = errbuf2.lock().unwrap();
                            s.push_str(&String::from_utf8_lossy(&buf[..n]));
                            if s.len() > 2000 {
                                let cut = s.len() - 2000;
                                s.drain(..cut);
                            }
                        }
                    }
                }
            }
        });
        self.child = Some(child);
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(20);
        loop {
            if let Some(child) = self.child.as_mut() {
                if let Ok(Some(status)) = child.try_wait() {
                    let err = errbuf.lock().unwrap().clone();
                    return Err(format!(
                        "The Manager stopped right after starting (exit {}). {}",
                        status.code().unwrap_or(-1),
                        err.trim()
                    )
                    .trim_end()
                    .to_string());
                }
            }
            if self.running().await {
                return Ok(());
            }
            if tokio::time::Instant::now() > deadline {
                self.stop();
                return Err(format!("The Manager did not answer on port {} within 20 seconds.", self.port));
            }
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
    }

    /// Pair this app with the local Manager through the owner secret in its data folder.
    pub async fn pair(&self, name: &str) -> Result<PairResult, String> {
        pair_direct(&self.binary, name, &self.extra_args).await
    }

    /// Stop the Manager, only when this app started it.
    pub fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.start_kill();
        }
    }
}

/// Whether this computer can run the engine: Linux or Windows, and nvidia-smi lists a GPU within 5 s.
pub async fn local_gpu() -> bool {
    if !matches!(std::env::consts::OS, "linux" | "windows") {
        return false;
    }
    let out =
        tokio::time::timeout(std::time::Duration::from_secs(5), Command::new("nvidia-smi").arg("-L").output()).await;
    match out {
        Ok(Ok(o)) => String::from_utf8_lossy(&o.stdout).lines().any(|l| l.starts_with("GPU ") && l.contains(':')),
        _ => false,
    }
}

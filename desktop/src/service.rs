//! The bridge between the UI thread and the background tokio runtime: commands go in, messages come out.
//! The agent process, the Manager stream, pairing and discovery all run on the runtime thread; the pages only
//! ever see JSON values and typed results. This replaces the Electron main process (`app/src/main/service.ts`).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{mpsc, Arc};

use serde_json::Value;
use tokio::sync::mpsc as tokio_mpsc;

use crate::agent::RunningAgent;
use crate::manager::{self, LocalManager, ManagerClient, PairResult};
use crate::model::{AgentEvent, FoundManager, InstallProgress, Machine};
use crate::ssh::{self, SshTarget, Tunnel};

/// A Manager endpoint with its token, as a command carries it (the UI resolves it from the machine store).
#[derive(Clone)]
pub struct Endpoint {
    pub host: String,
    pub port: u16,
    pub fingerprint: Option<String>,
    pub token: String,
}

impl From<&Machine> for Endpoint {
    fn from(m: &Machine) -> Self {
        Endpoint {
            host: m.info.host.clone(),
            port: m.info.port,
            fingerprint: Some(m.info.fingerprint.clone()),
            token: m.token.clone(),
        }
    }
}

impl Endpoint {
    fn client(&self) -> ManagerClient {
        ManagerClient::new(&self.host, self.port, self.fingerprint.clone(), Some(self.token.clone()))
    }
}

pub enum Cmd {
    StartAgent { binary: PathBuf, user_data: PathBuf, name: String },
    AgentRequest { tag: u64, method: String, path: String, body: Option<Value> },
    ManagerRequest { tag: u64, endpoint: Endpoint, method: String, path: String, body: Option<Value> },
    CancelManagerRequest { tag: u64 },
    ManagerStream { endpoint: Endpoint },
    PairLocal { binary: PathBuf, name: String },
    EnsureLocal { binary: PathBuf },
    PairLan { host: String, port: u16, code: String, name: String },
    PairSsh { target: SshTarget, name: String, binaries: Vec<(String, String, PathBuf)> },
    OpenTunnel { key: String, target: SshTarget, remote_port: u16 },
    Discover,
    LocalGpu,
    Hello { tag: u64, endpoint: Endpoint },
    Shutdown,
}

#[derive(Debug)]
pub enum Msg {
    AgentStarted,
    AgentFailed(String),
    AgentEvent(AgentEvent),
    AgentReply { tag: u64, result: Result<Value, String> },
    ManagerReply { tag: u64, result: Result<Value, String> },
    StreamMessage(Value),
    StreamStatus(String),
    PairedLocal(Result<PairResult, String>),
    LocalReady(Result<(), String>),
    PairedLan { host: String, port: u16, name: String, result: Result<(String, String, String), String> },
    SshProgress(InstallProgress),
    PairedSsh { target: SshTarget, name: String, result: Result<(PairResult, ssh::RemoteSystem), String> },
    TunnelOpened { key: String, port: u16 },
    TunnelFailed { key: String, error: String },
    Discovered(Vec<FoundManager>),
    LocalGpu(bool),
    HelloReply { tag: u64, result: Result<(Value, Option<String>), String> },
    ShutdownDone,
}

struct Runtime {
    manager_tasks: HashMap<u64, tokio::task::AbortHandle>,
    agent: Option<RunningAgent>,
    local: Option<Arc<tokio::sync::Mutex<LocalManager>>>,
    tunnels: Arc<std::sync::Mutex<HashMap<String, Tunnel>>>,
    out: mpsc::Sender<Msg>,
}

impl Runtime {
    fn send(&self, msg: Msg) {
        let _ = self.out.send(msg);
    }

    async fn handle(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::StartAgent { binary, user_data, name } => {
                match RunningAgent::start(&binary, &user_data, &name).await {
                    Ok(agent) => {
                        let (tx, rx) = mpsc::channel::<AgentEvent>();
                        agent.subscribe(tx);
                        // Bridge the agent's std channel to the UI channel on a blocking thread.
                        let out = self.out.clone();
                        std::thread::spawn(move || {
                            while let Ok(ev) = rx.recv() {
                                if out.send(Msg::AgentEvent(ev)).is_err() {
                                    break;
                                }
                            }
                        });
                        self.agent = Some(agent);
                        self.send(Msg::AgentStarted);
                        // Kick an initial chat list through the normal reply path.
                        if let Some(client) = self.agent.as_ref().map(|a| a.client()) {
                            let out = self.out.clone();
                            tokio::spawn(async move {
                                let result = client.list_chats(None).await;
                                let v = result.map(|chats| serde_json::json!({"chats": chats}));
                                let _ = out.send(Msg::AgentReply { tag: 0, result: v });
                            });
                        }
                    }
                    Err(e) => self.send(Msg::AgentFailed(e)),
                }
            }
            Cmd::AgentRequest { tag, method, path, body } => {
                let client = self.agent.as_ref().map(|a| a.client());
                let out = self.out.clone();
                tokio::spawn(async move {
                    let result = match client {
                        Some(c) => c.request(&method, &path, body).await,
                        None => Err("the agent is not running".to_string()),
                    };
                    let _ = out.send(Msg::AgentReply { tag, result });
                });
            }
            Cmd::ManagerRequest { tag, endpoint, method, path, body } => {
                let out = self.out.clone();
                let handle = tokio::spawn(async move {
                    let result = endpoint.client().request(&method, &path, body, true).await;
                    let _ = out.send(Msg::ManagerReply { tag, result });
                });
                self.manager_tasks.insert(tag, handle.abort_handle());
            }
            Cmd::CancelManagerRequest { tag } => {
                if let Some(handle) = self.manager_tasks.remove(&tag) {
                    handle.abort();
                }
            }
            Cmd::Hello { tag, endpoint } => {
                let out = self.out.clone();
                tokio::spawn(async move {
                    let client = endpoint.client();
                    let result = client.hello().await.map(|v| {
                        let fp = client.seen_fingerprint();
                        (v, fp)
                    });
                    let _ = out.send(Msg::HelloReply { tag, result });
                });
            }
            Cmd::ManagerStream { endpoint } => {
                let out = self.out.clone();
                tokio::spawn(async move {
                    let client = endpoint.client();
                    let mut delay_ms = 500u64;
                    loop {
                        match client.connect_stream().await {
                            Ok(mut ws) => {
                                delay_ms = 500;
                                let _ = out.send(Msg::StreamStatus("open".into()));
                                while let Some(text) = ws.next_text().await {
                                    if let Ok(v) = serde_json::from_str::<Value>(&text) {
                                        let _ = out.send(Msg::StreamMessage(v));
                                    }
                                }
                            }
                            Err(e) => {
                                let _ = out.send(Msg::StreamStatus(format!("reconnecting: {e}")));
                            }
                        }
                        tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
                        delay_ms = (delay_ms * 2).min(15000);
                    }
                });
            }
            Cmd::EnsureLocal { binary } => {
                let out = self.out.clone();
                let slot = self
                    .local
                    .get_or_insert_with(|| Arc::new(tokio::sync::Mutex::new(LocalManager::new(binary.clone()))))
                    .clone();
                tokio::spawn(async move {
                    let mut local = slot.lock().await;
                    let result = local.ensure_running().await;
                    let _ = out.send(Msg::LocalReady(result));
                });
            }
            Cmd::PairLocal { binary, name } => {
                let out = self.out.clone();
                // The runtime keeps the LocalManager (and the child it started) for the app's life.
                let slot = self
                    .local
                    .get_or_insert_with(|| Arc::new(tokio::sync::Mutex::new(LocalManager::new(binary.clone()))))
                    .clone();
                tokio::spawn(async move {
                    let mut local = slot.lock().await;
                    let result = async {
                        local.ensure_running().await?;
                        local.pair(&name).await
                    }
                    .await;
                    let _ = out.send(Msg::PairedLocal(result));
                });
            }
            Cmd::PairLan { host, port, code, name } => {
                let out = self.out.clone();
                tokio::spawn(async move {
                    let result = manager::pair_lan(&host, port, &code, &name).await;
                    let _ = out.send(Msg::PairedLan { host, port, name, result });
                });
            }
            Cmd::PairSsh { target, name, binaries } => {
                let out = self.out.clone();
                tokio::spawn(async move {
                    let bins: Vec<(&'static str, &'static str, PathBuf)> = binaries
                        .iter()
                        .filter_map(|(os, arch, p)| {
                            let os: &'static str = if os == "linux" {
                                "linux"
                            } else if os == "windows" {
                                "windows"
                            } else {
                                return None;
                            };
                            let arch: &'static str = if arch == "x64" {
                                "x64"
                            } else if arch == "arm64" {
                                "arm64"
                            } else {
                                return None;
                            };
                            Some((os, arch, p.clone()))
                        })
                        .collect();
                    let opts = ssh::InstallOptions { target: target.clone(), name: name.clone() };
                    let out2 = out.clone();
                    let progress = move |p: InstallProgress| {
                        let _ = out2.send(Msg::SshProgress(p));
                    };
                    let result = ssh::install_over_ssh(&opts, &bins, &progress, 1000).await;
                    let _ = out.send(Msg::PairedSsh { target, name, result });
                });
            }
            Cmd::OpenTunnel { key, target, remote_port } => {
                let out = self.out.clone();
                let tunnels = self.tunnels.clone();
                tokio::spawn(async move {
                    match ssh::open_tunnel(&target, remote_port, 20000).await {
                        Ok(tunnel) => {
                            let port = tunnel.port;
                            tunnels.lock().unwrap().insert(key.clone(), tunnel);
                            let _ = out.send(Msg::TunnelOpened { key, port });
                        }
                        Err(e) => {
                            let _ = out.send(Msg::TunnelFailed { key, error: e });
                        }
                    }
                });
            }
            Cmd::Discover => {
                let out = self.out.clone();
                tokio::spawn(async move {
                    let found =
                        tokio::task::spawn_blocking(crate::discover::discover_default).await.unwrap_or_default();
                    let _ = out.send(Msg::Discovered(found));
                });
            }
            Cmd::LocalGpu => {
                let out = self.out.clone();
                tokio::spawn(async move {
                    let gpu = manager::local_gpu().await;
                    let _ = out.send(Msg::LocalGpu(gpu));
                });
            }
            Cmd::Shutdown => {
                if let Some(mut agent) = self.agent.take() {
                    agent.stop().await;
                }
                if let Some(slot) = self.local.take() {
                    slot.lock().await.stop();
                }
                for (_, mut t) in self.tunnels.lock().unwrap().drain() {
                    t.close();
                }
                self.send(Msg::ShutdownDone);
            }
        }
    }
}

/// Spawn the runtime thread. Returns the command sender and the UI-side message receiver.
pub fn start() -> (tokio_mpsc::UnboundedSender<Cmd>, mpsc::Receiver<Msg>) {
    let (cmd_tx, mut cmd_rx) = tokio_mpsc::unbounded_channel::<Cmd>();
    let (msg_tx, msg_rx) = mpsc::channel::<Msg>();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("tokio runtime");
        rt.block_on(async move {
            let mut runtime = Runtime {
                manager_tasks: HashMap::new(),
                agent: None,
                local: None,
                tunnels: Arc::new(std::sync::Mutex::new(HashMap::new())),
                out: msg_tx,
            };
            while let Some(cmd) = cmd_rx.recv().await {
                let shutdown = matches!(cmd, Cmd::Shutdown);
                runtime.handle(cmd).await;
                if shutdown {
                    break;
                }
            }
        });
    });
    (cmd_tx, msg_rx)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find_bin(kind: &str) -> Option<PathBuf> {
        if let Ok(p) = std::env::var(if kind == "agent" { "BASALT_TEST_AGENT_BIN" } else { "BASALT_TEST_MANAGER_BIN" })
        {
            return Some(PathBuf::from(p));
        }
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
        let file = if kind == "agent" { "basalt-agent" } else { "basalt-manager" };
        [root.join("target/x86_64-unknown-linux-musl/release").join(file), root.join("target/release").join(file)]
            .into_iter()
            .find(|cand| cand.exists())
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("basalt-desktop-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn service_starts_agent_and_lists_chats() {
        let Some(binary) = find_bin("agent") else { return };
        let user_data = temp_dir("agent");
        let (cmd_tx, rx) = start();
        cmd_tx.send(Cmd::StartAgent { binary, user_data: user_data.clone(), name: "test".into() }).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let mut started = false;
        while std::time::Instant::now() < deadline {
            match rx.recv_timeout(std::time::Duration::from_secs(2)) {
                Ok(Msg::AgentStarted) => {
                    started = true;
                    break;
                }
                Ok(Msg::AgentFailed(e)) => panic!("agent failed to start: {e}"),
                Ok(_) => {}
                Err(_) => {}
            }
        }
        assert!(started, "agent did not start");
        cmd_tx
            .send(Cmd::AgentRequest { tag: 7, method: "GET".into(), path: "/a/v1/chats".into(), body: None })
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let mut listed = false;
        while std::time::Instant::now() < deadline && !listed {
            if let Ok(Msg::AgentReply { tag: 7, result }) = rx.recv_timeout(std::time::Duration::from_secs(2)) {
                let v = result.expect("chats list");
                assert!(v["chats"].is_array());
                listed = true;
            }
        }
        assert!(listed, "no chats reply");
        cmd_tx.send(Cmd::Shutdown).unwrap();
        let _ = std::fs::remove_dir_all(&user_data);
    }

    #[tokio::test]
    async fn manager_pairing_by_code_and_pinned_https() {
        let Some(binary) = find_bin("manager") else { return };
        let data_dir = temp_dir("manager");
        let port = {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            listener.local_addr().unwrap().port()
        };
        let mut child = tokio::process::Command::new(&binary)
            .arg("--data-dir")
            .arg(&data_dir)
            .arg("--port")
            .arg(port.to_string())
            .arg("serve")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let hello_client = |fp: Option<String>, token: Option<String>| ManagerClient::new("127.0.0.1", port, fp, token);
        // Wait for hello.
        let mut up = false;
        for _ in 0..50 {
            if hello_client(None, None).hello().await.is_ok() {
                up = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
        assert!(up, "manager did not come up");
        // The code, as the box prints it.
        let code_out = tokio::process::Command::new(&binary)
            .arg("--data-dir")
            .arg(&data_dir)
            .arg("--port")
            .arg(port.to_string())
            .arg("code")
            .output()
            .await
            .unwrap();
        let stdout = String::from_utf8_lossy(&code_out.stdout).to_string();
        // The display line is three groups of three alphabet characters ("KX4 9TM R2Q").
        let mut code = String::new();
        for token in stdout.split_whitespace() {
            if token.len() == 3 && token.chars().all(|c| crate::spake::ALPHABET.contains(c)) {
                code.push_str(token);
                if code.len() == 9 {
                    break;
                }
            }
        }
        assert_eq!(code.len(), 9, "no code in manager output: {stdout}");
        // Pair by code over pinned TLS (first contact captures the fingerprint).
        let (token, _device, fp) = manager::pair_lan("127.0.0.1", port, &code, "testdev").await.expect("pair by code");
        let machine = hello_client(Some(fp.clone()), Some(token.clone()))
            .request("GET", "/m/v1/machine", None, true)
            .await
            .expect("machine with paired token");
        assert!(machine.get("os").is_some(), "machine answer: {machine}");
        // A wrong pin is refused before any request byte is trusted.
        let wrong =
            hello_client(Some("00".repeat(32)), Some(token.clone())).request("GET", "/m/v1/machine", None, true).await;
        assert!(wrong.is_err(), "wrong pin must fail");
        // Direct pairing through the owner secret, as local mode and SSH use it.
        let direct = manager::pair_direct(
            &binary,
            "directdev",
            &["--data-dir".into(), data_dir.to_string_lossy().to_string(), "--port".into(), port.to_string()],
        )
        .await
        .expect("pair --direct");
        assert!(!direct.token.is_empty());
        assert_eq!(direct.fingerprint, fp);
        let _ = child.kill().await;
        let _ = std::fs::remove_dir_all(&data_dir);
    }
}

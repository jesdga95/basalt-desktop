//! The agent process and its client: start the bundled Rust agent, read where it listens and its token, then
//! JSON requests and the server-sent event stream over plain HTTP on loopback. Mirrors `app/src/main/agent.ts`.

use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::process::{Child, Command};

use crate::http1;
use crate::model::AgentEvent;

pub struct AgentProcess {
    child: Child,
    port: u16,
    token: String,
}

impl AgentProcess {
    pub fn client(&self) -> AgentClient {
        AgentClient { port: self.port, token: self.token.clone() }
    }

    /// Start the agent unless the caller already holds one; resolves with its port and token once it prints its line.
    pub async fn start(binary: &Path, user_data: &Path, name: &str) -> Result<AgentProcess, String> {
        let mut cmd = Command::new(binary);
        cmd.arg("--data-dir")
            .arg(user_data.join("agent"))
            .arg("--chats-dir")
            .arg(user_data.join("chats"))
            .arg("--name")
            .arg(name)
            .arg("--stop-with-stdin");
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        cmd.kill_on_drop(false);
        let mut child = cmd.spawn().map_err(|e| format!("could not start the agent at {}: {e}", binary.display()))?;
        let mut stderr_pipe = child.stderr.take();
        let errbuf = Arc::new(std::sync::Mutex::new(String::new()));
        let errbuf2 = errbuf.clone();
        tokio::spawn(async move {
            if let Some(pipe) = stderr_pipe.as_mut() {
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
        let mut stdout = BufReader::new(child.stdout.take().expect("agent stdout"));
        let started = tokio::time::timeout(std::time::Duration::from_secs(20), async {
            let mut out = String::new();
            loop {
                out.clear();
                let n = stdout.read_line(&mut out).await.map_err(|e| e.to_string())?;
                if n == 0 {
                    return Err("the agent stopped right after starting".to_string());
                }
                if let Some(line) = out.lines().find(|l| l.starts_with('{')) {
                    let v: Value = serde_json::from_str(line).map_err(|e| e.to_string())?;
                    let port = v["agent_port"].as_u64().ok_or("the agent printed no port")? as u16;
                    let token_file = v["token_file"].as_str().ok_or("the agent printed no token file")?;
                    let token = std::fs::read_to_string(token_file)
                        .map_err(|e| format!("could not read the agent token: {e}"))?
                        .trim()
                        .to_string();
                    return Ok((port, token));
                }
            }
        })
        .await;
        let (port, token) = match started {
            Ok(Ok(v)) => v,
            Ok(Err(e)) => {
                let err = errbuf.lock().unwrap().clone();
                let _ = child.start_kill();
                return Err(format!("{e}. {}", err.trim()).trim_end().to_string());
            }
            Err(_) => {
                let _ = child.start_kill();
                return Err("The agent did not start within 20 seconds.".into());
            }
        };
        Ok(AgentProcess { child, port, token })
    }

    /// Stop the agent: closing its stdin is the agreed signal, then kill as a backstop.
    pub async fn stop(&mut self) {
        if let Some(stdin) = self.child.stdin.take() {
            let mut stdin = stdin;
            let _ = stdin.shutdown().await;
        }
        let _ = self.child.start_kill();
    }
}

pub struct RunningAgent {
    process: AgentProcess,
    closed: Arc<AtomicBool>,
}

impl RunningAgent {
    pub async fn start(binary: &Path, user_data: &Path, name: &str) -> Result<RunningAgent, String> {
        let process = AgentProcess::start(binary, user_data, name).await?;
        Ok(RunningAgent { process, closed: Arc::new(AtomicBool::new(false)) })
    }

    pub fn client(&self) -> AgentClient {
        self.process.client()
    }

    /// Subscribe to the agent's events on a channel; reconnects until `close`. Returns the receiver side guard.
    pub fn subscribe(&self, tx: std::sync::mpsc::Sender<AgentEvent>) {
        let mut client = self.client();
        client.token = self.process.token.clone();
        let closed = self.closed.clone();
        tokio::spawn(async move {
            while !closed.load(Ordering::SeqCst) {
                if let Ok(()) = client.events_once(&tx).await {}
                if closed.load(Ordering::SeqCst) {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            }
        });
    }

    pub async fn stop(&mut self) {
        self.closed.store(true, Ordering::SeqCst);
        self.process.stop().await;
    }
}

/// JSON requests to the agent on loopback, bearer-token authenticated.
#[derive(Clone)]
pub struct AgentClient {
    port: u16,
    token: String,
}

impl AgentClient {
    pub async fn request(&self, method: &str, path: &str, body: Option<Value>) -> Result<Value, String> {
        let stream =
            TcpStream::connect(("127.0.0.1", self.port)).await.map_err(|e| format!("connect to the agent: {e}"))?;
        let mut headers = vec![("authorization".to_string(), format!("Bearer {}", self.token))];
        let bytes = body.as_ref().map(|b| b.to_string());
        if bytes.is_some() {
            headers.push(("content-type".into(), "application/json".into()));
        }
        let resp =
            http1::request(stream, method, path, "127.0.0.1", &headers, bytes.as_deref().map(|s| s.as_bytes())).await?;
        resp.json()
    }

    /// One connection's worth of `GET /a/v1/events`: each `data:` line is one event JSON.
    async fn events_once(&self, tx: &std::sync::mpsc::Sender<AgentEvent>) -> Result<(), String> {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).await.map_err(|e| e.to_string())?;
        let headers = [("authorization".to_string(), format!("Bearer {}", self.token))];
        http1::write_request(&mut stream, "GET", "/a/v1/events", "127.0.0.1", &headers, None).await?;
        let mut reader = http1::Reader::new(stream);
        let (status, _) = reader.head().await?;
        if status != 200 {
            return Err(format!("the agent's event stream answered HTTP {status}"));
        }
        while let Some(line) = reader.next_line().await? {
            let Some(data) = line.strip_prefix("data:") else { continue };
            let data = data.trim();
            if data.is_empty() {
                continue;
            }
            if let Ok(v) = serde_json::from_str::<Value>(data) {
                if tx.send(crate::model::parse_agent_event(&v)).is_err() {
                    return Ok(());
                }
            }
        }
        Ok(())
    }

    // Typed wrappers for the routes the pages call directly.

    pub async fn list_chats(&self, q: Option<&str>) -> Result<Vec<Value>, String> {
        let path = match q {
            Some(q) if !q.is_empty() => format!("/a/v1/chats?q={}", urlencoding(q)),
            _ => "/a/v1/chats".to_string(),
        };
        let v = self.request("GET", &path, None).await?;
        Ok(v["chats"].as_array().cloned().unwrap_or_default())
    }
}

fn urlencoding(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

//! The supervisor of `basalt serve`: starts it on loopback with a key only the Manager holds (or on the network when the API is shared), follows its output and
//! health, rebroadcasts its live state stream, stops it, and forwards requests to it.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::StreamExt;
use serde::Serialize;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, BufReader};

use crate::events::Hub;
use crate::share::Binding;

#[derive(Debug, Serialize, Clone, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Stopped,
    Starting,
    Running,
    Stopping,
    Failed,
}

#[derive(Debug, Serialize, Clone)]
pub struct Status {
    pub state: State,
    pub port: u16,
    pub pid: Option<u32>,
    /// Only the model bindings from launch. Saved configuration can change before restart.
    pub launched_packs: Option<BTreeMap<String, PathBuf>>,
    pub engine: Option<String>,
    pub error: Option<String>,
    pub health: Option<Value>,
    /// The command line the running engine was started with (Salty's live state shows it).
    pub command: Option<Vec<String>>,
}

/// Where the running (or last started) engine listens and the key the Manager sends it.
struct Conn {
    port: u16,
    key: Option<String>,
}

pub struct Supervisor {
    conn: Mutex<Conn>,
    status: Mutex<Status>,
    hub: Arc<Hub>,
    http: reqwest::Client,
}

pub struct Launch {
    pub engine_dir: PathBuf,
    pub engine_tag: String,
    pub config: PathBuf,
    pub binding: Binding,
    pub wrapper: Vec<String>,
    /// The folder with the engine's cuBLAS, first on its library path.
    pub libs: PathBuf,
    /// The folder for the engine's conversation files, when the config names none (the Manager's own).
    pub conversation_dir: Option<PathBuf>,
}

/// The engine's command line: the wrapper, then `bin/basalt serve` bound as the launch's binding says.
pub fn command_line(l: &Launch) -> Vec<String> {
    let mut v = l.wrapper.clone();
    v.push(crate::engine::source::engine_binary(&l.engine_dir).display().to_string());
    v.extend(["serve", "--config"].map(String::from));
    v.push(l.config.display().to_string());
    if let Some(d) = &l.conversation_dir {
        v.push("--conversation-cache-dir".into());
        v.push(d.display().to_string());
    }
    if let Some(k) = &l.binding.key_file {
        v.push("--api-key-file".into());
        v.push(k.display().to_string());
    }
    v.extend(["--host".to_string(), l.binding.host.clone(), "--port".to_string(), l.binding.port.to_string()]);
    v
}

fn launch_packs(config: &Path) -> Option<BTreeMap<String, PathBuf>> {
    let dir = config.parent()?;
    let raw = std::fs::read_to_string(config).ok()?;
    let config: Value = serde_json::from_str(&crate::config::strip_comments(&raw)).ok()?;
    Some(
        config["models"]
            .as_array()?
            .iter()
            .filter_map(|m| {
                let path = m["model"].as_str()?;
                let alias = m["alias"].as_str()?;
                if !path.ends_with(".basalt") || alias.is_empty() {
                    return None;
                }
                Some((alias.to_ascii_lowercase(), crate::models::inventory_path(dir.join(path))))
            })
            .collect(),
    )
}

impl Supervisor {
    pub fn new(port: u16, hub: Arc<Hub>) -> Arc<Self> {
        let http = reqwest::Client::builder().no_proxy().build().expect("http client");
        Arc::new(Supervisor {
            conn: Mutex::new(Conn { port, key: None }),
            status: Mutex::new(Status {
                state: State::Stopped,
                port,
                pid: None,
                launched_packs: None,
                engine: None,
                error: None,
                health: None,
                command: None,
            }),
            hub,
            http,
        })
    }

    pub fn status(&self) -> Status {
        self.status.lock().unwrap().clone()
    }

    fn set(&self, state: State, error: Option<String>) {
        let s = {
            let mut st = self.status.lock().unwrap();
            st.state = state;
            st.error = error;
            if matches!(st.state, State::Stopped | State::Failed) {
                st.pid = None;
                st.launched_packs = None;
                st.health = None;
                st.command = None;
            }
            st.clone()
        };
        self.publish(&s);
    }

    fn publish(&self, s: &Status) {
        if matches!(s.state, State::Stopped | State::Failed) {
            self.hub.clear_state();
        }
        self.hub.send(json!({"type": "server", "state": s.state, "pid":s.pid, "launched_packs":s.launched_packs, "error": s.error}));
    }

    /// The engine's URL for the Manager: always loopback, whatever the engine is bound to.
    pub fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.conn.lock().unwrap().port)
    }

    /// `req` with the engine's key when the engine was started with one.
    fn keyed(&self, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match &self.conn.lock().unwrap().key {
            Some(k) => req.bearer_auth(k),
            None => req,
        }
    }

    pub fn start(self: &Arc<Self>, launch: Launch) -> Result<(), String> {
        {
            let st = self.status.lock().unwrap();
            if matches!(st.state, State::Starting | State::Running | State::Stopping) {
                return Err(format!(
                    "the engine is {}",
                    serde_json::to_value(&st.state).unwrap().as_str().unwrap_or("")
                ));
            }
        }
        if let Some(d) = &launch.conversation_dir {
            std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
        }
        let b = &launch.binding;
        if std::net::TcpListener::bind((b.host.as_str(), b.port)).is_err() {
            return Err(format!(
                "port {} is taken on {}: stop what uses it or change {} (manager.json, or Settings > API)",
                b.port, b.host, b.setting
            ));
        }
        let key = b.key_file.as_deref().map(crate::share::read_or_create_key).transpose()?;
        *self.conn.lock().unwrap() = Conn { port: b.port, key };
        self.status.lock().unwrap().port = b.port;
        let launched_packs = launch_packs(&launch.config);
        let argv = command_line(&launch);
        self.hub.log("manager", &format!("starting: {}", argv.join(" ")));
        let mut cmd = crate::engine::command(&argv[0]);
        let (var, value) = crate::engine::cuda::env(&launch.libs);
        cmd.args(&argv[1..])
            .env(var, value)
            .current_dir(&launch.engine_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(false);
        let mut child = cmd.spawn().map_err(|e| format!("{}: {e}", argv[0]))?;
        #[cfg(windows)]
        let job = match engine_job(&child) {
            Ok(job) => job,
            Err(e) => {
                let _ = child.start_kill();
                return Err(format!("could not supervise the engine: {e}"));
            }
        };
        {
            let mut st = self.status.lock().unwrap();
            st.pid = child.id();
            st.engine = Some(launch.engine_tag.clone());
            st.health = None;
            st.launched_packs = launched_packs;
            st.command = Some(argv.clone());
        }
        self.set(State::Starting, None);
        for pipe in [
            child.stdout.take().map(|p| Box::new(p) as Box<dyn tokio::io::AsyncRead + Unpin + Send>),
            child.stderr.take().map(|p| Box::new(p) as Box<dyn tokio::io::AsyncRead + Unpin + Send>),
        ]
        .into_iter()
        .flatten()
        {
            let hub = self.hub.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(pipe).lines();
                while let Ok(Some(l)) = lines.next_line().await {
                    hub.log("engine", &l);
                }
            });
        }
        let me = self.clone();
        tokio::spawn(async move {
            let status = child.wait().await;
            #[cfg(windows)]
            drop(job);
            let stopping = me.status().state == State::Stopping;
            match status {
                Ok(s) if s.success() || stopping => me.set(State::Stopped, None),
                Ok(s) => me.set(State::Failed, Some(format!("the engine exited ({s}): see the log"))),
                Err(e) => me.set(State::Failed, Some(e.to_string())),
            }
        });
        let me = self.clone();
        tokio::spawn(async move { me.follow().await });
        Ok(())
    }

    /// Poll /health until the server answers, then relay its state stream while it runs.
    async fn follow(self: Arc<Self>) {
        loop {
            let state = self.status().state;
            if !matches!(state, State::Starting | State::Running) {
                return;
            }
            if let Ok(r) = self.keyed(self.http.get(self.url("/health"))).timeout(Duration::from_secs(5)).send().await {
                if let Ok(h) = r.json::<Value>().await {
                    self.status.lock().unwrap().health = Some(h);
                    if state == State::Starting {
                        self.set(State::Running, None);
                    }
                    self.relay_state().await;
                }
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }

    async fn relay_state(&self) {
        let Ok(resp) = self.keyed(self.http.get(self.url("/api/state/stream"))).send().await else { return };
        if !resp.status().is_success() {
            return;
        }
        let mut body = resp.bytes_stream();
        let mut buf = String::new();
        while let Some(Ok(chunk)) = body.next().await {
            buf.push_str(&String::from_utf8_lossy(&chunk));
            while let Some(i) = buf.find("\n\n") {
                let frame: String = buf.drain(..i + 2).collect();
                let data: String = frame
                    .lines()
                    .filter_map(|l| l.strip_prefix("data:"))
                    .map(|l| l.trim_start())
                    .collect::<Vec<_>>()
                    .join("\n");
                if let Ok(v) = serde_json::from_str::<Value>(&data) {
                    self.hub.send(json!({"type": "state", "data": v}));
                }
            }
            if !matches!(self.status().state, State::Running) {
                return;
            }
        }
    }

    /// Wait until the engine answers its health check with status ok and no model loading; an exit or the timeout is
    /// an error that says why.
    pub async fn wait_healthy(&self, timeout: Duration) -> Result<(), String> {
        let end = tokio::time::Instant::now() + timeout;
        loop {
            let s = self.status();
            match s.state {
                State::Failed => return Err(s.error.unwrap_or_else(|| "the engine exited".into())),
                State::Stopped | State::Stopping => return Err("the engine stopped".into()),
                _ => {}
            }
            // asked fresh each time: the follower reads /health once, then relays the state stream
            if s.state == State::Running {
                if let Ok(r) =
                    self.keyed(self.http.get(self.url("/health"))).timeout(Duration::from_secs(5)).send().await
                {
                    if let Ok(h) = r.json::<Value>().await {
                        if h["status"] == "ok" && h["loading"] != true {
                            return Ok(());
                        }
                    }
                }
            }
            if tokio::time::Instant::now() >= end {
                return Err(format!("it did not report healthy in {} s", timeout.as_secs()));
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    pub async fn stop(&self) -> Result<(), String> {
        self.stop_if(None).await
    }

    fn begin_stop(&self, expected_pid: Option<u32>) -> Result<u32, String> {
        let mut st = self.status.lock().unwrap();
        let pid = match (&st.state, st.pid) {
            (State::Starting | State::Running, Some(pid)) => pid,
            _ => return Err("the engine is not running".into()),
        };
        if expected_pid.is_some_and(|expected| expected != pid) {
            return Err("the engine changed before the restart".into());
        }
        st.state = State::Stopping;
        st.error = None;
        self.publish(&st);
        Ok(pid)
    }

    pub async fn stop_if(&self, expected_pid: Option<u32>) -> Result<(), String> {
        let pid = self.begin_stop(expected_pid)?;
        terminate(pid, false);
        for _ in 0..60 {
            let status = self.status();
            if status.state != State::Stopping || status.pid != Some(pid) {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        if self.status().pid != Some(pid) {
            return Ok(());
        }
        self.hub.log("manager", "the engine did not stop in 30 s: killing it");
        terminate(pid, true);
        Ok(())
    }

    /// POST a control route of the engine (`/load`, `/unload`, `/sleep`, `/wake`) and return its answer.
    pub async fn control(&self, path: &str, body: Value) -> Result<(u16, Value), String> {
        if self.status().state != State::Running {
            return Err("the engine is not running: start it first".into());
        }
        let r = self
            .keyed(self.http.post(self.url(path)))
            .json(&body)
            .timeout(Duration::from_secs(600))
            .send()
            .await
            .map_err(|e| e.to_string())?;
        let code = r.status().as_u16();
        Ok((code, r.json().await.unwrap_or(Value::Null)))
    }

    /// Forward one request to the engine with its key, streaming the answer back.
    pub async fn forward(
        &self,
        method: axum::http::Method,
        path_query: &str,
        headers: &axum::http::HeaderMap,
        body: axum::body::Body,
    ) -> axum::response::Response {
        use axum::response::IntoResponse;
        if self.status().state != State::Running {
            return (
                axum::http::StatusCode::SERVICE_UNAVAILABLE,
                axum::Json(json!({"error": "the engine is not running: start it from the Engine page"})),
            )
                .into_response();
        }
        let mut req = self.keyed(self.http.request(method, self.url(path_query)));
        for (k, v) in headers {
            let n = k.as_str();
            if !matches!(
                n,
                "host" | "authorization" | "x-api-key" | "origin" | "content-length" | "connection" | "upgrade"
            ) {
                req = req.header(k, v);
            }
        }
        let stream = body.into_data_stream();
        let req = req.body(reqwest::Body::wrap_stream(stream));
        match req.send().await {
            Ok(r) => {
                let mut b = axum::response::Response::builder().status(r.status().as_u16());
                for (k, v) in r.headers() {
                    if !matches!(k.as_str(), "content-length" | "transfer-encoding" | "connection") {
                        b = b.header(k, v);
                    }
                }
                b.body(axum::body::Body::from_stream(r.bytes_stream()))
                    .unwrap_or_else(|e| e.to_string().into_response())
            }
            Err(e) => {
                (axum::http::StatusCode::BAD_GATEWAY, axum::Json(json!({"error": e.to_string()}))).into_response()
            }
        }
    }
}

#[cfg(unix)]
fn terminate(pid: u32, force: bool) {
    unsafe {
        libc::kill(pid as i32, if force { libc::SIGKILL } else { libc::SIGTERM });
    }
}

#[cfg(windows)]
fn terminate(pid: u32, force: bool) {
    use std::os::windows::process::CommandExt;
    let mut c = std::process::Command::new("taskkill");
    c.creation_flags(0x08000000);
    c.args(["/PID", &pid.to_string(), "/T"]);
    if force {
        c.arg("/F");
    }
    let _ = c.status();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// Sets its flag when dropped: the engine's side of a request that ended.
    struct Ended(Arc<AtomicBool>);
    impl Drop for Ended {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    /// An engine stand-in whose `/hold` never answers and whose `/stream` sends one chunk, then nothing; each notes
    /// when its request ends (axum drops the handler when its client closes the connection).
    async fn engine(hold: Arc<AtomicBool>, stream: Arc<AtomicBool>) -> u16 {
        let app = axum::Router::new()
            .route(
                "/hold",
                axum::routing::post(move || {
                    let g = Ended(hold.clone());
                    async move {
                        let _g = g;
                        std::future::pending::<()>().await;
                    }
                }),
            )
            .route(
                "/stream",
                axum::routing::post(move || {
                    let g = Ended(stream.clone());
                    async move {
                        let s = futures_util::stream::unfold((g, true), |(g, first)| async move {
                            if !first {
                                std::future::pending::<()>().await;
                            }
                            Some((Ok::<_, std::io::Error>(axum::body::Bytes::from("data: x\n\n")), (g, false)))
                        });
                        axum::body::Body::from_stream(s)
                    }
                }),
            );
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        port
    }

    async fn ended(flag: &AtomicBool) -> bool {
        for _ in 0..20 {
            if flag.load(Ordering::SeqCst) {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        false
    }

    #[tokio::test]
    async fn the_proxy_closes_the_engine_request_when_its_client_goes_away() {
        basalt_common::fetch::install_tls_provider();
        let (hold, stream) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
        let sup = Supervisor::new(engine(hold.clone(), stream.clone()).await, Arc::new(Hub::default()));
        sup.set(State::Running, None);
        let app = axum::Router::new().fallback(move |m: axum::http::Method, r: axum::extract::Request| {
            let sup = sup.clone();
            async move {
                let pq = r.uri().path_and_query().map(|p| p.as_str().to_string()).unwrap_or_default();
                let h = r.headers().clone();
                sup.forward(m, &pq, &h, r.into_body()).await
            }
        });
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        for (path, flag) in [("/hold", &hold), ("/stream", &stream)] {
            let mut c = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            c.write_all(format!("POST {path} HTTP/1.1\r\nhost: x\r\ncontent-length: 2\r\n\r\n{{}}").as_bytes())
                .await
                .unwrap();
            if path == "/stream" {
                // the first chunk is in the client's hands: the reply is streaming
                let mut buf = [0u8; 512];
                let n = c.read(&mut buf).await.unwrap();
                assert!(String::from_utf8_lossy(&buf[..n]).starts_with("HTTP/1.1 200"));
            } else {
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
            assert!(!flag.load(Ordering::SeqCst), "{path} ended before its client left");
            drop(c);
            assert!(ended(flag).await, "{path}: the engine request outlived its client");
        }
    }

    #[test]
    fn conditional_stop_rejects_a_replacement_before_changing_its_state() {
        let sup = Supervisor::new(0, Arc::new(Hub::default()));
        sup.status.lock().unwrap().pid = Some(8);
        sup.set(State::Running, None);
        assert!(sup.begin_stop(Some(7)).unwrap_err().contains("changed"));
        assert_eq!(sup.status().state, State::Running);
    }
    #[test]
    fn launch_bindings_resolve_relative_files_and_exclude_other_settings() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("config.json");
        std::fs::write(&cfg, r#"{"models":[{"alias":"Q","model":"./packs/a.basalt","kv":"int8"}]}"#).unwrap();
        let snapshot = launch_packs(&cfg).unwrap();
        std::fs::write(&cfg, "{}").unwrap();
        assert_eq!(snapshot.len(), 1);
        assert_eq!(snapshot["q"].as_os_str(), dir.path().join("packs").join("a.basalt").as_os_str());
    }
    fn launch(host: &str, port: u16, key: bool) -> Launch {
        Launch {
            engine_dir: "/e".into(),
            engine_tag: "v0.7.3".into(),
            config: "/d/basalt_config.json".into(),
            binding: Binding {
                host: host.into(),
                port,
                setting: "engine_port",
                key_file: key.then(|| "/d/engine.key".into()),
            },
            wrapper: vec!["systemd-run".into(), "--user".into(), "--scope".into(), "--".into()],
            libs: "/d/cuda/13.1.0.3".into(),
            conversation_dir: Some("/d/cache/conversations".into()),
        }
    }

    #[test]
    fn the_engine_argv_follows_its_binding() {
        let argv = command_line(&launch("127.0.0.1", 18080, true));
        assert_eq!(argv[0], "systemd-run");
        assert_eq!(argv[4], crate::engine::source::engine_binary(std::path::Path::new("/e")).display().to_string());
        assert_eq!(argv[argv.len() - 4..], ["--host", "127.0.0.1", "--port", "18080"]);
        assert!(argv.windows(2).any(|w| w[0] == "--api-key-file" && w[1] == "/d/engine.key"));
        assert!(argv.windows(2).any(|w| w[0] == "--conversation-cache-dir" && w[1] == "/d/cache/conversations"));

        let argv = command_line(&launch("0.0.0.0", 8080, true));
        assert_eq!(argv[argv.len() - 4..], ["--host", "0.0.0.0", "--port", "8080"]);
        assert!(argv.contains(&"--api-key-file".to_string()));

        let argv = command_line(&launch("0.0.0.0", 8080, false));
        assert_eq!(argv[argv.len() - 4..], ["--host", "0.0.0.0", "--port", "8080"]);
        assert!(!argv.contains(&"--api-key-file".to_string()));
    }
}

/// Windows can terminate the Manager without running its shutdown future.
/// Hold a private job for the engine and its workers until the engine exits.
#[cfg(windows)]
fn engine_job(child: &tokio::process::Child) -> std::io::Result<std::os::windows::io::OwnedHandle> {
    use std::io::Error;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::System::JobObjects::*;

    let process = child.raw_handle().ok_or_else(|| Error::other("engine already exited"))?;
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    // SAFETY: the job is unnamed and non-inheritable. Transfer its only handle to OwnedHandle.
    // The child owns the borrowed process handle and limits lives through SetInformationJobObject.
    unsafe {
        let raw = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if raw.is_null() {
            return Err(Error::last_os_error());
        }
        let job = OwnedHandle::from_raw_handle(raw);
        if SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            std::ptr::from_ref(&limits).cast(),
            std::mem::size_of_val(&limits) as u32,
        ) == 0
            || AssignProcessToJobObject(job.as_raw_handle(), process) == 0
        {
            return Err(Error::last_os_error());
        }
        Ok(job)
    }
}

#[cfg(windows)]
#[tokio::test]
async fn closing_the_engine_job_stops_its_process() {
    let mut child = crate::engine::command("ping.exe")
        .args(["-t", "127.0.0.1"])
        .stdout(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let job = engine_job(&child).unwrap();
    assert!(child.try_wait().unwrap().is_none());
    drop(job);
    tokio::time::timeout(Duration::from_secs(5), child.wait()).await.unwrap().unwrap();
}

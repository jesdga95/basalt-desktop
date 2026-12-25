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

/// How often the follower asks the engine's /health.
const HEALTH_EVERY: Duration = Duration::from_secs(1);

/// Where the running (or last started) engine listens and the key the Manager sends it.
struct Conn {
    host: String,
    port: u16,
    key: Option<String>,
}

/// How long a stop waits for the port the engine held to be free again.
const PORT_FREE_WAIT: Duration = Duration::from_secs(2);

pub struct Supervisor {
    conn: Mutex<Conn>,
    /// Held while the engine runs: it ends the engine with the Manager (see `engine::lifeline`).
    guard: Mutex<Option<crate::engine::lifeline::Guard>>,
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

/// Whether a /health answer says the engine can serve: status ok and no model loading, and with `loaded` the model
/// in the card (an engine that does not say, such as a stand-in, is taken at its word).
fn is_ready(h: &Value, loaded: bool) -> bool {
    h["status"] == "ok" && h["loading"] != true && (!loaded || h["loaded"] != false)
}

impl Supervisor {
    pub fn new(port: u16, hub: Arc<Hub>) -> Arc<Self> {
        let http = reqwest::Client::builder().no_proxy().build().expect("http client");
        Arc::new(Supervisor {
            conn: Mutex::new(Conn { host: String::new(), port, key: None }),
            guard: Mutex::new(None),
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
        *self.conn.lock().unwrap() = Conn { host: b.host.clone(), port: b.port, key };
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
        let (mut child, guard) =
            crate::engine::lifeline::spawn(cmd).map_err(|e| format!("could not start {}: {e}", argv[0]))?;
        *self.guard.lock().unwrap() = Some(guard);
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
            // what is left under the engine goes with it
            me.guard.lock().unwrap().take();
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

    /// Poll /health while the engine runs and keep its last answer in the status, so it moves with the engine (the
    /// model checks, then the load); relay its state stream alongside, started again whenever it ends.
    async fn follow(self: Arc<Self>) {
        let mut relay: Option<tokio::task::JoinHandle<()>> = None;
        loop {
            let state = self.status().state;
            if !matches!(state, State::Starting | State::Running) {
                break;
            }
            if let Some(h) = self.health().await {
                {
                    let mut st = self.status.lock().unwrap();
                    if !matches!(st.state, State::Starting | State::Running) {
                        break;
                    }
                    st.health = Some(h);
                }
                if state == State::Starting {
                    self.set(State::Running, None);
                }
                if relay.as_ref().is_none_or(|r| r.is_finished()) {
                    let me = self.clone();
                    relay = Some(tokio::spawn(async move { me.relay_state().await }));
                }
            }
            tokio::time::sleep(HEALTH_EVERY).await;
        }
        if let Some(r) = relay {
            r.abort();
        }
    }

    /// The engine's /health answer, whatever its status code (a starting engine answers 503 with its progress).
    async fn health(&self) -> Option<Value> {
        let r = self.keyed(self.http.get(self.url("/health"))).timeout(Duration::from_secs(5)).send().await.ok()?;
        r.json::<Value>().await.ok()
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
        self.wait_for(timeout, false).await
    }

    /// `wait_healthy`, and the model is in the card: an engine that is up but has not started loading yet, or whose
    /// load is about to fail, answers ok with nothing loading, and must not count as ready.
    pub async fn wait_loaded(&self, timeout: Duration) -> Result<(), String> {
        self.wait_for(timeout, true).await
    }

    async fn wait_for(&self, timeout: Duration, loaded: bool) -> Result<(), String> {
        let end = tokio::time::Instant::now() + timeout;
        loop {
            let s = self.status();
            match s.state {
                State::Failed => {
                    let why = s.error.unwrap_or_else(|| "the engine exited".into());
                    return Err(match self.last_engine_error() {
                        Some(line) => format!("{why}: {line}"),
                        None => why,
                    });
                }
                State::Stopped | State::Stopping => return Err("the engine stopped".into()),
                _ => {}
            }
            // asked fresh each time: the follower's copy can be a second old
            if s.state == State::Running {
                if let Some(h) = self.health().await {
                    if is_ready(&h, loaded) {
                        return Ok(());
                    }
                }
            }
            if tokio::time::Instant::now() >= end {
                return Err(format!("it did not report healthy in {} s", timeout.as_secs()));
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    /// The engine's last `error:` line, which says why it ended.
    fn last_engine_error(&self) -> Option<String> {
        self.hub.recent_logs(40).iter().rev().find_map(|l| {
            let text = l["text"].as_str()?;
            (l["source"] == "engine").then(|| text.split_once("error:").map(|(_, e)| e.trim().to_owned())).flatten()
        })
    }

    pub async fn stop(&self) -> Result<(), String> {
        let pid = {
            let st = self.status.lock().unwrap();
            match (&st.state, st.pid) {
                (State::Starting | State::Running, Some(pid)) => pid,
                _ => return Err("the engine is not running".into()),
            }
        };
        self.set(State::Stopping, None);
        #[cfg(unix)]
        // SAFETY: the pid is the engine's, which this Supervisor has not reaped yet.
        unsafe {
            libc::kill(pid as i32, libc::SIGTERM);
        }
        // a windowless console process has no polite stop (taskkill without /F refuses it): end it at once
        #[cfg(windows)]
        {
            let _ = pid;
            self.kill();
        }
        for _ in 0..60 {
            if self.status().state != State::Stopping {
                self.wait_for_port().await;
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        self.hub.log("manager", "the engine did not stop in 30 s: killing it");
        self.kill();
        Ok(())
    }

    /// Wait, for a moment, until the port the engine held can be bound again. On Windows the sockets of an engine that
    /// is gone (a connection it had open to a client, in LAST_ACK) are freed a few tens of milliseconds later, and a
    /// start right after the stop would be refused for them. A port that stays taken is not this engine's: the start
    /// says so.
    async fn wait_for_port(&self) {
        let (host, port) = {
            let c = self.conn.lock().unwrap();
            (c.host.clone(), c.port)
        };
        if host.is_empty() {
            return;
        }
        let end = tokio::time::Instant::now() + PORT_FREE_WAIT;
        while std::net::TcpListener::bind((host.as_str(), port)).is_err() && tokio::time::Instant::now() < end {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// End the engine and everything under it now.
    fn kill(&self) {
        if let Some(g) = self.guard.lock().unwrap().as_ref() {
            g.kill();
        }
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

    #[test]
    fn an_engine_that_is_up_but_has_loaded_nothing_is_not_ready_for_a_setup() {
        let up = json!({"status":"ok","loading":false,"loaded":false});
        assert!(is_ready(&up, false), "a version switch only needs the engine to answer");
        assert!(!is_ready(&up, true), "a setup waits for the model: this is the answer just before a failed load");
        assert!(!is_ready(&json!({"status":"ok","loading":true,"loaded":false}), true));
        assert!(is_ready(&json!({"status":"ok","loading":false,"loaded":true}), true));
        assert!(
            is_ready(&json!({"status":"ok","loading":false}), true),
            "a stand-in that does not say is taken at its word"
        );
        assert!(!is_ready(&json!({"status":"starting"}), false));
    }

    #[tokio::test]
    async fn a_failed_engine_names_its_last_error() {
        let hub = Arc::new(Hub::default());
        let sup = Supervisor::new(1, hub.clone());
        hub.log("engine", "[server] ready    http://127.0.0.1:1/v1");
        hub.log("engine", "[server] error: gemma did not load: --max-context 65536 needs 3435 MiB, 3034 MiB available");
        hub.log("engine", "[server] stopped");
        sup.set(State::Failed, Some("the engine exited (exit code: 1): see the log".into()));
        let e = sup.wait_loaded(Duration::from_secs(1)).await.unwrap_err();
        assert!(e.starts_with("the engine exited (exit code: 1)") && e.ends_with("3034 MiB available"), "{e}");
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

    #[tokio::test]
    async fn the_health_in_the_status_follows_the_engine_while_its_state_stream_stays_open() {
        basalt_common::fetch::install_tls_provider();
        use std::sync::atomic::AtomicUsize;
        let (asked, streams) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (a, st) = (asked.clone(), streams.clone());
        // a starting engine: 503 with its checks' progress for the first answers, then ok; its state stream stays open
        let app = axum::Router::new()
            .route(
                "/health",
                axum::routing::get(move || {
                    let n = a.fetch_add(1, Ordering::SeqCst);
                    async move {
                        if n < 2 {
                            let body = json!({"status": "starting", "startup": {"checked": n, "total": 2}});
                            (axum::http::StatusCode::SERVICE_UNAVAILABLE, axum::Json(body))
                        } else {
                            (axum::http::StatusCode::OK, axum::Json(json!({"status": "ok", "loading": n < 3})))
                        }
                    }
                }),
            )
            .route(
                "/api/state/stream",
                axum::routing::get(move || {
                    st.fetch_add(1, Ordering::SeqCst);
                    let s = futures_util::stream::unfold((), |()| async {
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        Some((Ok::<_, std::io::Error>(axum::body::Bytes::from("data: {}\n\n")), ()))
                    });
                    async move { axum::body::Body::from_stream(s) }
                }),
            );
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        let sup = Supervisor::new(port, Arc::new(Hub::default()));
        sup.set(State::Starting, None);
        tokio::spawn(sup.clone().follow());
        let mut seen = Vec::new();
        for _ in 0..100 {
            if let Some(h) = sup.status().health {
                if seen.last() != Some(&h) {
                    seen.push(h.clone());
                }
                if h["status"] == "ok" && h["loading"] == false {
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(seen.first().map(|h| h["status"].clone()), Some(json!("starting")), "{seen:?}");
        assert_eq!(seen.last(), Some(&json!({"status": "ok", "loading": false})), "{seen:?}");
        assert_eq!(sup.status().state, State::Running);
        // one stream the whole time: the health moved on while it was relayed
        assert_eq!(streams.load(Ordering::SeqCst), 1);
        sup.set(State::Stopped, None);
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

    /// An engine folder whose binary only sleeps, and the launch that starts it on `port`.
    #[cfg(unix)]
    fn sleeper(dir: &Path) -> impl Fn(u16) -> Launch + use<> {
        use std::os::unix::fs::PermissionsExt;
        let eng = dir.join("engine");
        let bin = crate::engine::source::engine_binary(&eng);
        std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
        std::fs::write(&bin, "#!/bin/sh\nexec sleep 60\n").unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let (config, libs) = (dir.join("basalt_config.json"), dir.join("cuda"));
        move |port| Launch {
            engine_dir: eng.clone(),
            engine_tag: "v0".into(),
            config: config.clone(),
            binding: Binding { host: "127.0.0.1".into(), port, setting: "engine_port", key_file: None },
            wrapper: Vec::new(),
            libs: libs.clone(),
            conversation_dir: None,
        }
    }

    #[cfg(unix)]
    fn free_port() -> u16 {
        std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_start_right_after_a_stop_is_not_refused_for_the_port_the_engine_just_held() {
        let dir = tempfile::tempdir().unwrap();
        let (launch, port) = (sleeper(dir.path()), free_port());
        let sup = Supervisor::new(port, Arc::new(Hub::default()));
        sup.start(launch(port)).unwrap();
        // what the engine leaves open for a moment after it ends (on Windows, a connection to a client): held past the
        // 500 ms the stop looks again after
        let held = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(1200));
            drop(held);
        });
        sup.stop().await.unwrap();
        sup.start(launch(port)).expect("the start was refused for the port of the engine that had just stopped");
        sup.stop().await.unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_port_another_program_holds_is_refused_with_the_same_message_at_a_start_and_after_a_stop() {
        let dir = tempfile::tempdir().unwrap();
        let (launch, port) = (sleeper(dir.path()), free_port());
        let said = format!(
            "port {port} is taken on 127.0.0.1: stop what uses it or change engine_port (manager.json, or Settings > API)"
        );
        let sup = Supervisor::new(port, Arc::new(Hub::default()));
        let held = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
        assert_eq!(sup.start(launch(port)).unwrap_err(), said);
        drop(held);
        sup.start(launch(port)).unwrap();
        // a program that takes the port while the engine runs keeps it: the stop waits a moment, the start says so
        let held = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
        sup.stop().await.unwrap();
        assert_eq!(sup.start(launch(port)).unwrap_err(), said);
        drop(held);
    }
}

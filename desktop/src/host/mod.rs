//! Service boundary for the native desktop. Requests and events never leave the process.
mod bench;
mod instance;
mod pair;
mod process;
mod ssh;
mod transport;
mod uninstall;
mod updates;
pub use instance::{Claim, Guard, Raise, claim};
pub use updates::Updates;
mod vault;
use crate::{
    bundle::LOCAL,
    state::{list, text},
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value as V, json};
use std::{collections::HashMap, path::PathBuf, process::Stdio, sync::Arc, time::Duration};
use tokio::{process::Child, sync::Mutex, task::JoinHandle, time::sleep};
use transport::Remote;
pub use vault::{KEYRING_LOCKED, KEYRING_UNAVAILABLE, Keychain, PAIR_AGAIN, System, Vault};
/// The desktop's data folder: `BASALT_NATIVE_PROFILE`, else `Basalt Desktop` in the OS data folder.
pub fn profile() -> Option<PathBuf> {
    std::env::var_os("BASALT_NATIVE_PROFILE")
        .map(PathBuf::from)
        .or_else(|| dirs::data_dir().map(|dir| dir.join("Basalt Desktop")))
}

/// An error as the window shows it: the messages of its chain, joined as sentences where they end one, so a context
/// such as "Could not connect." and its cause read "Could not connect. Connection refused." rather than "X.: Y".
pub fn message(e: &anyhow::Error) -> String {
    let mut out = String::new();
    for part in e.chain().map(ToString::to_string) {
        if !out.is_empty() {
            out.push_str(if out.ends_with(['.', '!', '?']) { " " } else { ": " });
        }
        out.push_str(&part);
    }
    out
}
/// How long to wait before the Agent's events are read again, which starts the Agent when it has ended. The pause doubles
/// up to five seconds while the Agent keeps failing at once, and is short again after one that ran.
fn next_pause(last: Duration, ran: Duration) -> Duration {
    const FIRST: Duration = Duration::from_millis(500);
    const MOST: Duration = Duration::from_secs(5);
    if last.is_zero() || ran > MOST { FIRST } else { (last * 2).min(MOST) }
}
type Events = async_channel::Sender<V>;
async fn push(out: &Events, event: &str, data: V) -> Result<()> {
    out.send(json!({"event":event,"data":data})).await.map_err(|_| anyhow::anyhow!("Window closed."))
}
fn port(v: &V) -> Result<u16> {
    v.as_u64().and_then(|v| u16::try_from(v).ok()).filter(|v| *v != 0).context("Invalid Manager port.")
}
/// How far a connection was checked. Each level allows the ones below it.
#[derive(Clone, Copy, PartialEq, PartialOrd)]
enum Checked {
    /// Only the routes every protocol keeps (docs/protocol.md, "Updates"): the Manager update itself.
    No,
    /// The Manager speaks this Desktop's protocol: requests that never start an update.
    Protocol,
    /// Checked on connecting, which also starts a due update.
    Negotiated,
}
struct Connection {
    remote: Arc<Remote>,
    tunnel: Option<Child>,
    checked: Checked,
}
struct Host {
    /// This host, for tasks that outlive the request that started them.
    this: std::sync::Weak<Host>,
    /// Manager updates running and failed in this session (ssh/upgrade.rs).
    upgrades: std::sync::Mutex<ssh::upgrade::Upgrades>,
    /// Woken when a Manager update ends, so a connection waiting for it retries at once.
    upgraded: tokio::sync::Notify,
    updates: Updates,
    out: Events,
    name: String,
    profile: PathBuf,
    agent: Mutex<Option<process::Agent>>,
    local: Mutex<Option<Child>>,
    local_manager: process::LocalManager,
    store: Mutex<vault::Store>,
    connections: Mutex<HashMap<String, Arc<Mutex<Option<Connection>>>>>,
    /// Set once Remove Basalt starts: nothing reconnects to a Manager or starts the Agent again.
    removing: std::sync::atomic::AtomicBool,
}
impl Host {
    fn removing(&self) -> bool {
        self.removing.load(std::sync::atomic::Ordering::SeqCst)
    }
    async fn connection(&self, id: &str) -> Result<Arc<Remote>> {
        ensure!(!self.removing(), "Basalt is being removed.");
        self.open(id, Checked::Negotiated).await
    }
    /// The connection to a paired machine's Manager, starting the local one when needed. It never starts an update,
    /// and refuses a Manager that speaks another protocol.
    async fn link(&self, id: &str) -> Result<Arc<Remote>> {
        self.open(id, Checked::Protocol).await
    }
    async fn open(&self, id: &str, check: Checked) -> Result<Arc<Remote>> {
        let slot = self.connections.lock().await.entry(id.into()).or_default().clone();
        let mut conn = slot.lock().await;
        if let Some(c) = conn.as_mut() {
            let alive = match c.tunnel.as_mut() {
                Some(t) => t.try_wait()?.is_none(),
                None => true,
            };
            if alive && c.checked >= check {
                return Ok(c.remote.clone());
            }
        }
        let (m, token) = {
            let mut store = self.store.lock().await;
            (store.find(id)?.clone(), store.token(id)?)
        };
        let mut ep = json!({"host":m["host"],"port":m["port"],"fingerprint":m["fingerprint"],"token":token});
        let mut tunnel = None;
        if m["kind"] == "local" {
            self.local().await?;
        }
        if m["kind"] == "ssh" && m["lan"] != true {
            let (p, t) = ssh::tunnel(&m).await?;
            ep["host"] = json!("127.0.0.1");
            ep["port"] = json!(p);
            tunnel = Some(t);
        }
        let remote = Arc::new(Remote::new(ep)?);
        match check {
            Checked::Negotiated => ssh::upgrade::negotiate(self, &m, &remote).await?,
            Checked::Protocol => ssh::upgrade::admit(self, &m, &remote).await?,
            Checked::No => {}
        }
        *conn = Some(Connection { remote: remote.clone(), tunnel, checked: check });
        Ok(remote)
    }
    async fn current_id(&self) -> String {
        text(&self.store.lock().await.doc["current"]).to_owned()
    }
    /// Pass on `r`, an answer from machine `id`. When its Manager refused the device token, the machine needs pairing
    /// again, now and at the next start.
    async fn answered<T>(&self, id: &str, r: Result<T>) -> Result<T> {
        if let Err(e) = &r
            && Keychain::of(e) == Keychain::Gone
        {
            self.store.lock().await.refused(id);
            self.connections.lock().await.remove(id);
        }
        r
    }
    /// Hold startup reads and the stream until the Manager is compatible. Register before
    /// negotiation so even an update that finishes during the check wakes this request.
    async fn ready(&self, id: &str) -> Result<Arc<Remote>> {
        loop {
            let finished = self.upgraded.notified();
            match self.connection(id).await {
                Err(e) if e.is::<ssh::upgrade::Updating>() => {
                    let running = self.upgrades.lock().unwrap().running(id);
                    if running {
                        finished.await;
                    }
                }
                result => return result,
            }
        }
    }
    async fn peek(&self, id: &str) -> Result<V> {
        let c = self.link(id).await?;
        let server = c.call("GET", "/m/v1/server", &V::Null).await?;
        let mut result = json!({"state":server["state"],"model":""});
        if server["state"] == "running"
            && let Ok(f) = c.call("GET", "/m/v1/state", &V::Null).await
        {
            result["model"] = list(&f["models"])
                .iter()
                .find(|m| m["status"]["value"] == "loaded")
                .map(|m| m["id"].clone())
                .unwrap_or_else(|| f["engine"]["model"].clone());
        }
        Ok(result)
    }
    async fn call(&self, ch: &str, args: &V) -> Result<V> {
        match ch {
            "machines:list" => Ok(self.store.lock().await.doc["machines"].clone()),
            "machines:current" => Ok(self.store.lock().await.current()),
            "machines:select" | "machines:remove" => {
                let id = text(&args[0]);
                #[cfg(target_os = "macos")]
                vault::mac::allow(id);
                self.store.lock().await.change(id, ch == "machines:remove")?;
                self.connections.lock().await.remove(id);
                Ok(V::Null)
            }
            "machines:peek" => {
                let id = text(&args[0]);
                let peek = async { self.answered(id, self.peek(id).await).await };
                Ok(match tokio::time::timeout(Duration::from_secs(4), peek).await {
                    Ok(Ok(v)) => v,
                    // its token is gone: the server menu shows it as needing pairing again
                    Ok(Err(e)) if Keychain::of(&e) == Keychain::Gone => json!({"state":"unpaired","model":""}),
                    _ => json!({"state":"offline","model":""}),
                })
            }
            "machines:discover" => pair::discover().await,
            "pair:gpu" => Ok(json!(process::gpu().await)),
            "pair:local" => self.pair_local().await,
            "pair:lan" | "pair:ssh" => {
                let m = match ch {
                    "pair:lan" => pair::lan(args, &self.name).await?,
                    _ => ssh::install(self, args).await?,
                };
                self.store.lock().await.add(m)
            }
            "agent:request" => self.agent_request(args).await,
            "manager:startup" => {
                let id = self.current_id().await;
                let r = self.ready(&id).await?.call("GET", text(&args[0]), &V::Null).await;
                self.answered(&id, r).await
            }
            "manager:stop-for-update" => self.stop_for_update(args).await,
            "manager:request" => {
                let id = self.current_id().await;
                let r = self.connection(&id).await?.call(text(&args[0]), text(&args[1]), &args[2]).await;
                self.answered(&id, r).await
            }
            "benchmark:plan" => Ok(bench::plan(&args[0])),
            "benchmark:step" => bench::step(self.connection(&self.current_id().await).await?.as_ref(), args).await,
            "update:automatic" => {
                let path = self.profile.join("manual-updates");
                if args[0] == true {
                    if path.try_exists()? {
                        std::fs::remove_file(path)?;
                    }
                } else {
                    std::fs::write(path, [])?;
                }
                Ok(args[0].clone())
            }
            "update:restart" => {
                ensure!(!self.removing(), "Basalt is being removed.");
                self.updates.request_restart()?;
                Ok(V::Null)
            }
            "remove:plan" => self.removal_plan().await,
            "remove:run" => self.removal_run(&args[0]).await,
            "remove:quit" => self.removal_quit(&args[0]).await,
            "keyring:retry" => {
                #[cfg(target_os = "linux")]
                vault::linux::retry();
                #[cfg(target_os = "macos")]
                vault::mac::retry();
                Ok(V::Null)
            }
            _ => bail!("Unknown desktop operation."),
        }
    }
    async fn subscribe(&self) {
        let mut delay = 500;
        while !self.removing() {
            let start = std::time::Instant::now();
            let id = self.current_id().await;
            let result = match self.ready(&id).await {
                Ok(c) => {
                    let result = self.answered(&id, c.stream(&self.out).await).await;
                    // A persistent tunnel can outlive its Manager. Negotiate again after a service restart.
                    let slot = self.connections.lock().await.get(&id).cloned();
                    if let Some(slot) = slot
                        && let Some(conn) = slot.lock().await.as_mut()
                        && Arc::ptr_eq(&conn.remote, &c)
                    {
                        conn.checked = Checked::No;
                    }
                    result
                }
                Err(e) => Err(e),
            };
            if let Err(e) = result {
                // A Manager update restarts the service: the sidebar says so, and the stream simply reconnects.
                let updating = self.upgrades.lock().unwrap().running(&id);
                let error = if updating { String::new() } else { message(&e) };
                if push(&self.out, "stream:status", json!({"state":"reconnecting","error":error})).await.is_err() {
                    return;
                }
                // a machine whose token is gone stays unreachable until it is paired again
                if Keychain::of(&e) == Keychain::Gone {
                    return;
                }
            }
            if start.elapsed() > Duration::from_secs(15) {
                delay = 500;
            }
            tokio::select! {
                _ = sleep(Duration::from_millis(delay)) => delay = (delay * 2).min(15000),
                _ = self.upgraded.notified() => delay = 500,
            }
        }
    }
    async fn reply(&self, id: &V, r: Result<V>) {
        let reply = match r {
            Ok(v) => json!({"ok":true,"value":v}),
            Err(e) => json!({"ok":false,"error":message(&e),"answered":e.is::<transport::Answered>()}),
        };
        let _ = self.out.send(json!({"id":id,"reply":reply})).await;
    }
    async fn dispatch(self: Arc<Self>, rx: async_channel::Receiver<V>) {
        let (check, checks) = async_channel::bounded(1);
        let mut watch = Some(checks);
        let mut stream: Option<JoinHandle<()>> = None;
        let mut agent = None;
        let mut active = HashMap::<i64, (V, JoinHandle<()>)>::new();
        let mut scoped = Vec::<JoinHandle<()>>::new();
        while let Ok(p) = rx.recv().await {
            let host = self.clone();
            let ch = text(&p["channel"]);
            let a = &p["args"];
            let id = &p["id"];
            active.retain(|_, (_, j)| !j.is_finished());
            scoped.retain(|j| !j.is_finished());
            match ch {
                "update:watch" => {
                    if let Some(requests) = watch.take() {
                        tokio::spawn(host.watch_updates(requests));
                    }
                }
                "update:check" => {
                    let _ = check.try_send(());
                }
                "agent:subscribe" => {
                    agent.get_or_insert_with(|| {
                        tokio::spawn(async move {
                            let mut pause = Duration::ZERO;
                            loop {
                                let start = std::time::Instant::now();
                                if let Err(e) = host.events().await {
                                    eprintln!("Agent event stream: {}", message(&e));
                                }
                                pause = next_pause(pause, start.elapsed());
                                sleep(pause).await;
                            }
                        })
                    });
                }
                "stream:subscribe" => {
                    // the stream ends for a machine that needs pairing again; the next connection starts a new one
                    if stream.as_ref().is_some_and(JoinHandle::is_finished) {
                        stream = None;
                    }
                    stream.get_or_insert_with(|| {
                        tokio::spawn(async move {
                            host.subscribe().await;
                        })
                    });
                }
                "remove:run" => {
                    // stop everything that talks to a Manager or the Agent; the removal reaches them itself
                    self.removing.store(true, std::sync::atomic::Ordering::SeqCst);
                    self.updates.cancel();
                    for t in stream.take().into_iter().chain(agent.take()) {
                        t.abort();
                        let _ = t.await;
                    }
                    for (_, (_, t)) in active.drain() {
                        t.abort();
                    }
                    for t in scoped.drain(..) {
                        t.abort();
                    }
                    tokio::spawn(async move {
                        let r = host.call(text(&p["channel"]), &p["args"]).await;
                        host.reply(&p["id"], r).await;
                    });
                    continue;
                }
                "machines:select" | "machines:remove" => {
                    if let Some(t) = stream.take() {
                        t.abort();
                        let _ = t.await;
                    }
                    for (_, (_, t)) in active.drain() {
                        t.abort();
                    }
                    for t in scoped.drain(..) {
                        t.abort();
                    }
                    self.reply(id, self.call(ch, a).await).await;
                    continue;
                }
                "manager:abort" => {
                    if let Some(k) = a[0].as_i64()
                        && let Some((pending, job)) = active.remove(&k)
                    {
                        job.abort();
                        if job.await.is_err() {
                            self.reply(&pending, Err(anyhow::anyhow!("Request cancelled."))).await;
                        }
                    }
                }
                _ => {
                    let key = match ch {
                        "manager:request" => a[3].as_i64(),
                        "benchmark:step" => a[2].as_i64(),
                        _ => None,
                    };
                    if key.is_some_and(|k| active.contains_key(&k)) {
                        self.reply(id, Err(anyhow::anyhow!("Duplicate request number."))).await;
                        continue;
                    }
                    let bound = matches!(ch, "manager:request" | "manager:startup" | "manager:stop-for-update")
                        || ch == "agent:request" && a[3] == true;
                    let pending = id.clone();
                    let job = tokio::spawn(async move {
                        let r = host.call(text(&p["channel"]), &p["args"]).await;
                        host.reply(&p["id"], r).await;
                    });
                    if let Some(k) = key {
                        active.insert(k, (pending, job));
                    } else if bound {
                        scoped.push(job);
                    }
                    continue;
                }
            }
            self.reply(id, Ok(V::Null)).await;
        }
        self.removing.store(true, std::sync::atomic::Ordering::SeqCst);
        self.stop_agent().await;
    }
}
pub struct Session {
    pub requests: async_channel::Sender<V>,
    pub events: async_channel::Receiver<V>,
    pub updates: Updates,
    host: Arc<Host>,
    handle: tokio::runtime::Handle,
    thread: Option<std::thread::JoinHandle<()>>,
    stopped: Arc<std::sync::atomic::AtomicBool>,
}
pub struct BrowserFrame {
    pub metadata: V,
    pub pixels: Option<image::RgbaImage>,
}

fn decode_frame(data: &[u8]) -> Result<BrowserFrame> {
    let split = data.iter().position(|b| *b == b'\n').context("Missing browser frame metadata")?;
    let metadata = serde_json::from_slice(&data[..split])?;
    let jpeg = &data[split + 1..];
    let pixels = if jpeg.is_empty() {
        None
    } else {
        let reader = image::ImageReader::with_format(std::io::Cursor::new(jpeg), image::ImageFormat::Jpeg);
        let (w, h) = reader.into_dimensions()?;
        ensure!(w <= 4096 && h <= 4096, "Invalid browser frame size");
        let mut pixels = image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg)?.into_rgba8();
        for p in pixels.pixels_mut() {
            p.0.swap(0, 2);
        }
        Some(pixels)
    };
    Ok(BrowserFrame { metadata, pixels })
}

impl Session {
    /// Bound the queue and decode off the UI thread. Dropping the panel ends the subscription.
    pub fn browser_frames(
        &self,
        chat: &str,
        id: &str,
        expanded: bool,
    ) -> async_channel::Receiver<Result<BrowserFrame>> {
        use crate::state::encode;
        let path = format!("/a/v1/chats/{}/browser/{}", encode(chat), encode(id));
        let host = self.host.clone();
        let (tx, rx) = async_channel::bounded(1);
        self.handle.spawn(async move {
            let mut since = 0;
            while !tx.is_closed() {
                let start = tokio::time::Instant::now();
                let result = async {
                    let response = host.agent("POST", &path, &json!({"action":"frame","since":since})).await?;
                    if !response.status().is_success() {
                        let error = response.json::<V>().await?;
                        bail!("{}", text(&error["error"]));
                    }
                    let data = response.bytes().await?;
                    tokio::task::spawn_blocking(move || decode_frame(&data)).await?
                }
                .await;
                let delay = match &result {
                    Ok(f) => {
                        since = f.metadata["sequence"].as_u64().unwrap_or(0);
                        if expanded { 17 } else { 33 }
                    }
                    Err(_) => {
                        since = 0;
                        250
                    }
                };
                if tx.send(result).await.is_err() {
                    break;
                }
                tokio::time::sleep_until(start + Duration::from_millis(delay)).await;
            }
        });
        rx
    }

    pub fn start(profile: PathBuf, vault: Box<dyn Vault>) -> Result<Self> {
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let (requests, rx) = async_channel::unbounded();
        let (out, events) = async_channel::bounded(256);
        let store = vault::Store::new(&profile, vault)?;
        let updates = Updates::default();
        let name = sysinfo::System::host_name()?;
        let host = Arc::new_cyclic(|this| Host {
            this: this.clone(),
            upgrades: Default::default(),
            upgraded: Default::default(),
            updates: updates.clone(),
            out,
            profile,
            name,
            agent: Mutex::default(),
            local: Mutex::default(),
            local_manager: Default::default(),
            store: Mutex::new(store),
            connections: Mutex::default(),
            removing: Default::default(),
        });
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(3).enable_all().build()?;
        let (handle, services) = (rt.handle().clone(), host.clone());
        let thread = std::thread::Builder::new().name("desktop-services".into()).spawn(move || {
            rt.block_on(host.dispatch(rx));
            rt.shutdown_timeout(Duration::from_secs(3));
        })?;
        Ok(Self {
            requests,
            events,
            updates,
            host: services,
            handle,
            thread: Some(thread),
            stopped: Default::default(),
        })
    }
}
/// Ends this computer's Manager and engine when the app quits.
#[derive(Clone)]
pub struct Quit {
    host: Arc<Host>,
    handle: tokio::runtime::Handle,
    stopped: Arc<std::sync::atomic::AtomicBool>,
}
impl Quit {
    /// Block until the Agent, the local Manager and its engine have exited, or the wait ran out. Once is enough:
    /// closing the last window drops the [`Session`], which has already done it, and ended the runtime.
    pub fn stop_local(&self) {
        if !self.stopped.swap(true, std::sync::atomic::Ordering::SeqCst) {
            self.handle.block_on(self.host.stop_local());
        }
    }
}
impl Session {
    pub fn quit(&self) -> Quit {
        Quit { host: self.host.clone(), handle: self.handle.clone(), stopped: self.stopped.clone() }
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        // The window closing drops the session before the app's quit handler runs, and the runtime ends with it.
        if !self.stopped.swap(true, std::sync::atomic::Ordering::SeqCst) {
            self.handle.block_on(self.host.stop_local());
        }
        self.requests.close();
        self.events.close();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn errors_read_as_sentences() {
        let e = anyhow::anyhow!("Connection refused").context("Could not connect.");
        assert_eq!(super::message(&e), "Could not connect. Connection refused");
        let e = anyhow::anyhow!("not found").context("Reading the file");
        assert_eq!(super::message(&e), "Reading the file: not found");
        assert_eq!(super::message(&anyhow::Error::new(super::Keychain::Gone)), super::PAIR_AGAIN);
    }

    #[test]
    fn an_agent_that_keeps_failing_is_started_less_often() {
        use std::time::Duration;
        let next = |last, ran| super::next_pause(Duration::from_millis(last), Duration::from_millis(ran)).as_millis();
        let mut pauses = vec![next(0, 20)];
        for _ in 0..5 {
            pauses.push(next(*pauses.last().unwrap() as u64, 20));
        }
        assert_eq!(pauses, [500, 1000, 2000, 4000, 5000, 5000]);
        assert_eq!(next(5000, 60_000), 500, "one that ran for a minute is started again soon");
    }
}

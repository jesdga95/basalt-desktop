//! Discord Rich Presence: what Basalt Desktop is doing, on the user's Discord profile.
//!
//! It speaks to the Discord app on this computer over its own IPC socket (`discord-ipc-N`): no bot, no token and no
//! network. Off until the user turns it on in Settings.
use crate::engine::{completed_rates, short};
use crate::state::{list, text};
use serde_json::{Value as V, json};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The Discord application the presence is shown under. Empty until the project registers one: `BASALT_DISCORD_CLIENT_ID`
/// fills it for a build of your own, with the art asset `basalt` uploaded in that application.
pub const CLIENT_ID: &str = "";
/// The Art Asset of that application that carries the Basalt mark.
pub const ASSET: &str = "basalt";
/// Discord takes about five `SET_ACTIVITY` frames in twenty seconds. Only the rate text changes faster than that.
const INTERVAL: Duration = Duration::from_secs(15);
/// Discord IPC requires non-empty text fields to be between 2 and 128 characters.
const MIN_CHARS: usize = 2;
const CHARS: usize = 128;
/// How long to wait before looking for the Discord socket again.
const RETRY: Duration = Duration::from_secs(5);
/// Reject absurd incoming IPC frame lengths.
const MAX_FRAME: usize = 1_048_576;
const OP_HANDSHAKE: u32 = 0;
const OP_FRAME: u32 = 1;
const OP_CLOSE: u32 = 2;
#[cfg(unix)]
const IO_TIMEOUT: Duration = Duration::from_secs(2);

/// One presence: the two lines Discord shows under the app's name, the image's tooltip, and the part of them that
/// decides when it goes out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Activity {
    /// The model, or how the engine is doing when no model is.
    pub details: String,
    /// What it is doing now, the rate included. Empty when the details say it all.
    pub state: String,
    /// The tooltip of the Basalt image: the card it runs on, when the machine has reported one.
    pub large_text: String,
    /// A frame goes out at once when this or `details` changes; a new rate or tooltip alone keeps Discord's pace.
    pub phase: &'static str,
}

/// What Discord should show for the app right now.
pub fn activity(model: &str, server: &V, frame: &V, hardware: &V) -> Activity {
    let busy = text(&frame["live"]["state"]);
    // Completed requests only: live ticks do not change the presence, so Discord updates once work finishes.
    let (writing, reading) = completed_rates(frame);
    let (phase, details, state) = match text(&server["state"]) {
        // Before the first stream frame there is nothing to say but that the app is open.
        "" => ("app", "Basalt Desktop".to_owned(), String::new()),
        "running" if matches!(busy, "starting" | "loading") || (model.is_empty() && frame.is_null()) => {
            ("loading", "Loading model".to_owned(), String::new())
        }
        "running" if model.is_empty() => ("unloaded", "No model loaded".to_owned(), String::new()),
        "running" if busy == "asleep" => ("sleeping", model.to_owned(), "Sleeping".to_owned()),
        "running" => ("ready", model.to_owned(), last(writing, reading)),
        "starting" => ("starting", "Starting engine".to_owned(), String::new()),
        "stopping" => ("stopping", "Stopping engine".to_owned(), String::new()),
        "failed" => ("failed", "Engine failed".to_owned(), String::new()),
        _ => ("stopped", "Engine stopped".to_owned(), String::new()),
    };
    Activity { details: fit(&details), state: fit(&state), large_text: fit(&tooltip(hardware)), phase }
}

/// The last reply's rate and the last long prompt's prefill, as the Engine page's tiles show them after a request
/// finishes.
fn last(writing: f64, reading: f64) -> String {
    match (writing >= 0.5, reading >= 0.5) {
        (true, true) => format!("{}t/s · prefill {}t/s", short(writing), short(reading)),
        (true, false) => format!("{}t/s", short(writing)),
        (false, true) => format!("prefill {}t/s", short(reading)),
        (false, false) => "Idle".to_owned(),
    }
}

/// The image's tooltip: the card the model runs on, when the machine has reported one.
fn tooltip(hardware: &V) -> String {
    let Some(gpu) = list(&hardware["gpus"]).first() else { return "Basalt Desktop".to_owned() };
    let name = text(&gpu["name"]);
    if name.is_empty() { "Basalt Desktop".to_owned() } else { name.to_owned() }
}

/// Discord IPC requires non-empty text fields to be between 2 and 128 characters.
fn fit(s: &str) -> String {
    if s.is_empty() {
        return String::new();
    }
    let count = s.chars().count();
    if count < MIN_CHARS {
        format!("{s} ")
    } else if count > CHARS {
        format!("{}...", s.chars().take(CHARS - 3).collect::<String>())
    } else {
        s.to_owned()
    }
}

/// Whether a Discord application is set, so there is anything to switch on at all.
pub fn available() -> bool {
    client_id().is_some()
}

fn client_id() -> Option<&'static str> {
    static ID: OnceLock<Option<String>> = OnceLock::new();
    ID.get_or_init(|| choose(std::env::var("BASALT_DISCORD_CLIENT_ID").ok().as_deref(), CLIENT_ID)).as_deref()
}

/// The environment wins so a checkout can show a presence under its own application without editing the source.
fn choose(env: Option<&str>, built: &str) -> Option<String> {
    [env, Some(built)].into_iter().flatten().map(str::trim).find(|s| !s.is_empty()).map(str::to_owned)
}

/// When the next frame goes out: `None` when Discord already shows what the app wants, zero when the change must
/// be there at once (another phase, another model, or a presence being cleared), otherwise how long the new rate
/// or tooltip has to wait for Discord's limit.
fn delay(wanted: Option<&Activity>, sent: Option<&Activity>, elapsed: Duration) -> Option<Duration> {
    match (wanted, sent) {
        (None, None) => None,
        (Some(w), Some(s)) if w == s => None,
        (Some(w), Some(s)) if w.phase == s.phase && w.details == s.details => Some(INTERVAL.saturating_sub(elapsed)),
        _ => Some(Duration::ZERO),
    }
}

/// What Discord shows, kept current by a thread of its own: the socket can block and the window must not wait.
pub struct Presence {
    shared: Arc<Shared>,
}

struct Shared {
    state: Mutex<SharedState>,
    changed: Condvar,
}

struct SharedState {
    wanted: Option<Activity>,
    /// The app dropped the presence: clear Discord, then stop.
    stop: bool,
}

impl Presence {
    pub fn start() -> Self {
        let shared =
            Arc::new(Shared { state: Mutex::new(SharedState { wanted: None, stop: false }), changed: Condvar::new() });
        // No application to show under: nothing is opened and nothing is retried.
        if available() {
            let worker = shared.clone();
            let _ = std::thread::Builder::new().name("discord-presence".into()).spawn(move || serve(worker));
        }
        Presence { shared }
    }

    /// Sets what Discord should show. Called on state changes; the thread keeps Discord's pace.
    pub fn show(&self, activity: Activity) {
        let mut state = self.shared.state.lock().unwrap();
        if state.wanted.as_ref() == Some(&activity) {
            return;
        }
        state.wanted = Some(activity);
        self.shared.changed.notify_one();
    }
}

impl Drop for Presence {
    fn drop(&mut self) {
        let mut state = self.shared.state.lock().unwrap();
        state.stop = true;
        state.wanted = None;
        self.shared.changed.notify_all();
    }
}

// Changes to the desired activity must not shorten the retry interval. Shutdown can interrupt it.
fn wait_retry(shared: &Shared, timeout: Duration) {
    let guard = shared.state.lock().unwrap();
    let _ = shared.changed.wait_timeout_while(guard, timeout, |state| !state.stop).unwrap();
}

fn serve(shared: Arc<Shared>) {
    let start = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or_default();
    let mut link: Option<Link> = None;
    let mut sent: Option<Activity> = None;
    let mut at = Instant::now();
    let mut turns = 0u64;
    loop {
        let (stop, wanted) = {
            let state = shared.state.lock().unwrap();
            (state.stop, state.wanted.clone())
        };
        if stop {
            if let Some(mut link) = link
                && let Ok(bytes) = encode(OP_FRAME, &set_activity(&mut turns, None, start))
            {
                let _ = link.0.write_all(&bytes);
                let _ = link.0.flush();
            }
            return;
        }
        if let Some(current) = link.as_mut()
            && !current.alive()
        {
            link = None;
            sent = None;
        }
        if link.is_none() {
            link = connect();
            if link.is_none() {
                wait_retry(&shared, RETRY);
                continue;
            }
            if shared.state.lock().unwrap().stop {
                continue;
            }
        }
        let due = delay(wanted.as_ref(), sent.as_ref(), at.elapsed());
        if let (Some(current), Some(wait)) = (link.as_mut(), due)
            && wait.is_zero()
        {
            if send(current, &mut turns, wanted.as_ref(), start) {
                sent = wanted;
                at = Instant::now();
            } else {
                link = None;
                sent = None;
                wait_retry(&shared, RETRY);
            }
            continue;
        }
        // Wait for a change of state, a due frame, or the next attempt at the socket.
        let timeout = match (&link, due) {
            (Some(_), Some(wait)) => wait.min(RETRY),
            _ => RETRY,
        };
        let guard = shared.state.lock().unwrap();
        if !guard.stop && guard.wanted == wanted {
            let _ = shared.changed.wait_timeout(guard, timeout);
        }
    }
}

/// A `SET_ACTIVITY` command for an activity, or the one that clears Discord's presence when there is none.
fn set_activity(turns: &mut u64, activity: Option<&Activity>, start: u64) -> V {
    *turns += 1;
    let body = match activity {
        Some(a) => {
            let mut assets = json!({"large_image": ASSET});
            if !a.large_text.is_empty() {
                assets["large_text"] = json!(a.large_text);
            }
            let mut body = json!({
                "details": a.details,
                "assets": assets,
                "timestamps": {"start": start},
            });
            if !a.state.is_empty() {
                body["state"] = json!(a.state);
            }
            body
        }
        None => V::Null,
    };
    json!({
        "cmd": "SET_ACTIVITY",
        "args": {"pid": std::process::id(), "activity": body},
        "nonce": format!("{}-{turns}", std::process::id()),
    })
}

/// An IPC frame: the opcode and the length as little-endian u32s, then the JSON.
fn encode(op: u32, payload: &V) -> std::io::Result<Vec<u8>> {
    let body = serde_json::to_vec(payload).map_err(std::io::Error::other)?;
    let mut out = Vec::with_capacity(8 + body.len());
    out.extend_from_slice(&op.to_le_bytes());
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&body);
    Ok(out)
}

fn frame_header(header: [u8; 8]) -> std::io::Result<(u32, usize)> {
    let op = u32::from_le_bytes(header[..4].try_into().unwrap());
    let len = u32::from_le_bytes(header[4..].try_into().unwrap()) as usize;
    if len > MAX_FRAME {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "Discord IPC frame too large"));
    }
    Ok((op, len))
}

fn read_frame(stream: &mut dyn Read) -> std::io::Result<(u32, V)> {
    let mut header = [0u8; 8];
    stream.read_exact(&mut header)?;
    let (op, len) = frame_header(header)?;
    let mut body = vec![0; len];
    stream.read_exact(&mut body)?;
    Ok((op, serde_json::from_slice(&body)?))
}

fn acknowledged(stream: &mut dyn Read, nonce: &V) -> bool {
    matches!(read_frame(stream), Ok((OP_FRAME, reply))
        if reply["cmd"] == "SET_ACTIVITY" && reply["evt"].is_null() && reply["nonce"] == *nonce)
}

/// Sends the IPC handshake and accepts the connection only on Discord’s READY event.
fn handshake(link: &mut Link, id: &str) -> bool {
    let Ok(hello) = encode(OP_HANDSHAKE, &json!({"v": 1, "client_id": id})) else { return false };
    if link.0.write_all(&hello).is_err() || link.0.flush().is_err() {
        return false;
    }
    matches!(read_frame(&mut link.0), Ok((OP_FRAME, reply)) if reply["cmd"] == "DISPATCH" && reply["evt"] == "READY")
}

/// Sends one `SET_ACTIVITY` command and reads Discord's reply frame on the same thread.
fn send(link: &mut Link, turns: &mut u64, activity: Option<&Activity>, start: u64) -> bool {
    let command = set_activity(turns, activity, start);
    let Ok(bytes) = encode(OP_FRAME, &command) else { return false };
    if link.0.write_all(&bytes).is_err() || link.0.flush().is_err() {
        return false;
    }
    acknowledged(&mut link.0, &command["nonce"])
}

/// The Discord socket of the first build that accepts the handshake (stable, PTB, Canary, from a package or not).
fn connect() -> Option<Link> {
    let id = client_id()?;
    for path in sockets() {
        let Ok(mut link) = Link::open(&path) else { continue };
        if handshake(&mut link, id) {
            return Some(link);
        }
    }
    None
}

/// Where Discord listens on this computer: one socket per build and installation kind, numbered from 0.
fn sockets() -> Vec<PathBuf> {
    #[cfg(unix)]
    {
        let mut bases: Vec<PathBuf> = Vec::new();
        for dir in ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"]
            .iter()
            .filter_map(std::env::var_os)
            .map(PathBuf::from)
            .chain(std::iter::once(PathBuf::from("/tmp")))
        {
            if !bases.contains(&dir) {
                bases.push(dir);
            }
        }
        let mut all = bases.clone();
        if cfg!(target_os = "linux") {
            // Flatpak and Snap keep Discord's sockets in a folder of their own.
            for base in &bases {
                for folder in [
                    "snap.discord",
                    "app/com.discordapp.Discord",
                    "app/com.discordapp.DiscordCanary",
                    "app/com.discordapp.DiscordPTB",
                ] {
                    all.push(base.join(folder));
                }
            }
        }
        all.into_iter().flat_map(|base| (0..10).map(move |n| base.join(format!("discord-ipc-{n}")))).collect()
    }
    #[cfg(windows)]
    {
        (0..10).map(|n| PathBuf::from(format!(r"\\.\pipe\discord-ipc-{n}"))).collect()
    }
}

#[cfg(unix)]
struct Link(std::os::unix::net::UnixStream);

#[cfg(unix)]
impl Link {
    fn open(path: &std::path::Path) -> std::io::Result<Self> {
        let stream = std::os::unix::net::UnixStream::connect(path)?;
        stream.set_read_timeout(Some(IO_TIMEOUT))?;
        stream.set_write_timeout(Some(IO_TIMEOUT))?;
        Ok(Self(stream))
    }

    /// Probes the socket without blocking and drains any unsolicited frames (closing on `OP_CLOSE` or EOF).
    fn alive(&mut self) -> bool {
        let mut first = [0u8; 1];
        loop {
            if self.0.set_nonblocking(true).is_err() {
                return false;
            }
            let probe = self.0.read(&mut first);
            if self.0.set_nonblocking(false).is_err() {
                return false;
            }
            match probe {
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return true,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Ok(1) => {
                    let mut header = [0u8; 8];
                    header[0] = first[0];
                    if self.0.read_exact(&mut header[1..]).is_err() {
                        return false;
                    }
                    let Ok((op, len)) = frame_header(header) else { return false };
                    let mut body = (&mut self.0).take(len as u64);
                    if op == OP_CLOSE || std::io::copy(&mut body, &mut std::io::sink()).ok() != Some(len as u64) {
                        return false;
                    }
                }
                _ => return false,
            }
        }
    }
}

#[cfg(windows)]
struct Link(std::fs::File);

#[cfg(windows)]
impl Link {
    fn open(path: &std::path::Path) -> std::io::Result<Self> {
        let pipe = std::fs::OpenOptions::new().read(true).write(true).open(path)?;
        Ok(Self(pipe))
    }

    fn alive(&mut self) -> bool {
        pipe_alive(&mut self.0)
    }
}

#[cfg(windows)]
fn pipe_alive(pipe: &mut (impl Read + std::os::windows::io::AsRawHandle)) -> bool {
    use std::ptr::null_mut;
    use windows_sys::Win32::System::Pipes::PeekNamedPipe;
    loop {
        let mut header = [0u8; 8];
        let mut copied = 0;
        let mut available = 0;
        // SAFETY: the pipe stays open and all output buffers are valid for the duration of the call.
        let ok = unsafe {
            PeekNamedPipe(pipe.as_raw_handle(), header.as_mut_ptr().cast(), 8, &mut copied, &mut available, null_mut())
        };
        if ok == 0 {
            return false;
        }
        if copied < 8 {
            return true;
        }
        let Ok((op, len)) = frame_header(header) else { return false };
        if op == OP_CLOSE {
            return false;
        }
        // Only this worker reads the pipe. Drain complete events without blocking on partial frames.
        if (available as usize) < 8 + len {
            return true;
        }
        if read_frame(pipe).is_err() {
            return false;
        }
    }
}

impl crate::state::State {
    /// Turns the Discord presence on or off. The choice stays in the desktop's data folder, like the update switch.
    pub fn toggle_presence(&mut self) {
        let enable = !self.discord_presence;
        self.call("discord:presence", json!([enable]), move |s, _| s.discord_presence = enable);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_presence_follows_the_engine_and_its_completed_rates() {
        let running = json!({"state":"running"});
        let card = json!({"gpus":[{"name":"RTX 4090","temp_c":61.4}]});
        let a = activity("qwen3-32b", &json!({"state":"stopped"}), &V::Null, &card);
        assert_eq!((a.phase, a.details.as_str(), a.state.as_str()), ("stopped", "Engine stopped", ""));
        assert_eq!(a.large_text, "RTX 4090");
        let a = activity("qwen3-32b", &json!({"state":"stopping"}), &V::Null, &V::Null);
        assert_eq!((a.phase, a.details.as_str(), a.state.as_str()), ("stopping", "Stopping engine", ""));
        let a = activity("", &running, &json!({"live":{"state":"loading"}}), &V::Null);
        assert_eq!((a.phase, a.details.as_str(), a.state.as_str()), ("loading", "Loading model", ""));
        assert_eq!(a.large_text, "Basalt Desktop");
        let a = activity("", &running, &V::Null, &V::Null);
        assert_eq!((a.phase, a.details.as_str()), ("loading", "Loading model"));
        let a = activity("", &running, &json!({"live":{"state":"idle"}}), &V::Null);
        assert_eq!((a.phase, a.details.as_str(), a.state.as_str()), ("unloaded", "No model loaded", ""));
        let a = activity("qwen3-32b", &running, &json!({"live":{"state":"asleep"}}), &V::Null);
        assert_eq!((a.phase, a.details.as_str(), a.state.as_str()), ("sleeping", "qwen3-32b", "Sleeping"));
        let a = activity("qwen3-32b", &running, &json!({"live":{"state":"idle"}}), &V::Null);
        assert_eq!((a.phase, a.details.as_str(), a.state.as_str()), ("ready", "qwen3-32b", "Idle"));
        // Live reading and generating ticks do not update the presence before the request finishes.
        let reading =
            activity("qwen3-32b", &running, &json!({"live":{"state":"reading","prefill_tok_s_mean":1280.}}), &V::Null);
        assert_eq!((reading.phase, reading.state.as_str()), ("ready", "Idle"));
        let writing = activity("qwen3-32b", &running, &json!({"live":{"state":"generating","tok_s":42.4}}), &V::Null);
        assert_eq!((writing.phase, writing.details.as_str(), writing.state.as_str()), ("ready", "qwen3-32b", "Idle"));
        // Once a request completes, its rates replace the previous ones even if another request is active.
        let quiet =
            json!({"live":{"state":"idle"},"requests":[{"decode_tok_s":390.,"prompt_tokens":1661,"prompt_ms":500}]});
        let a = activity("qwen3-32b", &running, &quiet, &V::Null);
        assert_eq!((a.phase, a.state.as_str()), ("ready", "390t/s · prefill 3.32Kt/s"));
        let mid_next = json!({
            "live": {"state": "generating", "tok_s": 99.},
            "requests": [{"decode_tok_s": 390., "prompt_tokens": 1661, "prompt_ms": 500}]
        });
        assert_eq!(activity("qwen3-32b", &running, &mid_next, &V::Null), a);
        let only_prompt = json!({"live":{"state":"idle"},"requests":[{"prompt_tokens":1024,"prompt_ms":500}]});
        let a = activity("qwen3-32b", &running, &only_prompt, &V::Null);
        assert_eq!(a.state, "prefill 2.05Kt/s");
        let a = activity("qwen3-32b", &json!({}), &V::Null, &V::Null);
        assert_eq!((a.phase, a.details.as_str()), ("app", "Basalt Desktop"));
    }

    #[test]
    fn discord_fields_stay_within_2_to_128_characters() {
        let long = "m".repeat(200);
        assert_eq!(fit(&long).chars().count(), 128);
        assert!(fit(&long).ends_with("..."));
        assert_eq!(fit("short"), "short");
        assert_eq!(fit("m"), "m ");
        assert_eq!(fit(""), "");
    }

    #[test]
    fn only_a_new_phase_or_model_skips_the_rate_limit() {
        let idle = Activity { details: "m".into(), state: "Idle".into(), large_text: "RTX".into(), phase: "ready" };
        let with_rate = |rate: &str, tip: &str| Activity {
            details: "m".into(),
            state: rate.into(),
            large_text: tip.into(),
            phase: "ready",
        };
        let stopped = Activity {
            details: "Engine stopped".into(),
            state: String::new(),
            large_text: "RTX".into(),
            phase: "stopped",
        };
        assert_eq!(delay(None, None, Duration::ZERO), None);
        assert_eq!(delay(Some(&idle), Some(&idle), Duration::from_secs(60)), None);
        assert_eq!(delay(Some(&idle), None, Duration::from_secs(60)), Some(Duration::ZERO));
        assert_eq!(delay(None, Some(&idle), Duration::from_secs(60)), Some(Duration::ZERO));
        assert_eq!(delay(Some(&stopped), Some(&idle), Duration::from_secs(1)), Some(Duration::ZERO));
        assert_eq!(
            delay(Some(&with_rate("42t/s", "RTX")), Some(&idle), Duration::from_secs(4)),
            Some(Duration::from_secs(11))
        );
        assert_eq!(
            delay(Some(&with_rate("Idle", "GPU 2")), Some(&idle), Duration::from_secs(4)),
            Some(Duration::from_secs(11))
        );
        assert_eq!(delay(Some(&with_rate("42t/s", "RTX")), Some(&idle), Duration::from_secs(20)), Some(Duration::ZERO));
    }

    #[test]
    fn the_frames_carry_the_protocol_discord_reads() {
        let mut turns = 0;
        let ready = Activity {
            details: "qwen3-32b".into(),
            state: "390t/s · prefill 3.32Kt/s".into(),
            large_text: "RTX 4090".into(),
            phase: "ready",
        };
        let bytes = encode(OP_FRAME, &set_activity(&mut turns, Some(&ready), 1700000000)).unwrap();
        assert_eq!(&bytes[..4], &[1, 0, 0, 0]);
        let len = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
        assert_eq!(len as usize, bytes.len() - 8);
        let body: V = serde_json::from_slice(&bytes[8..]).unwrap();
        assert_eq!(body["cmd"], "SET_ACTIVITY");
        assert_eq!(body["args"]["pid"], std::process::id());
        assert_eq!(body["args"]["activity"]["details"], "qwen3-32b");
        assert_eq!(body["args"]["activity"]["state"], "390t/s · prefill 3.32Kt/s");
        assert_eq!(body["args"]["activity"]["assets"]["large_image"], ASSET);
        assert_eq!(body["args"]["activity"]["assets"]["large_text"], "RTX 4090");
        assert_eq!(body["args"]["activity"]["timestamps"]["start"], 1700000000);
        let quiet = Activity {
            details: "Engine stopped".into(),
            state: String::new(),
            large_text: String::new(),
            phase: "stopped",
        };
        let body = set_activity(&mut turns, Some(&quiet), 1700000000);
        // Empty optional fields are left out rather than drawn blank or rejected by Discord.
        assert!(body["args"]["activity"].get("state").is_none());
        assert!(body["args"]["activity"]["assets"].get("large_text").is_none());
        let cleared = set_activity(&mut turns, None, 0);
        assert!(cleared["args"]["activity"].is_null());
        assert_ne!(body["nonce"], cleared["nonce"]);
    }

    #[test]
    fn the_environment_names_an_application_when_the_build_names_none() {
        assert_eq!(choose(None, ""), None);
        assert_eq!(choose(Some("  "), ""), None);
        assert_eq!(choose(Some(" 123456789012345678 "), ""), Some("123456789012345678".into()));
        assert_eq!(choose(None, "42"), Some("42".into()));
        assert_eq!(choose(Some(""), "42"), Some("42".into()));
        assert_eq!(choose(Some("7"), "42"), Some("7".into()));
    }

    #[test]
    fn only_a_matching_success_acknowledges_activity() {
        for (reply, accepted) in [
            (json!({"cmd":"SET_ACTIVITY","nonce":"1","evt":null}), true),
            (json!({"cmd":"SET_ACTIVITY","nonce":"1","evt":"ERROR"}), false),
            (json!({"cmd":"SET_ACTIVITY","nonce":"2"}), false),
            (json!({"cmd":"DISPATCH","nonce":"1"}), false),
        ] {
            let frame = encode(OP_FRAME, &reply).unwrap();
            assert_eq!(acknowledged(&mut frame.as_slice(), &json!("1")), accepted);
        }
    }

    #[test]
    fn retry_waits_even_with_pending_activity_and_stops_on_shutdown() {
        let shared = Shared {
            state: Mutex::new(SharedState { wanted: Some(activity("", &V::Null, &V::Null, &V::Null)), stop: false }),
            changed: Condvar::new(),
        };
        let timeout = Duration::from_millis(20);
        let start = Instant::now();
        wait_retry(&shared, timeout);
        assert!(start.elapsed() >= timeout);
        shared.state.lock().unwrap().stop = true;
        wait_retry(&shared, RETRY);
        assert!(start.elapsed() < RETRY);
    }

    #[cfg(windows)]
    #[test]
    fn idle_pipe_detects_disconnect_and_close() {
        let (mut reader, mut writer) = std::io::pipe().unwrap();
        assert!(pipe_alive(&mut reader));
        writer.write_all(&encode(OP_FRAME, &json!({})).unwrap()).unwrap();
        assert!(pipe_alive(&mut reader));
        drop(writer);
        assert!(!pipe_alive(&mut reader));
        let (mut reader, mut writer) = std::io::pipe().unwrap();
        writer.write_all(&encode(OP_CLOSE, &json!({})).unwrap()).unwrap();
        assert!(!pipe_alive(&mut reader));
    }

    #[cfg(unix)]
    #[test]
    fn the_sockets_are_the_discord_ones() {
        let paths = sockets();
        assert!(paths.iter().any(|p| p.ends_with("discord-ipc-0")));
        assert!(paths.iter().all(|p| p.to_string_lossy().contains("discord-ipc-")));
    }

    #[cfg(unix)]
    #[test]
    fn handshake_send_and_alive_follow_the_ipc_socket() {
        use std::os::unix::net::UnixStream;

        let make_pair = || {
            let (client, peer) = UnixStream::pair().unwrap();
            client.set_read_timeout(Some(IO_TIMEOUT)).unwrap();
            client.set_write_timeout(Some(IO_TIMEOUT)).unwrap();
            peer.set_read_timeout(Some(IO_TIMEOUT)).unwrap();
            (Link(client), peer)
        };

        // Accepted handshake followed by SET_ACTIVITY round-trip, alive probe, and peer disconnect.
        let (mut link, mut peer) = make_pair();
        let server = std::thread::spawn(move || {
            assert_eq!(read_frame(&mut peer).unwrap().0, OP_HANDSHAKE);
            peer.write_all(&encode(OP_FRAME, &json!({"cmd":"DISPATCH","evt":"READY"})).unwrap()).unwrap();
            let (op, command) = read_frame(&mut peer).unwrap();
            assert_eq!(op, OP_FRAME);
            peer.write_all(&encode(OP_FRAME, &json!({"cmd":"SET_ACTIVITY","nonce":command["nonce"]})).unwrap())
                .unwrap();
            peer
        });
        assert!(handshake(&mut link, "123456789012345678"));
        let mut turns = 0;
        let sample = Activity {
            details: "Basalt Desktop".into(),
            state: String::new(),
            large_text: "RTX 4090".into(),
            phase: "app",
        };
        assert!(send(&mut link, &mut turns, Some(&sample), 1700000000));
        let peer = server.join().unwrap();
        assert!(link.alive());
        drop(peer);
        assert!(!link.alive());

        // Rejected handshake (OP_CLOSE).
        let (mut link, mut peer) = make_pair();
        let server = std::thread::spawn(move || {
            assert_eq!(read_frame(&mut peer).unwrap().0, OP_HANDSHAKE);
            peer.write_all(&encode(OP_CLOSE, &json!({"code":4000,"message":"Invalid Client ID"})).unwrap()).unwrap();
        });
        assert!(!handshake(&mut link, "bad"));
        server.join().unwrap();

        // Unsolicited OP_CLOSE caught by alive().
        let (mut link, mut peer) = make_pair();
        peer.write_all(&encode(OP_CLOSE, &json!({"code":1000,"message":"closing"})).unwrap()).unwrap();
        assert!(!link.alive());
    }

    #[test]
    fn the_switch_keeps_the_host_answer() {
        let mut s = crate::state::State::default();
        s.toggle_presence();
        let sent = std::mem::take(&mut s.outbox);
        assert_eq!(sent[0]["channel"], "discord:presence");
        assert_eq!(sent[0]["args"], json!([true]));
        s.receive(json!({"id":sent[0]["id"],"reply":{"ok":false,"error":"no access"}}));
        assert!(!s.discord_presence);
        assert_eq!(s.error, "no access");
        s.toggle_presence();
        let sent = std::mem::take(&mut s.outbox);
        s.receive(json!({"id":sent[0]["id"],"reply":{"ok":true,"value":true}}));
        assert!(s.discord_presence);
        s.toggle_presence();
        assert_eq!(s.outbox[0]["args"], json!([false]));
    }
}

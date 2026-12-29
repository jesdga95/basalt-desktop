//! What a failed request says about sending it again. An engine that died in the middle of a reply is started again by
//! its server at the next request, and one that is still starting or has a full queue answers a little later: the reply
//! waits and is asked for again, with limits. Nothing runs twice by that, since tools run only after a whole reply.
use std::time::Duration;

use serde_json::Value;

use crate::model::{error_text, request, stream_error, CUT_OFF};
use crate::runloop::Ctx;

/// One second; short in tests.
const SECOND: Duration = Duration::from_millis(if cfg!(test) { 5 } else { 1000 });
/// How often one reply is asked for again after a failure, with waits of 1, 2, 4, 8 and 16 s before each.
const TRIES: u32 = 5;
/// How often of those when the same request may well end the same way: an engine that died loads its model again each
/// time, and a model that said nothing may have nothing to say.
const SAME: u32 = 2;
/// The longest a reply waits, in seconds, for an engine that is starting or busy.
const PATIENCE: u32 = 600;
/// An engine that is stopped may be on its way to a restart; after this many seconds it is not.
const RESTARTING: u32 = 5;

/// How a request ended without a whole reply.
#[derive(Debug, PartialEq)]
pub enum Fail {
    /// The user pressed stop.
    Aborted,
    /// The user sent a message that goes out now: what is written so far stands.
    Cut,
    /// The conversation is longer than the context: the engine's count of it and the context (0 when it did not say).
    TooLong {
        said: String,
        prompt: u64,
        context: u64,
    },
    /// The same request may go through a little later.
    Again(Again),
    Error(String),
}

#[derive(Debug, PartialEq)]
pub struct Again {
    pub why: Why,
    /// What the user reads when it is not tried again.
    pub said: String,
    /// How long the server asked to wait.
    pub after: Option<Duration>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Why {
    Died,
    CutOff,
    Empty,
    /// Off, as the Manager says: a restart may be under way.
    Off,
    Starting,
    Busy,
    Away,
}

impl Why {
    fn text(self) -> &'static str {
        match self {
            Why::Died => "The engine stopped",
            Why::CutOff => "The connection to the engine closed",
            Why::Empty => "The model sent an empty reply",
            Why::Off => "The engine is not running",
            Why::Starting => "The engine is starting",
            Why::Busy => "The engine is busy",
            Why::Away => "The engine cannot be reached",
        }
    }

    /// The engine is coming or has others to answer first: that is no failed try.
    pub fn waits(self) -> bool {
        matches!(self, Why::Off | Why::Starting | Why::Busy)
    }

    /// What the reply shows while it waits.
    fn waiting(self) -> String {
        let then = if self.waits() { "The reply waits for it." } else { "Trying again." };
        format!("{}. {then}", self.text())
    }

    /// What stays on a reply whose first text was replaced.
    pub fn written_again(self) -> String {
        format!("{} during this reply, so it was written again.", self.text())
    }
}

fn again(why: Why, said: String) -> Fail {
    Fail::Again(Again { why, said, after: None })
}

/// The engine's words for a conversation that does not fit: its count of the prompt and its context.
fn too_long(message: &str) -> Option<(u64, u64)> {
    let numbers = message.strip_prefix("request exceeds the context window")?;
    let after = |key: &str| -> u64 {
        let digits = numbers.split_once(key).map_or("", |(_, r)| r);
        digits.chars().take_while(char::is_ascii_digit).collect::<String>().parse().unwrap_or(0)
    };
    Some((after("prompt ("), after("context (")))
}

/// How the engine's server ends its message about an engine that died.
const DIED: &str = "; the next request restarts it";

/// An error with the engine's `message`, which the user reads as `said`.
fn of_message(message: &str, said: String) -> Fail {
    if let Some((prompt, context)) = too_long(message) {
        return Fail::TooLong { said, prompt, context };
    }
    if message.contains(DIED) {
        return again(Why::Died, said.replace(DIED, ""));
    }
    if message.contains("engine is starting") {
        return again(Why::Starting, said);
    }
    Fail::Error(said)
}

/// An error frame in a stream that has begun; `begun` when some of the reply came before it.
pub fn of_frame(error: &Value, begun: bool) -> Fail {
    of_message(error["message"].as_str().or(error.as_str()).unwrap_or(""), stream_error(error, begun))
}

/// An answer with an error status, its `retry-after` header and its body.
pub fn of_status(status: u16, retry_after: Option<&str>, body: &str) -> Fail {
    let v: Value = serde_json::from_str(body).unwrap_or_default();
    let message = v["error"]["message"].as_str().or(v["error"].as_str()).unwrap_or("");
    let after = retry_after.and_then(|s| s.trim().parse().ok()).map(|s: u32| SECOND * s.min(60));
    match of_message(message, error_text(status, body)) {
        // the server says when: its queue is full, or it is still checking its models
        Fail::Error(said) if after.is_some() => {
            let why = if message.contains("starting") { Why::Starting } else { Why::Busy };
            Fail::Again(Again { why, said, after })
        }
        // the Manager has no running engine to pass the request to, or could not reach it
        Fail::Error(said) if message.starts_with("the engine is not running") => again(Why::Off, said),
        Fail::Error(said) if matches!(status, 502 | 504) => again(Why::Away, said),
        f => f,
    }
}

/// A request that got no answer.
pub fn of_send(e: &reqwest::Error) -> Fail {
    let mut cause: &dyn std::error::Error = e;
    while let Some(c) = cause.source() {
        cause = c;
    }
    let cause = cause.to_string();
    // a certificate that is not the paired one is refused for good reason
    if cause.contains("certificate") {
        return Fail::Error(cause);
    }
    again(Why::Away, format!("The engine cannot be reached ({cause}). Check that its machine is on and connected."))
}

/// A connection that closed before the end of the reply.
pub fn cut_off() -> Fail {
    again(Why::CutOff, CUT_OFF.into())
}

/// A reply that ended well and holds nothing.
pub fn empty() -> Fail {
    again(Why::Empty, "The model sent an empty reply. Send a message to go on.".into())
}

/// The tries of one reply.
#[derive(Default)]
pub struct Tries {
    failed: u32,
    same: u32,
    /// Seconds spent on an engine that is starting or busy.
    waited: u32,
}

impl Tries {
    /// Wait until the request may go out again. `say` gets the line the reply shows meanwhile. The failure when it is
    /// over: too many tries, an engine nobody starts, or the user pressed stop.
    pub async fn wait(&mut self, ctx: &Ctx, a: Again, say: impl Fn(String)) -> Result<(), Fail> {
        self.failed += u32::from(!a.why.waits());
        self.same += u32::from(matches!(a.why, Why::Died | Why::Empty));
        if self.failed > TRIES || self.same > SAME || self.waited > PATIENCE {
            let tried = if self.failed > 1 { format!(" Tried {} times.", self.failed) } else { String::new() };
            return Err(Fail::Error(a.said + &tried));
        }
        say(a.why.waiting());
        let first = match a.why {
            Why::Off => 1,
            w if w.waits() => 2,
            _ => 1 << (self.failed - 1),
        };
        self.sleep(ctx, a.after.unwrap_or(SECOND * first), a.why.waits()).await?;
        if ctx.model.ep.api.is_some() {
            return Ok(());
        }
        let mut stopped = 0;
        while self.waited <= PATIENCE {
            let engine = self.engine(ctx).await?;
            match engine["state"].as_str() {
                Some("starting" | "stopping") => say(Why::Starting.waiting()),
                Some("stopped") if stopped < RESTARTING => stopped += 1,
                Some(state @ ("stopped" | "failed")) => {
                    let why = engine["error"].as_str().filter(|_| state == "failed");
                    let why = why.map(|e| format!(": {}", e.trim_end_matches('.'))).unwrap_or_default();
                    return Err(Fail::Error(format!("The engine is not running{why}. Start it on the Engine page.")));
                }
                // it runs, or nobody says: the request finds out
                _ => return Ok(()),
            }
            self.sleep(ctx, SECOND, true).await?;
        }
        let late = "The engine did not start in time. Its log is on the Engine page.";
        Err(Fail::Error(if a.why == Why::Busy { a.said } else { late.into() }))
    }

    async fn sleep(&mut self, ctx: &Ctx, time: Duration, waits: bool) -> Result<(), Fail> {
        if waits {
            self.waited += (time.as_millis() / SECOND.as_millis()).max(1) as u32;
        }
        tokio::select! {
            _ = ctx.cancel.cancelled() => Err(Fail::Aborted),
            _ = tokio::time::sleep(time) => Ok(()),
        }
    }

    /// What the machine's Manager says about its engine; null when it does not answer.
    async fn engine(&self, ctx: &Ctx) -> Result<Value, Fail> {
        let ask = request(&ctx.app.clients, &ctx.model.ep, reqwest::Method::GET, "/m/v1/server", None);
        tokio::select! {
            _ = ctx.cancel.cancelled() => Err(Fail::Aborted),
            r = tokio::time::timeout(Duration::from_secs(5), ask) => Ok(r.ok().and_then(Result::ok).unwrap_or_default()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A machine whose Manager says these states of its engine, one after the other, the last one for good.
    async fn machine(states: Vec<Value>) -> (std::sync::Arc<Ctx>, tempfile::TempDir) {
        let left = std::sync::Arc::new(std::sync::Mutex::new(states));
        let said = move || {
            let mut left = left.lock().unwrap();
            let next = if left.len() > 1 { left.remove(0) } else { left[0].clone() };
            async move { axum::Json(next) }
        };
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let app = axum::Router::new().route("/m/v1/server", axum::routing::get(said));
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        let data = tempfile::tempdir().unwrap();
        let paths = crate::paths::Paths::new(data.path().to_path_buf(), None);
        let app = crate::app::App::new(paths, "box".into(), "t".into()).unwrap();
        let ep =
            crate::model::Endpoint { host: "127.0.0.1".into(), port, api: None, fingerprint: None, token: "t".into() };
        let model = crate::runloop::Model { ep, name: "m".into(), think: None, max_context: 0, tz_min: 0 };
        (Ctx::new(app, model, Default::default()), data)
    }

    fn state(s: &str) -> Value {
        json!({"state": s, "error": if s == "failed" { json!("the engine exited (1): see the log") } else { Value::Null }})
    }

    fn failure(why: Why) -> Again {
        Again { why, said: "It failed.".into(), after: None }
    }

    #[tokio::test]
    async fn an_engine_on_its_way_is_waited_for_and_one_that_is_off_is_not() {
        // a restart: it goes down, is off for a moment, and comes up
        let states = ["stopping", "stopped", "stopped", "starting", "starting", "running"].map(state).to_vec();
        let (ctx, _data) = machine(states).await;
        let said = std::sync::Mutex::new(Vec::new());
        let r = Tries::default().wait(&ctx, failure(Why::CutOff), |l| said.lock().unwrap().push(l)).await;
        assert_eq!(r, Ok(()));
        let said = said.into_inner().unwrap();
        assert_eq!(said[0], "The connection to the engine closed. Trying again.");
        assert_eq!(said.last().unwrap(), "The engine is starting. The reply waits for it.");
        for (s, reason) in [
            ("stopped", "The engine is not running. Start it on the Engine page."),
            ("failed", "The engine is not running: the engine exited (1): see the log. Start it on the Engine page."),
        ] {
            let (ctx, _data) = machine(vec![state(s)]).await;
            let r = Tries::default().wait(&ctx, failure(Why::Off), |_| {}).await;
            assert_eq!(r, Err(Fail::Error(reason.into())));
        }
    }

    #[tokio::test]
    async fn the_tries_end_and_waiting_for_a_busy_engine_takes_none() {
        let (ctx, _data) = machine(vec![state("running")]).await;
        let count = |why: Why| {
            let ctx = ctx.clone();
            async move {
                let (mut tries, mut n) = (Tries::default(), 0);
                loop {
                    match tries.wait(&ctx, failure(why), |_| {}).await {
                        Ok(()) => n += 1,
                        Err(f) => return (n, f),
                    }
                }
            }
        };
        assert_eq!(count(Why::Died).await, (2, Fail::Error("It failed. Tried 3 times.".into())));
        assert_eq!(count(Why::Away).await, (5, Fail::Error("It failed. Tried 6 times.".into())));
        let (n, f) = count(Why::Busy).await;
        assert!(n >= 200, "{n}: ten minutes of two seconds each");
        assert_eq!(f, Fail::Error("It failed.".into()));
        // a Manager that is gone, or too old to say: the request finds out
        let (ctx, _data) = machine(vec![json!({})]).await;
        assert_eq!(Tries::default().wait(&ctx, failure(Why::Away), |_| {}).await, Ok(()));
    }

    fn why(f: Fail) -> Option<Why> {
        match f {
            Fail::Again(a) => Some(a.why),
            _ => None,
        }
    }

    #[test]
    fn only_failures_that_pass_are_tried_again() {
        let engine = |m: &str| json!({"error": {"type": "server_error", "message": m}}).to_string();
        let died = "the engine stopped (exit code -9); the next request restarts it";
        assert_eq!(why(of_status(503, None, &engine(died))), Some(Why::Died));
        assert_eq!(why(of_frame(&json!({"message": died}), true)), Some(Why::Died));
        let starting = "the engine is starting (a minute or two); try again shortly";
        assert_eq!(why(of_status(503, None, &engine(starting))), Some(Why::Starting));
        assert_eq!(why(of_status(429, Some("5"), &engine("the queue is full"))), Some(Why::Busy));
        assert_eq!(why(of_status(502, None, r#"{"error":"connection refused"}"#)), Some(Why::Away));
        let off = r#"{"error":"the engine is not running: start it from the Engine page"}"#;
        assert_eq!(why(of_status(503, None, off)), Some(Why::Off));
        // these say something about the request or need the user
        for (status, m) in [
            (400, "messages must be a list"),
            (404, "model not found"),
            (503, "the GPU is in use by another program: 900 MiB of VRAM free, the model needs 20000"),
            (500, "CUDA error"),
        ] {
            assert_eq!(of_status(status, None, &engine(m)), Fail::Error(m.into()));
        }
    }

    #[test]
    fn a_conversation_that_is_too_long_brings_the_engines_numbers() {
        let m = "request exceeds the context window: prompt (9211 tokens) leaves no room to answer in the context \
                 (8192); requests are never truncated";
        for f in [
            of_status(400, None, &json!({"error": {"message": m}}).to_string()),
            // found after the keep-alives had started the stream
            of_frame(&json!({"message": m}), false),
        ] {
            let Fail::TooLong { said, prompt, context } = f else { panic!("{f:?}") };
            assert_eq!((prompt, context), (9211, 8192));
            assert!(said.starts_with("The model's context (8,192 tokens) is too small"), "{said}");
        }
        let pool = "request exceeds the context window: the KV pool has no room; requests are never truncated";
        assert!(matches!(of_frame(&json!({"message": pool}), false), Fail::TooLong { prompt: 0, context: 0, .. }));
    }
}

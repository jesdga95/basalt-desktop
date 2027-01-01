//! The tool loop every agent shares: rounds of calls and results until the model answers. The workspace agent, its
//! subagents and Salty run through it. What a round sends is in `sent`, the request and its reply in `stream`.
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde_json::{json, Value};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use crate::agents::Agent;
use crate::app::App;
use crate::compact::{used_tokens, Head};
use crate::model::Endpoint;
use crate::repeat::Repeats;
use crate::retry::Fail;
use crate::room::Room;
use crate::sent::outgoing;
use crate::settings::Settings;
use crate::stream::stream;
use crate::turns::Turns;

/// The model a conversation talks to and how: resolved by the app for each question.
#[derive(Clone)]
pub struct Model {
    /// The machine whose engine answers, and whose state and docs Salty reads.
    pub ep: Endpoint,
    pub name: String,
    /// How long the model thinks: off, on, or one of the engine's tiers; None (no pick yet, and Salty) leaves the
    /// template's default.
    pub think: Option<Think>,
    pub max_context: u64,
    /// Images are sent to it. Not when it is known to read none.
    pub images: bool,
    /// Minutes the user's clock is behind UTC, for the time Salty tells.
    pub tz_min: i32,
}

/// What the assistant may do without asking. The user can change it while a reply runs, so it is read where it counts
/// (`Ctx::mode`), and nothing the model reads at the start of the chat depends on it.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Edits and commands wait for the user.
    #[default]
    Ask,
    /// Edits and commands run.
    Auto,
    /// Files stay as they are, and every command asks.
    Plan,
}

impl Mode {
    /// The mode a chat file names; None for none, or for one this version does not know.
    pub fn of(v: &Value) -> Option<Mode> {
        serde_json::from_value(v.clone()).ok()
    }
}

/// A thinking level the user picked, as the app sends it: `"off"`, `"on"` (a model with no tiers) or
/// `{"effort": "xhigh"}`, one of the tiers the engine reports for the model.
#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Think {
    Off,
    On,
    Effort(String),
}

pub struct Decision {
    pub yes: bool,
    /// Allow always: commands that start with this prefix run without asking in this folder from now on.
    pub prefix: Option<String>,
    /// Why the user denied it, for the model; may be empty.
    pub reason: String,
}

impl Decision {
    pub fn no() -> Self {
        Decision { yes: false, prefix: None, reason: String::new() }
    }

    /// The answer to an edit that still waits when the chat goes to plan mode.
    pub fn planning() -> Self {
        let reason = "the chat is in plan mode now. Put the change in the plan".to_string();
        Decision { reason, ..Self::no() }
    }
}

/// An action that waits for the user's decision.
pub struct Held {
    pub edit: bool,
    pub tx: oneshot::Sender<Decision>,
}

/// What a running question can ask of the world around it, and how it is stopped.
pub struct Ctx {
    pub app: Arc<App>,
    pub model: Model,
    /// How the agent works, as set in the app when the question was asked.
    pub settings: Settings,
    mode: Mutex<Mode>,
    pub cancel: CancellationToken,
    pub browser: tokio::sync::Mutex<crate::browser::Session>,
    pub resumed: tokio::sync::Notify,
    pub waiting: Mutex<std::collections::HashMap<String, Held>>,
    /// When the question that is being answered was asked.
    asked: Mutex<Instant>,
    /// Ends the reply being written, for a message that goes out now. None while a tool runs.
    cut: Mutex<Option<CancellationToken>>,
    /// The engine request streaming now, by the `x-client-request-id` it was sent with: what Answer now names.
    pub request: Mutex<Option<String>>,
}

impl Ctx {
    pub fn new(app: Arc<App>, model: Model, settings: Settings) -> Arc<Self> {
        Arc::new(Ctx {
            app,
            model,
            settings,
            mode: Default::default(),
            cancel: CancellationToken::new(),
            browser: Default::default(),
            resumed: Default::default(),
            waiting: Default::default(),
            asked: Mutex::new(Instant::now()),
            cut: Default::default(),
            request: Default::default(),
        })
    }

    pub async fn wait_for_browser(&self) {
        loop {
            let resumed = self.resumed.notified();
            if !self.browser.lock().await.manual {
                break;
            }
            tokio::select! {
                _ = resumed => {},
                _ = self.cancel.cancelled() => break,
            }
        }
    }

    pub fn mode(&self) -> Mode {
        *self.mode.lock().unwrap()
    }

    /// From now on, also for a reply that runs. Going to plan mode denies the edits that wait: none is approved there.
    pub fn set_mode(&self, mode: Mode) {
        // set first: an edit held after this point sees it and denies itself
        *self.mode.lock().unwrap() = mode;
        if mode == Mode::Plan {
            let edits: Vec<_> = self.waiting.lock().unwrap().extract_if(|_, h| h.edit).collect();
            for (_, h) in edits {
                let _ = h.tx.send(Decision::planning());
            }
        }
    }

    /// The answer up to here is one of its own: how long it took goes on its last turn ("Worked for 9 s").
    pub fn lap(&self, turns: &Arc<Turns>) {
        let took = self.asked.lock().unwrap().elapsed().as_secs_f64();
        if let Some(last) = turns.read(|t| t.len().checked_sub(1)) {
            turns.edit(last, |t| t["took"] = json!(took));
        }
    }

    /// Another question starts now.
    pub fn asks(&self) {
        *self.asked.lock().unwrap() = Instant::now();
    }

    /// "Send now": the reply being written ends where it is. A tool that runs is left alone.
    pub fn cut(&self) {
        if let Some(cut) = &*self.cut.lock().unwrap() {
            cut.cancel();
        }
    }

    /// The user's decision on a held action; false when none waits under that id.
    pub fn decide(&self, id: &str, d: Decision) -> bool {
        match self.waiting.lock().unwrap().remove(id) {
            Some(h) => h.tx.send(d).is_ok(),
            None => false,
        }
    }

    /// Stop: every held action is denied (so the model gets a result for every call id) and every stream in flight
    /// ends. Subagents share this context, so theirs end too.
    pub fn stop(&self) {
        // cancelled first: an action held after this point sees it and denies itself
        self.cancel.cancel();
        let held: Vec<_> = self.waiting.lock().unwrap().drain().collect();
        for (_, h) in held {
            let _ = h.tx.send(Decision::no());
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    Done,
    /// The model asked the user something: the answer starts the next run.
    Asked,
    Stopped,
    Capped,
}

type Boxed<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The tool loop: stream a round; while it ends in tool calls, run them and ask again, at most the agent's rounds.
/// `main` is the chat itself; a subagent's turns are its own.
pub fn run<'a>(ctx: &'a Arc<Ctx>, turns: &'a Arc<Turns>, agent: Option<&'a Agent>, main: bool) -> Boxed<'a, Outcome> {
    Box::pin(async move {
        // Salty reads the live state at the start of each question; the block is rebuilt per question, never stacked,
        // and his config tool names the entries the config holds now, then engine and server
        let question = match agent {
            Some(a) if main && a.kind == crate::agents::Kind::Salty => {
                let src = crate::salty::gather(&ctx.app, &ctx.model.ep).await;
                let state = crate::salty::snapshot(&src, &ctx.model.name, &crate::app::clock(ctx.model.tz_min));
                Some((state, a.clone().with_config(&crate::salty::config_files(&src))))
            }
            _ => None,
        };
        let (state, agent) = match &question {
            Some((st, a)) => (Some(st), Some(a)),
            None => (None, agent),
        };
        let head = Head { agent, state: state.map(String::as_str) };
        let (mut room, mut repeats, mut round) = (Room::new(ctx.model.max_context), Repeats::default(), 0);
        loop {
            if main {
                // what the user sent meanwhile is a question of its own, with rounds of its own
                match crate::queue::join(ctx, turns, false) {
                    Ok(false) => {}
                    Ok(true) => {
                        round = 0;
                        repeats.reset();
                    }
                    Err(e) => return unsaved(turns, &e),
                }
            }
            if room.make(ctx, turns, head).await {
                repeats.reset();
            }
            let mut m = turns.push(json!({"role": "assistant", "content": "", "reasoning": ""}));
            turns.flush();
            let last = agent.is_some_and(|a| a.max_rounds > 0 && round >= a.max_rounds);
            let mut sent = turns.read(|t| outgoing(&t[..m], head.agent, head.state, ctx.model.images));
            if let (Some(a), true) = (agent, last) {
                sent.push(json!({"role": "system", "content": a.last_round}));
            }
            let (mut calls, mut error, mut ended) = (vec![], None, None);
            // only the chat's own reply can be cut short, not a subagent's
            let cut = CancellationToken::new();
            if main {
                *ctx.cut.lock().unwrap() = Some(cut.clone());
            }
            let reply = stream(ctx, turns, m, agent.filter(|_| !last), sent, &cut).await;
            if main {
                *ctx.cut.lock().unwrap() = None;
            }
            let short = matches!(reply, Err(Fail::Cut));
            let too_long = match &reply {
                Err(Fail::TooLong { prompt, context, .. }) => Some((*prompt, *context)),
                Ok(r) if r.finish == "length" => turns.read(|t| filled(&t[m], room.context)),
                _ => None,
            };
            if let Some((prompt, context)) = too_long {
                let half = turns.read(|t| t[m].clone());
                turns.truncate(m);
                if room.refused(ctx, turns, head, prompt, context).await {
                    repeats.reset();
                    continue;
                }
                m = turns.push(half);
            }
            match reply {
                // what waits joins before the next round
                Err(Fail::Cut) => {}
                Err(Fail::Aborted) => ended = Some(Outcome::Stopped),
                Err(Fail::TooLong { .. }) if ctx.cancel.is_cancelled() => ended = Some(Outcome::Stopped),
                Err(Fail::Error(e) | Fail::TooLong { said: e, .. }) => {
                    (error, ended) = (Some(e), Some(Outcome::Stopped))
                }
                // `stream` tries these again itself
                Err(Fail::Again(a)) => (error, ended) = (Some(a.said), Some(Outcome::Stopped)),
                Ok(r) if r.finish == "length" => {
                    let used = turns.read(|t| used_tokens(&t[m..=m]));
                    (error, ended) = (Some(no_room(used, room.context).into()), Some(Outcome::Capped));
                }
                Ok(r) => match agent.filter(|_| r.finish == "tool_calls" && !r.calls.is_empty()) {
                    None => ended = Some(Outcome::Done),
                    Some(a) if last => {
                        error = Some(format!("{} kept calling tools after the budget ran out.", a.name));
                        ended = Some(Outcome::Capped);
                    }
                    Some(_) => calls = r.calls,
                },
            }
            let plan = main && ended == Some(Outcome::Done) && turns.read(|t| crate::plan::made(t, m, ctx.mode()));
            // a round is closed here, in one edit: no patch shows half of its end
            turns.edit(m, |t| {
                turns.written(m);
                if plan {
                    t["plan"] = json!(true);
                }
                if ended == Some(Outcome::Stopped) && error.is_none() {
                    t["stopped"] = json!(true);
                }
                if let Some(e) = &error {
                    t["error"] = json!(e);
                }
                if !calls.is_empty() {
                    t["tool_calls"] = json!(calls);
                }
                if short {
                    t["cut"] = json!(true);
                }
            });
            if short {
                continue;
            }
            if main {
                ctx.wait_for_browser().await;
            }
            let (Some(agent), None) = (agent, &ended) else { return ended.unwrap_or(Outcome::Done) };
            room.fits();
            let max = crate::size::per_result(room.context, calls.len());
            if let Err(e) = call_tools(ctx, turns, agent, &calls, max, &mut repeats).await {
                turns.edit(m, |t| t["error"] = json!(format!("Could not save this chat. {e}")));
                return Outcome::Stopped;
            }
            // a stop puts the question away with the rest of the reply
            if !ctx.cancel.is_cancelled() && turns.read(|t| !crate::ask::open(t).is_empty()) {
                return Outcome::Asked;
            }
            round += 1;
        }
    })
}

/// The chat could not be saved: the reply ends, and its last line says why.
pub fn unsaved(turns: &Arc<Turns>, e: &str) -> Outcome {
    turns.push(json!({"role": "assistant", "content": "", "error": format!("Could not save this chat. {e}")}));
    Outcome::Stopped
}

/// The end of a reply could not be saved: its last line says why, unless it has an error already. The reply stays in the
/// open chat, and the next save writes it.
pub fn not_saved(turns: &Arc<Turns>, e: &str) {
    let last = |t: &[Value]| t.last().filter(|t| t["role"] == "assistant" && t["error"].is_null()).map(|_| t.len() - 1);
    if let Some(i) = turns.read(last) {
        turns.edit(i, |t| t["error"] = json!(format!("Could not save this chat. {e}")));
        turns.flush();
    }
}

/// The prompt a reply came after, when the reply `t` filled the context to its end and the prompt had most of it: with a
/// shorter one it has room to finish.
fn filled(t: &Value, context: u64) -> Option<(u64, u64)> {
    let prompt = t["usage"]["prompt"].as_u64()?;
    let full = context > 0 && used_tokens(std::slice::from_ref(t)) >= context - context / 100;
    (full && prompt * 2 > context).then_some((prompt, context))
}

/// Why a reply ended at its length: the chat is full, or the model's own limit for one reply.
fn no_room(used: u64, limit: u64) -> &'static str {
    if limit > 0 && used >= limit - limit / 100 {
        "This chat ran out of room. Start a new chat or raise the context in Model settings."
    } else {
        "The reply reached its length limit. Ask for a shorter answer or split the request into smaller steps."
    }
}

/// Run a round's calls, each on a tool turn of its own: neighbouring calls the agent marks parallel together, the rest
/// one at a time, in order. Each result takes at most `max` bytes. The chat is saved after each batch; when it cannot
/// be, the calls left are not run.
async fn call_tools(
    ctx: &Arc<Ctx>,
    turns: &Arc<Turns>,
    agent: &Agent,
    calls: &[Value],
    max: usize,
    repeats: &mut Repeats,
) -> Result<(), String> {
    let mut i = 0;
    while i < calls.len() {
        ctx.wait_for_browser().await;
        let mut j = i + 1;
        if agent.parallel(&calls[i]) {
            while j < calls.len() && agent.parallel(&calls[j]) {
                j += 1;
            }
        }
        let batch: Vec<(&Value, usize)> = calls[i..j]
            .iter()
            .map(|c| (c, turns.push(json!({"role": "tool", "tool_call_id": c["id"], "content": ""}))))
            .collect();
        turns.flush();
        let results = futures_util::future::join_all(batch.iter().map(|&(c, t)| async move {
            let out = crate::tools::exec(ctx, agent, c, turns, t, max).await.unwrap_or_else(|e| format!("Error: {e}"));
            turns.edit(t, |x| x["content"] = json!(out));
            turns.flush();
            out
        }))
        .await;
        for ((c, t), out) in batch.into_iter().zip(results) {
            // a question to the user has no result yet
            if let Some(note) = Some(&out).filter(|o| !o.is_empty()).and_then(|o| repeats.see(c, o)) {
                turns.edit(t, |x| x["content"] = json!(format!("{out}\n{note}")));
            }
        }
        turns.checkpoint(&ctx.app)?;
        i = j;
    }
    Ok(())
}

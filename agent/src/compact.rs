//! Compacting a long chat in place: when the context is nearly full, the loaded model summarizes the turns before the
//! last few questions, and from then on the model gets the summary in their place.
//!
//! The chat keeps every message. The summary is a turn of its own, `{"role": "summary", "content": text}`, put where
//! the turns it stands for end. It ends at a question, or, when one question runs many tool rounds, between two rounds
//! of it (`"mid": true`): the question then goes first after the summary, word for word.
//! What is sent is the latest summary and the turns after it; an earlier summary stays in
//! the chat as a marker, and the next one folds it in. Editing or regenerating from a turn before the marker drops the
//! marker with everything after, so the full history is sent again.
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

use crate::agents::Agent;
use crate::retry::{self, Fail};
use crate::runloop::Ctx;
use crate::turns::Turns;

/// Summarize when the context holds this share of the model's maximum. The tool-result shortening at 0.7 has had its
/// chance by then, and 15% stays free for the summary request's own prompt, the next reply and the next tool result.
pub const SUMMARIZE_AT: f64 = 0.85;
/// The last questions kept word for word, with everything that followed them.
const KEEP_QUESTIONS: usize = 2;
/// When the last two questions with their replies take more than this share of the context, only the last is kept.
const KEEP_SHARE: f64 = 0.4;
/// Tokens the summary may take: an eighth of the context, between 256 and 2048.
fn budget(max_context: u64) -> u64 {
    (max_context / 8).clamp(256, 2048)
}
/// A summary in the middle of a question keeps this many of its last rounds (a reply with its tool calls and their
/// results), fewer when they take more than `ROUNDS_SHARE` of the context.
const KEEP_ROUNDS: usize = 3;
const ROUNDS_SHARE: f64 = 0.3;
/// The turns kept after a summary by question may take this share of the context at most; past it, the summary goes in
/// the middle of the last question instead.
const TAIL_SHARE: f64 = 0.5;
/// A token is about this many characters, for the turns the server has not counted yet.
pub const CHARS_PER_TOKEN: f64 = 3.5;
/// The summary request stops waiting after this long.
/// The least a summary may take; with less room than that the whole chat is not asked.
const MIN_ANSWER: u64 = 256;
const WAIT: Duration = Duration::from_secs(300);

const INSTRUCTIONS: &str = "You compress the start of a long conversation between a user and an AI assistant that works \
in the user's files, so the assistant can carry on with only your summary. Write plain text under these headings: Goal, \
Decisions, Files (each file read or changed, and its state now), Commands and results that still matter, Open questions \
and next steps; under next steps say which steps are already done, so they are not done again. What has \
no answer yet is named as open: do not answer it, and report only what was said. Keep exact file paths, names, numbers, \
error messages and what the user asked for or ruled out. Leave out greetings and anything that no longer matters. If the \
text starts with an earlier summary, fold what still matters of it in. Answer with the summary alone.";

pub fn is_marker(t: &Value) -> bool {
    t["role"] == "summary"
}

/// The latest summary in the chat.
pub fn last_marker(turns: &[Value]) -> Option<usize> {
    turns.iter().rposition(is_marker)
}

/// The question a summary in the middle of a question keeps word for word: the last one before the summary.
pub fn kept_question(turns: &[Value], marker: usize) -> Option<usize> {
    if turns[marker]["mid"] != true {
        return None;
    }
    turns[..marker].iter().rposition(|t| t["role"] == "user")
}

/// The assistant's side of the exchange that carries a summary.
pub const ACKNOWLEDGED: &str = "Understood. I will carry on from this summary.";

/// What the summary is asked with, as the last message of the chat as it stands. The request is the chat's own
/// messages and tools, so the engine's cache holds the whole of it and only this is read fresh.
const ASK: &str = "Stop here and write a summary of this conversation so far, so that you can carry on with only \
the summary. Use plain text under these headings: Goal, Decisions, Files (each file read or changed, and its state \
now), Commands and results that still matter, Open questions and next steps. Under next steps say which steps are \
already done, so they are not done again. What has no answer yet is named as open: do not answer it here, and report \
only what was said. Keep exact file paths, names, numbers, error messages and what the user asked for or ruled out. The latest \
messages stay in the chat word for word, so be brief about them. Do not call tools. Answer with the summary alone.";

/// A summary as the model reads it, as the first exchange after the system prompt.
pub fn carried(summary: &str) -> String {
    format!(
        "The conversation so far was long, so its first part is replaced by this summary. The messages that follow are \
         word for word.\n\n{summary}"
    )
}

/// The context the conversation used at its last round, as the server counted it (0 before any round).
pub fn used_tokens(turns: &[Value]) -> u64 {
    turns
        .iter()
        .rev()
        .find(|t| t["usage"].is_object())
        .map_or(0, |t| t["usage"]["prompt"].as_u64().unwrap_or(0) + t["usage"]["completion"].as_u64().unwrap_or(0))
}

pub fn chars_of(t: &Value) -> usize {
    let text = |v: &Value| v.as_str().map_or(0, str::len);
    let files: usize = t["files"].as_array().map_or(0, |f| f.iter().map(crate::attached::len).sum());
    let calls: usize = t["tool_calls"]
        .as_array()
        .map_or(0, |c| c.iter().map(|c| text(&c["function"]["arguments"]) + text(&c["function"]["name"])).sum());
    text(&t["content"]) + files + calls
}

fn tokens_of(chars: usize) -> u64 {
    (chars as f64 / CHARS_PER_TOKEN).ceil() as u64
}

/// The context the next request takes: what the server counted at the last round, plus the turns added since (a new
/// question, tool results). After a summary, nothing counted it yet, so the turns after it are estimated.
/// `overhead` is the prompt and tool list in characters.
pub fn used_now(turns: &[Value], overhead: usize) -> u64 {
    let from = last_marker(turns).map_or(0, |i| i + 1);
    let counted = turns.iter().rposition(|t| t["usage"].is_object()).filter(|i| *i >= from);
    match counted {
        Some(i) => used_tokens(&turns[i..=i]) + tokens_of(turns[i + 1..].iter().map(chars_of).sum()),
        None => {
            let note = last_marker(turns)
                .map_or(0, |i| chars_of(&turns[i]) + kept_question(turns, i).map_or(0, |q| chars_of(&turns[q])));
            tokens_of(overhead + note + turns[from..].iter().map(chars_of).sum::<usize>())
        }
    }
}

/// What to summarize: the turns `from..boundary`, after the summary `previous` (which stands for what came before
/// `from`). The turns from `boundary` on stay as they are.
#[derive(Debug, PartialEq)]
pub struct Plan {
    pub from: usize,
    pub boundary: usize,
    pub previous: Option<String>,
    /// The summary goes between two rounds of the question that runs now, not at a question.
    pub mid: bool,
}

/// Where a summary would end, when the context is full enough: at the question that starts the kept turns. None when
/// there is nothing worth summarizing, or a tool call is waiting for the user.
pub fn plan(turns: &[Value], max_context: u64, overhead: usize) -> Option<Plan> {
    if max_context == 0 || (used_now(turns, overhead) as f64) < SUMMARIZE_AT * max_context as f64 {
        return None;
    }
    boundary(turns, max_context)
}

/// `plan` for a chat that has to get shorter, whatever its size is reckoned to be.
pub fn boundary(turns: &[Value], max_context: u64) -> Option<Plan> {
    if turns.iter().any(|t| t["pending"].is_object() && t["decided"].is_null()) {
        return None;
    }
    let marker = last_marker(turns);
    let from = marker.map_or(0, |i| i + 1);
    let previous = marker.map(|i| turns[i]["content"].as_str().unwrap_or("").to_string());
    // a few lines are not worth a request
    let worth =
        |boundary: usize| tokens_of(turns[from..boundary].iter().map(chars_of).sum()) >= 2 * budget(max_context);
    let questions: Vec<usize> = (from..turns.len()).filter(|i| turns[*i]["role"] == "user").collect();
    let tail = |q: usize| tokens_of(turns[q..].iter().map(chars_of).sum());
    let share = |x: f64| (x * max_context as f64) as u64;
    let mut keep = KEEP_QUESTIONS;
    if questions.len() >= keep && tail(questions[questions.len() - keep]) > share(KEEP_SHARE) {
        keep = 1;
    }
    if questions.len() > keep {
        let boundary = questions[questions.len() - keep];
        if tail(boundary) <= share(TAIL_SHARE) {
            return worth(boundary).then_some(Plan { from, boundary, previous, mid: false });
        }
    }
    // one question runs long: the rounds of the last one, the newest few kept
    let asked = turns.iter().rposition(|t| t["role"] == "user")?;
    let rounds: Vec<usize> = (from.max(asked + 1)..turns.len()).filter(|i| turns[*i]["role"] == "assistant").collect();
    let mut kept = 0;
    for r in rounds.iter().rev().take(KEEP_ROUNDS) {
        if kept > 0 && tail(*r) > share(ROUNDS_SHARE) {
            break;
        }
        kept += 1;
    }
    if kept == 0 {
        return None;
    }
    let boundary = rounds[rounds.len() - kept];
    // the question itself is kept, so what is replaced must be more than it
    if boundary <= asked + 1 && from > asked {
        return None;
    }
    worth(boundary).then_some(Plan { from, boundary, previous, mid: true })
}

/// The turns as text for the summarizing model, each tool result cut to `cap` characters.
fn lines(turns: &[Value], cap: usize) -> Vec<String> {
    let cut = |s: &str| -> String {
        if s.chars().count() <= cap {
            return s.to_string();
        }
        format!("{} [...]", s.chars().take(cap).collect::<String>())
    };
    let mut out = Vec::new();
    for t in turns {
        let content = t["content"].as_str().unwrap_or("");
        match t["role"].as_str().unwrap_or("") {
            "user" => {
                let mut l = format!("User: {}", cut(content));
                for f in t["files"].as_array().into_iter().flatten() {
                    l.push_str(&format!("\n[attached {}]", f["name"].as_str().unwrap_or("a file")));
                }
                out.push(l);
            }
            "assistant" => {
                if !content.trim().is_empty() {
                    out.push(format!("Assistant: {}", cut(content)));
                }
                for c in t["tool_calls"].as_array().into_iter().flatten() {
                    let f = &c["function"];
                    out.push(format!(
                        "Assistant called {} {}",
                        f["name"].as_str().unwrap_or("a tool"),
                        cut(f["arguments"].as_str().unwrap_or(""))
                    ));
                }
            }
            "tool" => out.push(format!("Result: {}", cut(content))),
            "notice" => out.push(format!("Notice: {}", cut(content))),
            _ => {}
        }
    }
    out
}

/// The text the summarizing model reads: the earlier summary, then the turns, cut down until it fits `room` tokens.
fn transcript(previous: Option<&str>, turns: &[Value], room: u64) -> Option<String> {
    let head = previous.map(|p| format!("Earlier summary:\n{p}\n\nThen:\n")).unwrap_or_default();
    // three characters a token, so a reckoning that is a little off still fits
    let max = (room as usize).saturating_mul(3).checked_sub(head.len())?;
    if max < 1000 {
        return None;
    }
    let mut parts = Vec::new();
    for cap in [2000, 800, 300, 120] {
        parts = lines(turns, cap);
        if parts.iter().map(|l| l.len() + 2).sum::<usize>() <= max {
            break;
        }
    }
    // still too long: the oldest lines go first
    let mut total: usize = parts.iter().map(|l| l.len() + 2).sum();
    let mut drop = 0;
    while total > max && drop < parts.len() {
        total -= parts[drop].len() + 2;
        drop += 1;
    }
    Some(format!("{head}{}", parts[drop..].join("\n\n")))
}

const TOO_LONG: &str = "the summary did not fit its length limit";

/// Send a summary request; the text of the answer, or why there is none.
async fn post(ctx: &Arc<Ctx>, body: Value) -> Result<String, Fail> {
    let model = &ctx.model;
    let failed = |e: String| Fail::Error(e);
    let client = ctx.app.clients.get(&model.ep).map_err(failed)?;
    let send =
        client.post(model.ep.url("/v1/chat/completions")).bearer_auth(&model.ep.token).timeout(WAIT).json(&body).send();
    let resp = tokio::select! { _ = ctx.cancel.cancelled() => return Err(Fail::Aborted), r = send => r.map_err(|e| retry::of_send(&e))? };
    let status = resp.status();
    let raw = tokio::select! { _ = ctx.cancel.cancelled() => return Err(Fail::Aborted), r = resp.text() => r.map_err(|e| retry::of_send(&e))? };
    if !status.is_success() {
        return Err(retry::of_status(status.as_u16(), None, &raw));
    }
    let v: Value = serde_json::from_str(&raw).map_err(|e| failed(e.to_string()))?;
    let choice = &v["choices"][0];
    if choice["finish_reason"] == "length" {
        return Err(failed(TOO_LONG.into()));
    }
    let out = crate::title::without_think(choice["message"]["content"].as_str().unwrap_or("")).trim().to_string();
    if out.is_empty() {
        return Err(failed("the model gave no summary".into()));
    }
    Ok(out)
}

/// Ask the model for the summary of the chat as it stands: the very messages, tools, tool choice and thinking setting
/// the next round would send (each of them changes how the engine reads the start, and so busts its cache), and
/// one more message asking for the summary. The engine already holds all of that in its cache, so only the question and
/// whatever the last round added is read fresh.
async fn ask_chat(
    ctx: &Arc<Ctx>,
    mut sent: Vec<Value>,
    agent: Option<&Agent>,
    tokens: u64,
    words: u64,
) -> Result<String, Fail> {
    sent.push(json!({"role": "user", "content": format!("{ASK} Use at most {words} words.")}));
    let model = &ctx.model;
    let mut body = json!({"model": model.name, "messages": sent, "max_tokens": tokens, "stream": false});
    crate::stream::think_fields(&mut body, model.think.as_ref());
    if let Some(a) = agent {
        body["tools"] = json!(a.tools);
        body["tool_choice"] = json!("auto");
    }
    post(ctx, body).await
}

/// Ask for the summary of a transcript of the turns to replace, in a request of its own: the way when the whole chat
/// and the answer do not fit the context together.
async fn ask(ctx: &Arc<Ctx>, text: String, tokens: u64, words: u64) -> Result<String, Fail> {
    let model = &ctx.model;
    let body = json!({
        "model": model.name, "max_tokens": tokens, "stream": false, "reasoning_effort": "none",
        "chat_template_kwargs": {"enable_thinking": false},
        "messages": [
            {"role": "system", "content": format!("{INSTRUCTIONS} Use at most {words} words.")},
            {"role": "user", "content": text},
        ],
    });
    post(ctx, body).await
}

fn ran_past(r: &Result<String, Fail>) -> bool {
    matches!(r, Err(Fail::Error(e)) if e == TOO_LONG)
}

/// What a request carries besides the turns.
#[derive(Clone, Copy)]
pub struct Head<'a> {
    pub agent: Option<&'a Agent>,
    /// Salty's live state, which his system prompt carries.
    pub state: Option<&'a str>,
}

impl Head<'_> {
    /// The prompt and the tool list in characters.
    pub fn chars(&self) -> usize {
        let tools = |a: &Agent| a.tools.iter().map(|t| t.to_string().len()).sum::<usize>();
        self.agent.map_or(0, |a| a.prompt.len() + tools(a)) + self.state.map_or(0, str::len)
    }
}

/// How a summary went.
#[derive(Debug, PartialEq)]
pub enum Summary {
    Added,
    /// The user pressed stop, or the engine is away for a moment: a later round asks again.
    NotNow,
    Failed,
}

/// Put a summary of the turns in `plan` into the chat: asked of the whole chat as the engine has it in its cache
/// (`whole`), or else of the turns alone. Anything that goes wrong leaves the chat as it was and says why on stderr.
pub async fn summarize(
    ctx: &Arc<Ctx>,
    turns: &Arc<Turns>,
    head: Head<'_>,
    plan: Plan,
    max: u64,
    whole: bool,
) -> Summary {
    if ctx.cancel.is_cancelled() {
        return Summary::NotNow;
    }
    let len = turns.read(|t| t.len());
    let replaced = turns.read(|t| tokens_of(t[plan.from..plan.boundary].iter().map(chars_of).sum()));
    // the whole chat, the question and the answer must fit together, with 2% to spare for a count that is a little off
    let used = turns.read(|t| used_now(t, head.chars()));
    let room = max.saturating_sub(used + tokens_of(ASK.len()) + max / 50);
    let mut found = None;
    if whole && room >= MIN_ANSWER {
        let tokens = budget(max).min(room);
        let sent = turns.read(|t| crate::sent::outgoing(t, head.agent, head.state, ctx.model.images));
        // a model that runs past its limit gets one more try, asked for half the words
        let mut r = ask_chat(ctx, sent.clone(), head.agent, tokens, tokens * 2 / 5).await;
        if ran_past(&r) {
            r = ask_chat(ctx, sent, head.agent, tokens, tokens / 5).await;
        }
        match r {
            Err(Fail::Error(e) | Fail::TooLong { said: e, .. }) => {
                eprintln!("basalt-agent: the summary of the whole chat failed: {e}")
            }
            r => found = Some(r),
        }
    }
    let first = match found {
        Some(r) => r,
        None => {
            // no room for the whole chat and an answer, or the engine refused: ask about the turns being replaced,
            // cut down to fit, in a request of their own (the engine reads that fresh)
            let tokens = budget(max);
            let room = ((max as f64 * 0.9) as u64).saturating_sub(tokens + 400);
            let text = turns.read(|t| transcript(plan.previous.as_deref(), &t[plan.from..plan.boundary], room));
            let Some(text) = text else {
                eprintln!("basalt-agent: not summarizing this chat: the context is too small");
                return Summary::Failed;
            };
            let mut r = ask(ctx, text.clone(), tokens, tokens * 2 / 5).await;
            if ran_past(&r) {
                r = ask(ctx, text, tokens, tokens / 5).await;
            }
            r
        }
    };
    let summary = match first {
        Ok(s) if tokens_of(s.len()) * 2 <= replaced => s,
        Ok(_) => {
            eprintln!("basalt-agent: not summarizing this chat: the summary is not shorter than the turns");
            return Summary::Failed;
        }
        Err(Fail::Aborted | Fail::Cut) => return Summary::NotNow,
        // the engine is away for a moment: the round after this waits for it, and the one after that asks again
        Err(Fail::Again(a)) => {
            eprintln!("basalt-agent: could not summarize this chat for now: {}", a.said);
            return Summary::NotNow;
        }
        Err(Fail::Error(e) | Fail::TooLong { said: e, .. }) => {
            eprintln!("basalt-agent: could not summarize this chat, sending it whole: {e}");
            return Summary::Failed;
        }
    };
    // only this run changes the chat while it goes on; if it moved anyway, the plan no longer holds
    if ctx.cancel.is_cancelled() || turns.read(|t| t.len()) != len {
        return Summary::NotNow;
    }
    let files = if head.agent.is_some_and(Agent::reads) {
        crate::attached::named(&ctx.app, turns, plan.boundary)
    } else {
        String::new()
    };
    let mut marker = json!({"role": "summary", "content": summary + &files, "covers": plan.boundary - plan.from});
    if plan.mid {
        marker["mid"] = json!(true);
    }
    turns.insert(plan.boundary, marker);
    turns.flush();
    if let Err(e) = turns.checkpoint(&ctx.app) {
        eprintln!("basalt-agent: could not save the summary: {e}");
    }
    Summary::Added
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loop_tests::{rig, text_reply};
    use crate::runloop::{run, Outcome};
    use crate::sent::messages;

    fn user(text: &str) -> Value {
        json!({"role": "user", "content": text})
    }
    fn reply(text: &str, prompt: u64) -> Value {
        json!({"role": "assistant", "content": text, "usage": {"prompt": prompt, "completion": 10}})
    }
    fn big(tag: &str) -> String {
        format!("{tag} {}", "word ".repeat(250))
    }
    /// n questions, each with a long reply; the last reply's usage says the context is `used` tokens full.
    fn chat(n: usize, used: u64) -> Vec<Value> {
        (1..=n)
            .flat_map(|i| {
                [user(&big(&format!("Q{i}"))), reply(&big(&format!("A{i}")), if i == n { used } else { 100 })]
            })
            .collect()
    }
    /// A rig whose model holds 4000 tokens.
    async fn rig4k(replies: Vec<&str>) -> crate::loop_tests::Rig {
        let mut r = rig(replies).await;
        let mut model = r.ctx.model.clone();
        model.max_context = 4000;
        r.ctx = Ctx::new(r.app.clone(), model, Default::default());
        r.turns.truncate(0);
        r
    }
    fn roles(t: &[Value]) -> Vec<&str> {
        t.iter().map(|x| x["role"].as_str().unwrap()).collect()
    }

    #[test]
    fn the_boundary_is_the_second_to_last_question() {
        let t = chat(5, 3500);
        let p = plan(&t, 4000, 0).unwrap();
        assert_eq!((p.from, p.boundary, p.previous), (0, 6, None));
        assert_eq!(t[p.boundary]["role"], "user");
        // under the threshold, and with no counted usage, nothing happens
        assert!(plan(&chat(5, 3000), 4000, 0).is_none());
        assert!(plan(&t, 0, 0).is_none());
        // one finished question has no rounds to summarize
        assert!(plan(&chat(1, 3990), 4000, 0).is_none());
        // what the server has not counted yet counts: a long new question pushes it over
        let mut t = chat(5, 3000);
        t.push(user(&"y".repeat(4000)));
        assert!(plan(&t, 4000, 0).is_some());
    }

    #[test]
    fn a_long_tail_keeps_one_question_and_a_waiting_approval_blocks() {
        // the last two questions alone take over 40% of the context: keep only the last
        let mut t = chat(3, 3500);
        t[2]["content"] = json!("z".repeat(3000));
        t[3]["content"] = json!("z".repeat(3000));
        let p = plan(&t, 4000, 0).unwrap();
        assert_eq!(p.boundary, 4);
        let mut t = chat(5, 3500);
        t.push(json!({"role": "tool", "tool_call_id": "c", "content": "", "pending": {"id": "c"}}));
        assert!(plan(&t, 4000, 0).is_none(), "no summary while a call waits for the user");
        t[10]["decided"] = json!(true);
        assert!(plan(&t, 4000, 0).is_some());
    }

    #[test]
    fn a_short_stretch_is_not_worth_a_request() {
        let t = vec![user("a"), reply("b", 10), user("c"), reply("d", 10), user("e"), reply("f", 3900)];
        assert!(plan(&t, 4000, 0).is_none());
    }

    #[test]
    fn the_model_gets_the_latest_summary_and_the_turns_after_it() {
        let mut t = chat(3, 100);
        t.insert(4, json!({"role": "summary", "content": "SUMMARY ONE"}));
        let m = messages(&t, None);
        // the summary is the first exchange, and a system prompt before it stays as it is
        assert_eq!(roles(&m), ["user", "assistant", "user", "assistant"]);
        assert!(m[0]["content"].as_str().unwrap().contains("SUMMARY ONE"));
        assert!(m[2]["content"].as_str().unwrap().starts_with("Q3"));
        let a = crate::agents::salty();
        let m = messages(&t, Some(&a));
        assert_eq!(roles(&m), ["system", "user", "assistant", "user", "assistant"]);
        assert_eq!(m[0]["content"], a.prompt, "the system prompt is byte for byte the same");
        // every turn is still in the chat, and a chat with no summary is sent whole
        assert_eq!(t.len(), 7);
        assert_eq!(messages(&chat(3, 100), None).len(), 6);
    }

    #[tokio::test]
    async fn a_full_chat_is_summarized_in_place_and_the_next_request_is_smaller() {
        let mut t = chat(5, 3500);
        t.push(user("Q6 now"));
        let r = rig4k(vec![&text_reply("fine")]).await;
        for x in t.iter().cloned() {
            r.turns.push(x);
        }
        let before =
            messages(&r.turns.snapshot(), None).iter().map(|m| m["content"].as_str().unwrap().len()).sum::<usize>();
        assert_eq!(run(&r.ctx, &r.turns, None, true).await, Outcome::Done);
        let all = r.turns.snapshot();
        // all originals are still there, in order, with the summary where the old part ends
        assert_eq!(
            roles(&all),
            [
                "user",
                "assistant",
                "user",
                "assistant",
                "user",
                "assistant",
                "user",
                "assistant",
                "summary",
                "user",
                "assistant",
                "user",
                "assistant"
            ]
        );
        assert_eq!(all[8]["content"], "Goal: fix the parser. Files: src/parse.rs read.");
        assert_eq!(all[8]["covers"], 8);
        assert_eq!(all[0]["content"], t[0]["content"]);
        let sent = r.script.lock().unwrap().1.clone();
        let (asks, rounds): (Vec<_>, Vec<_>) = sent.iter().partition(|b| b["stream"] != true);
        assert_eq!(asks.len(), 1, "one summary request");
        assert_eq!(asks[0]["max_tokens"], 500);
        let said = asks[0]["messages"][1]["content"].as_str().unwrap();
        assert!(said.contains("Q1") && said.contains("A4") && !said.contains("Q5"), "{}", &said[..80]);
        assert_eq!(rounds.len(), 1);
        let m = rounds[0]["messages"].as_array().unwrap();
        assert_eq!(roles(m), ["user", "assistant", "user", "assistant", "user"]);
        assert!(m[0]["content"].as_str().unwrap().contains("fix the parser"));
        assert!(m[2]["content"].as_str().unwrap().starts_with("Q5"));
        let after: usize = m.iter().map(|m| m["content"].as_str().unwrap().len()).sum();
        assert!(after * 2 < before, "{after} of {before} characters");
    }

    #[tokio::test]
    async fn a_second_summary_folds_in_the_first() {
        let r = rig4k(vec![&text_reply("one"), &text_reply("two")]).await;
        let mut first = chat(5, 3500);
        first.push(user("Q6"));
        for x in first {
            r.turns.push(x);
        }
        run(&r.ctx, &r.turns, None, true).await;
        // the chat fills up again: more questions, then the count says full
        let n = r.turns.snapshot().len();
        r.turns.edit(n - 1, |t| t["usage"] = json!({"prompt": 3800, "completion": 10}));
        for i in 7..=9 {
            r.turns.push(user(&big(&format!("Q{i}"))));
            r.turns.push(reply(&big(&format!("A{i}")), if i == 9 { 3800 } else { 100 }));
        }
        r.turns.push(user("Q10"));
        // a fresh context for the second question, as the app makes one for each
        let ctx = Ctx::new(r.app.clone(), r.ctx.model.clone(), Default::default());
        assert_eq!(run(&ctx, &r.turns, None, true).await, Outcome::Done);
        let all = r.turns.snapshot();
        let markers: Vec<usize> = (0..all.len()).filter(|i| is_marker(&all[*i])).collect();
        assert_eq!(markers.len(), 2, "{:?}", roles(&all));
        let sent = r.script.lock().unwrap().1.clone();
        let asks: Vec<_> = sent.iter().filter(|b| b["stream"] != true).collect();
        assert_eq!(asks.len(), 2);
        let said = asks[1]["messages"][1]["content"].as_str().unwrap();
        assert!(said.starts_with("Earlier summary:\nGoal: fix the parser"), "{}", &said[..60]);
        assert!(
            said.contains("Q5") && said.contains("Q8") && !said.contains("Q1 "),
            "the turns since the first summary"
        );
        assert!(!said.contains("Q9") && !said.contains("Q10"), "the last two questions stay out");
        // the model reads only the second summary and what follows it
        let m = messages(&all, None);
        assert!(m[0]["content"].as_str().unwrap().contains("fix the parser"));
        assert_eq!(m.len(), 2 + (all.len() - markers[1] - 1));
        assert!(m[2]["content"].as_str().unwrap().starts_with("Q9"));
    }

    #[tokio::test]
    async fn a_failed_or_empty_summary_leaves_the_chat_alone_and_is_not_asked_again() {
        for poison in ["FAIL-SUMMARY", "EMPTY-SUMMARY"] {
            let r = rig4k(vec![&text_reply("one"), &text_reply("two")]).await;
            let mut t = chat(5, 3500);
            t[0]["content"] = json!(format!("{poison} {}", big("Q1")));
            for x in t.iter().cloned().chain([user("Q6")]) {
                r.turns.push(x);
            }
            let before = r.turns.snapshot();
            assert_eq!(run(&r.ctx, &r.turns, None, true).await, Outcome::Done);
            let after = r.turns.snapshot();
            assert!(after.iter().all(|t| !is_marker(t)), "{poison}");
            assert_eq!(after[..before.len()], before[..], "no message was touched");
            // the question went on with the whole chat, and a second round in it does not ask again
            let sent = r.script.lock().unwrap().1.clone();
            assert_eq!(sent.iter().filter(|b| b["stream"] != true).count(), 1, "{poison}");
            assert_eq!(sent.last().unwrap()["messages"].as_array().unwrap().len(), 11);
        }
    }

    #[tokio::test]
    async fn a_stopped_question_adds_no_summary() {
        let r = rig4k(vec![&text_reply("one")]).await;
        for x in chat(5, 3500) {
            r.turns.push(x);
        }
        r.turns.push(user("Q6"));
        r.ctx.stop();
        let plan = r.turns.read(|t| plan(t, 4000, 0)).unwrap();
        let head = Head { agent: None, state: None };
        assert_eq!(summarize(&r.ctx, &r.turns, head, plan, 4000, true).await, Summary::NotNow, "not a failure");
        assert!(r.turns.snapshot().iter().all(|t| !is_marker(t)));
    }

    #[tokio::test]
    async fn the_summary_and_every_message_survive_closing_and_reopening_the_chat() {
        let r = rig4k(vec![&text_reply("one")]).await;
        for x in chat(5, 3500).into_iter().chain([user("Q6")]) {
            r.turns.push(x);
        }
        let id = crate::chats::new_id();
        let sess = crate::app::Sess {
            mode: None.into(),
            id: id.clone(),
            turns: Turns::new(r.turns.snapshot(), Some((r.app.events.clone(), id.clone()))),
            folder: Value::Null.into(),
            title: "t".to_string().into(),
            named: true.into(),
            ephemeral: false,
            running: None.into(),
            parked: Default::default(),
            saved: 0.into(),
        };
        let sess = Arc::new(sess);
        r.app.sessions.lock().unwrap().insert(id.clone(), sess.clone());
        let ctx = Ctx::new(r.app.clone(), r.ctx.model.clone(), Default::default());
        assert_eq!(run(&ctx, &sess.turns, None, true).await, Outcome::Done);
        r.app.save(&sess).unwrap();
        let saved = r.app.chats.get(&id).unwrap();
        assert_eq!(saved.turns, sess.turns.snapshot());
        assert_eq!(saved.turns.iter().filter(|t| is_marker(t)).count(), 1);
        assert_eq!(saved.turns.iter().filter(|t| t["role"] == "user").count(), 6, "every question is still there");
        // reopened, the model's next request is the same as it would have been
        assert_eq!(messages(&saved.turns, None), messages(&sess.turns.snapshot(), None));
        assert!(messages(&saved.turns, None)[0]["content"].as_str().unwrap().contains("fix the parser"));
    }

    #[test]
    fn editing_before_the_summary_drops_it_with_the_turns_after() {
        let r = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        r.block_on(async {
            let turns = Turns::new(chat(5, 3500), None);
            turns.insert(6, json!({"role": "summary", "content": "S"}));
            turns.truncate(2);
            assert!(turns.snapshot().iter().all(|t| !is_marker(t)));
            assert_eq!(messages(&turns.snapshot(), None).len(), 2);
        });
    }

    #[test]
    fn the_transcript_is_cut_to_fit_the_room() {
        let t = chat(6, 0);
        let full = transcript(None, &t, 100_000).unwrap();
        assert!(full.contains("Q1") && full.contains("A6"));
        let tight = transcript(Some("PREV"), &t, 400).unwrap();
        assert!(tight.starts_with("Earlier summary:\nPREV"));
        assert!(tight.len() <= 400 * 3, "{}", tight.len());
        assert!(tight.contains("A6") && !tight.contains("Q1 "), "the oldest lines go first");
        assert!(transcript(None, &t, 100).is_none());
    }

    /// One question and `n` rounds of a call and its big result; the last round's usage says the context is `used` full.
    fn agentic(n: usize, used: u64) -> Vec<Value> {
        let mut t = vec![user("Fix the parser, then run the tests")];
        for i in 0..n {
            let id = format!("c{i}");
            let mut a = json!({"role": "assistant", "content": "",
                "tool_calls": [{"id": id, "type": "function", "function": {"name": "read", "arguments": format!("{{\"path\":\"f{i}.rs\"}}")}}]});
            a["usage"] = json!({"prompt": if i + 1 == n { used } else { 100 }, "completion": 10});
            t.push(a);
            t.push(json!({"role": "tool", "tool_call_id": id, "content": big(&format!("R{i}"))}));
        }
        t
    }

    #[test]
    fn one_long_question_is_summarized_between_rounds_keeping_the_last_ones_whole() {
        let t = agentic(8, 3500);
        let p = plan(&t, 4000, 0).unwrap();
        assert!(p.mid && p.from == 0);
        // each round is about 360 tokens: three fit in 30% of the context, which is the most kept
        assert_eq!(t[p.boundary]["role"], "assistant");
        assert_eq!(p.boundary, t.len() - 6);
        assert_eq!(t[p.boundary - 1]["role"], "tool", "after a whole round, never between a call and its result");
        // under the threshold, or while a call waits, nothing
        assert!(plan(&agentic(8, 3000), 4000, 0).is_none());
        // a question and one round are not enough to be worth it
        assert!(plan(&agentic(1, 3990), 4000, 0).is_none());
        // earlier questions with a long last one: the user boundary would keep too much, so it goes in the middle
        let mut t = chat(3, 100);
        t.extend(agentic(8, 3500));
        let p = plan(&t, 4000, 0).unwrap();
        assert!(p.mid && p.boundary == t.len() - 6, "{p:?}");
    }

    #[test]
    fn after_a_mid_turn_summary_the_model_gets_the_question_then_the_kept_rounds() {
        let mut t = agentic(8, 100);
        t.insert(9, json!({"role": "summary", "content": "DONE: read f0..f3", "mid": true}));
        let m = messages(&t, None);
        assert!(m[0]["content"].as_str().unwrap().contains("DONE: read f0..f3"));
        assert_eq!(m[2]["content"], "Fix the parser, then run the tests");
        assert_eq!(m.len(), 3, "a plain chat sends no tool turns");
        let a = crate::agents::salty();
        let m = messages(&t, Some(&a));
        let r: Vec<&str> = m.iter().map(|x| x["role"].as_str().unwrap()).collect();
        assert_eq!(
            r,
            [
                "system",
                "user",
                "assistant",
                "user",
                "assistant",
                "tool",
                "assistant",
                "tool",
                "assistant",
                "tool",
                "assistant",
                "tool"
            ]
        );
        assert_eq!(m[5]["tool_call_id"], "c4");
        // the question still counts when the next summary is planned
        assert!(used_now(&t, 0) > tokens_of(chars_of(&t[0])));
        assert_eq!(kept_question(&t, 9), Some(0));
    }

    #[tokio::test]
    async fn a_question_that_fills_the_context_is_summarized_mid_turn_and_again_later() {
        let r = rig4k(vec![&text_reply("one"), &text_reply("two")]).await;
        let f = r.app.work.add(r.dir.path().to_str().unwrap()).unwrap();
        let agent = crate::agents::work(&f, "box", false, &Default::default());
        for x in agentic(8, 3500) {
            r.turns.push(x);
        }
        assert_eq!(run(&r.ctx, &r.turns, Some(&agent), true).await, Outcome::Done);
        let all = r.turns.snapshot();
        let at = all.iter().position(is_marker).unwrap();
        assert_eq!((at, all[at]["mid"].clone()), (11, json!(true)));
        let sent = r.script.lock().unwrap().1.clone();
        let rounds: Vec<_> = sent.iter().filter(|b| b["stream"] == true).collect();
        let m = rounds[0]["messages"].as_array().unwrap();
        // the system prompt with the summary, the question, three kept rounds (the call with its result, each)
        assert_eq!(
            roles(m),
            ["system", "user", "assistant", "user", "assistant", "tool", "assistant", "tool", "assistant", "tool"]
        );
        assert_eq!(m[3]["content"], "Fix the parser, then run the tests");
        let said =
            sent.iter().find(|b| b["stream"] != true).unwrap()["messages"][0]["content"].as_str().unwrap().to_string();
        assert!(said.contains("which steps are already done"));
        // the question runs on and fills up again: a second summary folds in the first
        let n = r.turns.snapshot().len();
        r.turns.edit(n - 1, |t| t["usage"] = json!({"prompt": 3600, "completion": 10}));
        for i in 20..26 {
            let id = format!("d{i}");
            r.turns.push(json!({"role": "assistant", "content": "", "tool_calls": [{"id": id, "type": "function", "function": {"name": "read", "arguments": "{}"}}]}));
            r.turns.push(json!({"role": "tool", "tool_call_id": id, "content": big(&format!("S{i}"))}));
        }
        let ctx = Ctx::new(r.app.clone(), r.ctx.model.clone(), Default::default());
        assert_eq!(run(&ctx, &r.turns, Some(&agent), true).await, Outcome::Done);
        let all = r.turns.snapshot();
        assert_eq!(all.iter().filter(|t| is_marker(t)).count(), 2);
        let sent = r.script.lock().unwrap().1.clone();
        let asks: Vec<_> = sent.iter().filter(|b| b["stream"] != true).collect();
        assert!(asks[1]["messages"][1]["content"].as_str().unwrap().starts_with("Earlier summary:\nGoal"));
        let last = sent.last().unwrap()["messages"].as_array().unwrap();
        assert_eq!(last[3]["content"], "Fix the parser, then run the tests");
    }

    #[tokio::test]
    async fn a_summary_that_runs_past_its_limit_is_asked_again_for_fewer_words() {
        let r = rig4k(vec![&text_reply("one")]).await;
        let mut t = chat(5, 3500);
        t[0]["content"] = json!(format!("LONG-SUMMARY {}", big("Q1")));
        for x in t.into_iter().chain([user("Q6")]) {
            r.turns.push(x);
        }
        assert_eq!(run(&r.ctx, &r.turns, None, true).await, Outcome::Done);
        assert_eq!(r.turns.snapshot().iter().filter(|t| is_marker(t)).count(), 1);
        let sent = r.script.lock().unwrap().1.clone();
        let asks: Vec<_> = sent.iter().filter(|b| b["stream"] != true).collect();
        assert_eq!(asks.len(), 2);
        assert!(asks[0]["messages"][0]["content"].as_str().unwrap().contains("at most 200 words"));
        assert!(asks[1]["messages"][0]["content"].as_str().unwrap().contains("at most 100 words"));
    }

    #[tokio::test]
    async fn the_summary_is_asked_of_the_chat_itself_so_the_engines_cache_holds() {
        let r = rig4k(vec![&text_reply("fine")]).await;
        let f = r.app.work.add(r.dir.path().to_str().unwrap()).unwrap();
        let agent = crate::agents::work(&f, "box", false, &Default::default());
        for x in chat(5, 3400).into_iter().chain([user("Q6 now")]) {
            r.turns.push(x);
        }
        let expected = r.turns.read(|t| messages(t, Some(&agent)));
        assert_eq!(run(&r.ctx, &r.turns, Some(&agent), true).await, Outcome::Done);
        let sent = r.script.lock().unwrap().1.clone();
        let asks: Vec<_> = sent.iter().filter(|b| b["stream"] != true).collect();
        assert_eq!(asks.len(), 1);
        let m = asks[0]["messages"].as_array().unwrap();
        // the chat as the next round would send it, byte for byte, and one question after it
        assert_eq!(m[..m.len() - 1], expected[..]);
        assert_eq!(m.last().unwrap()["role"], "user");
        assert!(m.last().unwrap()["content"].as_str().unwrap().starts_with("Stop here and write a summary"));
        assert_eq!(asks[0]["tools"], json!(agent.tools));
        assert_eq!(
            asks[0]["tool_choice"], "auto",
            "the tool setup is what the chat sends, or the engine reads it all again"
        );
        let answer = asks[0]["max_tokens"].as_u64().unwrap();
        assert!((256..=500).contains(&answer), "what the context leaves after the chat and the question: {answer}");
        // after it the system prompt is untouched and the summary follows it
        let round = sent.iter().find(|b| b["stream"] == true).unwrap()["messages"].as_array().unwrap().clone();
        assert_eq!(round[0], expected[0]);
        assert_eq!(roles(&round[1..4]), ["user", "assistant", "user"]);
        assert!(round[1]["content"].as_str().unwrap().contains("fix the parser"));
    }
}

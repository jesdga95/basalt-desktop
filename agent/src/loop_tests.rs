//! The loop against a scripted model: tool-call parsing, approvals, stop, compaction, cut-off streams.
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::State;
use axum::response::IntoResponse;
use axum::routing::post;
use axum::Json;
use serde_json::{json, Value};

use crate::agents;
use crate::app::App;
use crate::model::{Endpoint, CUT_OFF};
use crate::paths::Paths;
use crate::runloop::{compact, messages, run, Ctx, Decision, Model, Outcome};
use crate::turns::Turns;

type Script = Arc<Mutex<(Vec<String>, Vec<Value>)>>;

/// A model that answers each request with the next scripted body (raw SSE text) and records the requests.
async fn fake_model(replies: Vec<&str>) -> (Endpoint, Script) {
    let script: Script = Arc::new(Mutex::new((replies.into_iter().rev().map(String::from).collect(), vec![])));
    async fn chat(State(s): State<Script>, Json(b): Json<Value>) -> impl IntoResponse {
        let mut g = s.lock().unwrap();
        g.1.push(b);
        let body = g.0.pop().unwrap_or_else(|| "data: [DONE]\n\n".into());
        ([("content-type", "text/event-stream")], body)
    }
    let app = axum::Router::new().route("/v1/chat/completions", post(chat)).with_state(script.clone());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (Endpoint { host: "127.0.0.1".into(), port, fingerprint: None, token: "t".into() }, script)
}

fn frame(v: Value) -> String {
    format!("data: {v}\n\n")
}

fn text_reply(text: &str) -> String {
    frame(json!({"choices": [{"delta": {"reasoning": "hm "}}]}))
        + &frame(json!({"choices": [{"delta": {"content": text}}]}))
        + &frame(
            json!({"choices": [{"delta": {}, "finish_reason": "stop"}], "usage": {"prompt_tokens": 100, "completion_tokens": 7}}),
        )
        + "data: [DONE]\n\n"
}

/// A reply that calls `name` with `args` for each of `calls`, the arguments split into fragments as OpenAI streams them.
fn call_reply(calls: &[(&str, &str, &str)]) -> String {
    let mut out = frame(json!({"choices": [{"delta": {"reasoning_content": "thinking"}}]}));
    for (i, (id, name, args)) in calls.iter().enumerate() {
        let mid = args.len() / 2;
        out += &frame(
            json!({"choices": [{"delta": {"tool_calls": [{"index": i, "id": id, "type": "function", "function": {"name": name, "arguments": ""}}]}}]}),
        );
        out += &frame(
            json!({"choices": [{"delta": {"tool_calls": [{"index": i, "function": {"arguments": &args[..mid]}}]}}]}),
        );
        out += &frame(
            json!({"choices": [{"delta": {"tool_calls": [{"index": i, "function": {"arguments": &args[mid..]}}]}}]}),
        );
    }
    out + &frame(
        json!({"choices": [{"delta": {}, "finish_reason": "tool_calls"}], "usage": {"prompt_tokens": 50, "completion_tokens": 3}}),
    ) + "data: [DONE]\n\n"
}

struct Rig {
    app: Arc<App>,
    ctx: Arc<Ctx>,
    turns: Arc<Turns>,
    dir: tempfile::TempDir,
    script: Script,
    _data: tempfile::TempDir,
}

async fn rig(replies: Vec<&str>) -> Rig {
    let (ep, script) = fake_model(replies).await;
    let data = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), "old\n").unwrap();
    let app = App::new(Paths::new(data.path().to_path_buf(), None), "box".into(), "tok".into()).unwrap();
    let model = Model { ep, name: "m".into(), think: true, big: false, max_context: 1000, tz_min: 0 };
    let ctx = Ctx::new(app.clone(), model);
    let turns = Turns::new(vec![json!({"role": "user", "content": "go"})], None);
    Rig { app, ctx, turns, dir, script, _data: data }
}

fn work_agent(r: &Rig) -> agents::Agent {
    let f = r.app.work.add(r.dir.path().to_str().unwrap()).unwrap();
    agents::work(&f, "box")
}

#[tokio::test]
async fn a_tool_round_then_an_answer() {
    let call = call_reply(&[("c1", "read", r#"{"path":"a.txt"}"#), ("c2", "list", "{}")]);
    let r = rig(vec![&call, &text_reply("done")]).await;
    let agent = work_agent(&r);
    assert_eq!(run(&r.ctx, &r.turns, Some(&agent), true).await, Outcome::Done);
    let t = r.turns.snapshot();
    let roles: Vec<&str> = t.iter().map(|x| x["role"].as_str().unwrap()).collect();
    assert_eq!(roles, ["user", "assistant", "tool", "tool", "assistant"]);
    assert_eq!(t[1]["reasoning"], "thinking");
    assert_eq!(t[1]["tool_calls"][0]["function"]["arguments"], r#"{"path":"a.txt"}"#);
    assert_eq!(t[2]["content"], "a.txt lines 1-1 of 1\n1\told");
    assert_eq!(t[2]["note"], "1 lines");
    assert!(t[3]["content"].as_str().unwrap().contains("a.txt"));
    assert_eq!(t[4]["content"], "done");
    assert_eq!(t[4]["reasoning"], "hm ");
    assert_eq!(t[4]["usage"], json!({"prompt": 100, "completion": 7}));
    assert!(t[4]["stats"].as_str().unwrap().ends_with("7 tokens"));
    let sent = r.script.lock().unwrap().1.clone();
    assert_eq!(sent[0]["stream_options"]["include_usage"], true);
    assert_eq!(sent[0]["chat_template_kwargs"]["enable_thinking"], true);
    assert_eq!(sent[0]["tools"].as_array().unwrap().len(), 6);
    // the second request carries the calls and both results, in order
    let m = sent[1]["messages"].as_array().unwrap();
    assert_eq!(
        m.iter().map(|x| x["role"].as_str().unwrap()).collect::<Vec<_>>(),
        ["system", "user", "assistant", "tool", "tool"]
    );
    assert_eq!((m[3]["tool_call_id"].as_str(), m[4]["tool_call_id"].as_str()), (Some("c1"), Some("c2")));
}

#[tokio::test]
async fn thinking_off_is_asked_for_in_both_fields() {
    let mut r = rig(vec![&text_reply("hi")]).await;
    r.ctx = Ctx::new(r.app.clone(), Model { think: false, ..r.ctx.model.clone() });
    run(&r.ctx, &r.turns, None, true).await;
    let b = r.script.lock().unwrap().1[0].clone();
    assert_eq!(
        (b["reasoning_effort"].as_str(), &b["chat_template_kwargs"]["enable_thinking"]),
        (Some("none"), &json!(false))
    );
    assert!(b.get("tools").is_none());
}

#[tokio::test]
async fn an_edit_waits_for_the_user_and_is_decided_once() {
    let edit = call_reply(&[("e1", "edit", r#"{"path":"a.txt","old":"old","new":"new"}"#)]);
    let r = rig(vec![&edit, &text_reply("ok")]).await;
    let agent = work_agent(&r);
    let (ctx, turns) = (r.ctx.clone(), r.turns.clone());
    let a2 = agent.clone();
    let task = tokio::spawn(async move { run(&ctx, &turns, Some(&a2), true).await });
    let id = loop {
        if let Some(id) = r.turns.snapshot().iter().find_map(|t| t["pending"]["id"].as_str().map(String::from)) {
            break id;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    assert_eq!(std::fs::read_to_string(r.dir.path().join("a.txt")).unwrap(), "old\n");
    assert!(r.ctx.decide(&id, Decision { yes: true, always: false }));
    assert!(!r.ctx.decide(&id, Decision { yes: true, always: false }));
    assert_eq!(task.await.unwrap(), Outcome::Done);
    assert_eq!(std::fs::read_to_string(r.dir.path().join("a.txt")).unwrap(), "new\n");
    let t = r.turns.snapshot();
    assert_eq!(t[2]["decided"], "approved");
    assert!(t[2].get("pending").is_none());
    assert_eq!(t[2]["content"], "Edited a.txt (+1 -1).");
}

#[tokio::test]
async fn stopping_denies_every_held_call_and_marks_the_turn_stopped() {
    let calls = call_reply(&[
        ("e1", "edit", r#"{"path":"a.txt","old":"old","new":"new"}"#),
        ("r1", "run", r#"{"command":"echo hi > ran.txt"}"#),
    ]);
    let r = rig(vec![&calls]).await;
    let agent = work_agent(&r);
    let (ctx, turns) = (r.ctx.clone(), r.turns.clone());
    let task = tokio::spawn(async move { run(&ctx, &turns, Some(&agent), true).await });
    while !r.turns.snapshot().iter().any(|t| t["pending"].is_object()) {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    r.ctx.stop();
    assert_eq!(task.await.unwrap(), Outcome::Stopped);
    let t = r.turns.snapshot();
    // the edit was denied, and the command (held after it) never ran; every call id has a result
    assert_eq!(t[2]["content"], "The user denied this edit.");
    assert_eq!(t[3]["tool_call_id"], "r1");
    assert_eq!(t[3]["content"], "The user denied this command.");
    assert_eq!(t.last().unwrap()["stopped"], true);
    assert!(!r.dir.path().join("ran.txt").exists());
    assert_eq!(std::fs::read_to_string(r.dir.path().join("a.txt")).unwrap(), "old\n");
}

#[tokio::test]
async fn a_stream_without_done_is_a_cut_off_reply() {
    let cut = frame(json!({"choices": [{"delta": {"content": "par"}}]}));
    let r = rig(vec![&cut]).await;
    assert_eq!(run(&r.ctx, &r.turns, None, true).await, Outcome::Stopped);
    let t = r.turns.snapshot();
    assert_eq!((t[1]["content"].as_str(), t[1]["error"].as_str()), (Some("par"), Some(CUT_OFF)));
}

#[tokio::test]
async fn the_budget_ends_with_a_last_round_without_tools() {
    let again = call_reply(&[("x", "list", "{}")]);
    let r = rig(vec![&again, &again, &again]).await;
    let mut agent = work_agent(&r);
    agent.max_rounds = 1;
    assert_eq!(run(&r.ctx, &r.turns, Some(&agent), true).await, Outcome::Capped);
    let sent = r.script.lock().unwrap().1.clone();
    assert_eq!(sent.len(), 2);
    assert!(sent[1].get("tools").is_none());
    assert_eq!(sent[1]["messages"].as_array().unwrap().last().unwrap()["content"], agent.last_round);
    assert!(r.turns.snapshot().last().unwrap()["error"].as_str().unwrap().contains("kept calling tools"));
}

#[tokio::test]
async fn a_helper_runs_on_its_own_turns_and_answers_the_task() {
    let ask = call_reply(&[("t1", "task", r#"{"task":"find old"}"#)]);
    let help = call_reply(&[("h1", "search", r#"{"query":"old"}"#)]);
    let r = rig(vec![&ask, &help, &text_reply("found in a.txt"), &text_reply("final")]).await;
    let agent = work_agent(&r);
    assert_eq!(run(&r.ctx, &r.turns, Some(&agent), true).await, Outcome::Done);
    let t = r.turns.snapshot();
    assert_eq!(t[2]["content"], "found in a.txt");
    assert_eq!(t[2]["note"], "1 step");
    assert_eq!(t.len(), 4);
    let sent = r.script.lock().unwrap().1.clone();
    // the helper sees read-only tools and its own prompt
    assert_eq!(sent[1]["tools"].as_array().unwrap().len(), 3);
    assert!(sent[1]["messages"][0]["content"].as_str().unwrap().starts_with("You help a coding assistant"));
}

#[test]
fn a_call_without_all_its_results_goes_as_plain_text() {
    let agent = agents::salty();
    let call = |id: &str| json!({"id": id, "type": "function", "function": {"name": "live_state", "arguments": "{}"}});
    let turns = vec![
        json!({"role": "user", "content": "q"}),
        json!({"role": "assistant", "content": "", "tool_calls": [call("a"), call("b")]}),
        json!({"role": "tool", "tool_call_id": "a", "content": "ra"}),
        json!({"role": "user", "content": "again"}),
    ];
    let m = messages(&turns, Some(&agent));
    assert_eq!(m.iter().map(|x| x["role"].as_str().unwrap()).collect::<Vec<_>>(), ["system", "user", "user"]);
    let both = [&turns[..3], &[json!({"role": "tool", "tool_call_id": "b", "content": "rb"})]].concat();
    assert_eq!(messages(&both, Some(&agent)).len(), 5);
    // plain chat sends no tool turns at all
    assert_eq!(messages(&both, None).len(), 1);
}

#[tokio::test]
async fn compaction_shortens_old_results_once_the_context_fills() {
    let long = "x".repeat(2000);
    let turns = Turns::new(
        vec![
            json!({"role": "user", "content": "q1"}),
            json!({"role": "assistant", "content": "", "usage": {"prompt": 900, "completion": 10}}),
            json!({"role": "tool", "tool_call_id": "a", "content": long}),
            json!({"role": "user", "content": "q2"}),
            json!({"role": "tool", "tool_call_id": "b", "content": long}),
        ],
        None,
    );
    assert_eq!(compact(&turns, 10_000), 0);
    assert_eq!(compact(&turns, 1000), 1);
    let t = turns.snapshot();
    assert_eq!(t[2]["compacted"], true);
    assert!(t[2]["content"].as_str().unwrap().ends_with("call the tool again for the rest]"));
    assert_eq!(t[4]["content"].as_str().unwrap().len(), 2000);
    assert_eq!(compact(&turns, 1000), 0);
}

//! A stand-in for the Basalt engine, for the end-to-end tests that run without a GPU: `basalt serve --config C
//! --api-key-file K --host H --port P`. It reports one loaded model and answers chat completions by the markers in the
//! last question: [slow], [cut], [diff], [create], [edit], [run], [reads], [task], [salty], [code]; anything else gets a short
//! greeting. A request without streaming that asks for a commit message gets one.
use std::convert::Infallible;
use std::time::Duration;

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{header, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::stream;
use serde_json::{json, Value};

#[derive(Clone)]
struct Key(String);

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |n: &str| args.iter().position(|a| a == n).and_then(|i| args.get(i + 1)).cloned().unwrap_or_default();
    let key = std::fs::read_to_string(arg("--api-key-file")).unwrap_or_default().trim().to_string();
    let app = Router::new()
        .route("/health", get(|| async { Json(json!({"status": "ok", "images": false})) }))
        .route("/api/state/stream", get(state))
        .route(
            "/api/salty/config",
            get(|| async {
                Json(json!({"config": {"models": []}, "config_path": "fake.json", "command_line": ["serve"]}))
            }),
        )
        .route("/v1/chat/completions", post(chat))
        .layer(middleware::from_fn_with_state(Key(key), guard))
        .with_state(());
    let l = tokio::net::TcpListener::bind(format!("{}:{}", arg("--host"), arg("--port"))).await.expect("bind");
    axum::serve(l, app).await.expect("serve");
}

async fn guard(State(Key(k)): State<Key>, req: Request, next: Next) -> Response {
    let ok = req.headers().get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()) == Some(&format!("Bearer {k}"));
    if ok {
        next.run(req).await
    } else {
        (StatusCode::UNAUTHORIZED, Json(json!({"error": {"message": "bad key"}}))).into_response()
    }
}

fn frame() -> Value {
    json!({"engine": {"model": "fake", "version": "fake", "max_context": 8192}, "live": {"state": "idle", "slots": {"total": 1, "active": 0}, "tok_s": 0},
           "models": [{"id": "fake", "status": {"value": "loaded"}}], "slots": [{"is_processing": false}], "requests": []})
}

async fn state() -> Response {
    let s = stream::unfold(true, |first| async move {
        if !first {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        Some((Ok::<_, Infallible>(format!("data: {}\n\n", frame())), false))
    });
    ([(header::CONTENT_TYPE, "text/event-stream")], Body::from_stream(s)).into_response()
}

fn text_of(m: &Value) -> String {
    match &m["content"] {
        Value::String(s) => s.clone(),
        Value::Array(p) => p.iter().filter_map(|x| x["text"].as_str()).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

/// What the model does this round: words to say, or calls to make.
enum Step {
    Say { words: Vec<String>, delay: u64, cut: bool },
    Call(Vec<(&'static str, String)>),
}

fn decide(b: &Value) -> Step {
    let msgs = b["messages"].as_array().cloned().unwrap_or_default();
    let last = msgs.last().cloned().unwrap_or(Value::Null);
    let tools = b["tools"].as_array().map_or(0, Vec::len);
    let say = |t: &str| Step::Say { words: t.split_inclusive(' ').map(String::from).collect(), delay: 30, cut: false };
    let system = msgs.first().map(text_of).unwrap_or_default();
    if system.starts_with("You help a coding assistant") {
        return if last["role"] == "tool" {
            say("The helper found greet.txt.")
        } else {
            Step::Call(vec![("search", json!({"query": "Hello"}).to_string())])
        };
    }
    let q = msgs.iter().rev().find(|m| m["role"] == "user").map(text_of).unwrap_or_default();
    if tools > 0 && q.contains("[code]") {
        // a small coding task in rounds: search, read, edit, run the tests, then answer
        let done = msgs.iter().rev().take_while(|m| m["role"] != "user").filter(|m| m["role"] == "tool").count();
        let test = "for t in loads_name loads_greeting greets; do echo \"test $t ... ok\"; sleep 0.3; done; echo 'test result: ok. 3 passed; 0 failed'";
        return match done {
            0 => Step::Call(vec![("search", json!({"query": "Hello"}).to_string())]),
            1 => Step::Call(vec![("read", json!({"path": "greet.txt"}).to_string())]),
            2 => Step::Call(vec![("edit", json!({"path": "greet.txt", "old": "Hello", "new": "Hi"}).to_string())]),
            3 => Step::Call(vec![("run", json!({"command": test}).to_string())]),
            _ => say("Done. greet.txt now says Hi, and the 3 tests pass."),
        };
    }
    if last["role"] == "tool" {
        return say("All done.");
    }
    if tools > 0 && q.contains("[create]") {
        // a model that writes a whole new file calls edit with no text to replace
        return Step::Call(vec![("edit", json!({"path": "fresh.txt", "old": "", "new": "fresh\n"}).to_string())]);
    }
    if q.contains("[diff]") {
        return say("Here is the change:\n\n```diff\n-old line\n+new line\n```\n\nDone.");
    }
    if tools > 0 && q.contains("[edit]") {
        return Step::Call(vec![("edit", json!({"path": "greet.txt", "old": "Hello", "new": "Hi"}).to_string())]);
    }
    if tools > 0 && q.contains("[run]") {
        return Step::Call(vec![("run", json!({"command": "echo ran > ran.txt"}).to_string())]);
    }
    if tools > 0 && q.contains("[reads]") {
        return Step::Call(vec![("read", json!({"path": "greet.txt"}).to_string()), ("list", "{}".into())]);
    }
    if tools > 0 && q.contains("[task]") {
        return Step::Call(vec![("task", json!({"task": "find Hello"}).to_string())]);
    }
    if tools > 0 && q.contains("[salty]") {
        return Step::Call(vec![("live_state", "{}".into())]);
    }
    if q.contains("[slow]") {
        return Step::Say { words: (0..300).map(|i| format!("w{i} ")).collect(), delay: 100, cut: false };
    }
    if q.contains("[cut]") {
        return Step::Say { words: (0..40).map(|i| format!("w{i} ")).collect(), delay: 50, cut: true };
    }
    say("Hello from the fake engine.")
}

async fn chat(Json(b): Json<Value>) -> Response {
    if b["stream"] != true {
        let commit = b["messages"][0]["content"].as_str().is_some_and(|s| s.contains("commit message"));
        let text = if commit { "Say Hi instead of Hello in greet.txt" } else { "Fake engine greeting" };
        return Json(json!({"choices": [{"message": {"role": "assistant", "content": text}}]})).into_response();
    }
    let prompt: usize = b["messages"].as_array().map_or(0, |m| m.iter().map(|x| text_of(x).len()).sum()) / 4;
    let chunk = |d: Value| format!("data: {}\n\n", json!({"choices": [{"delta": d}]}));
    let mut items: Vec<(u64, Option<String>)> = vec![(0, Some(chunk(json!({"reasoning_content": "Let me think. "}))))];
    match decide(&b) {
        Step::Say { words, delay, cut } => {
            let n = words.len();
            for w in words {
                items.push((delay, Some(chunk(json!({"content": w})))));
            }
            if cut {
                items.push((delay, None));
            } else {
                items.push((0, Some(format!("data: {}\n\n", json!({"choices": [{"delta": {}, "finish_reason": "stop"}], "usage": {"prompt_tokens": prompt, "completion_tokens": n}})))));
                items.push((0, Some("data: [DONE]\n\n".into())));
            }
        }
        Step::Call(calls) => {
            // ids differ from round to round, as a real engine's do
            let round = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
            for (i, (name, args)) in calls.iter().enumerate() {
                let id = format!("call_{round}_{i}");
                items.push((10, Some(chunk(json!({"tool_calls": [{"index": i, "id": id, "type": "function", "function": {"name": name, "arguments": ""}}]})))));
                let mid = args.len() / 2;
                items.push((
                    10,
                    Some(chunk(json!({"tool_calls": [{"index": i, "function": {"arguments": &args[..mid]}}]}))),
                ));
                items.push((
                    10,
                    Some(chunk(json!({"tool_calls": [{"index": i, "function": {"arguments": &args[mid..]}}]}))),
                ));
            }
            items.push((0, Some(format!("data: {}\n\n", json!({"choices": [{"delta": {}, "finish_reason": "tool_calls"}], "usage": {"prompt_tokens": prompt, "completion_tokens": 5}})))));
            items.push((0, Some("data: [DONE]\n\n".into())));
        }
    }
    let s = stream::unfold(items.into_iter(), |mut it| async move {
        let (delay, data) = it.next()?;
        tokio::time::sleep(Duration::from_millis(delay)).await;
        // a missing frame is a dropped connection
        Some((data.ok_or_else(|| std::io::Error::other("the engine went away")), it))
    });
    ([(header::CONTENT_TYPE, "text/event-stream")], Body::from_stream(s)).into_response()
}

//! OpenAI-style localhost HTTP server: /health, /v1/models, /v1/chat/completions (SSE streaming, tools).
use crate::chat::{self, Delta, StreamSplitter};
use crate::engine::{Engine, Event, Job};
use crate::sampler::Sampling;
use axum::extract::{Request, State};
use axum::http::{header, StatusCode};
use axum::middleware::{self, Next};
use axum::response::sse::{Event as Sse, KeepAlive, Sse as SseResp};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::stream::{self, Stream};
use serde_json::{json, Value};
use std::convert::Infallible;
use std::sync::Arc;

pub struct App {
    pub engine: Engine,
    pub token: String,
    pub model_name: String,
    pub ctx: usize,
    pub counter: std::sync::atomic::AtomicU64,
}

pub fn router(app: Arc<App>) -> Router {
    let v1 = Router::new()
        .route("/v1/models", get(models))
        .route("/v1/chat/completions", post(chat_completions))
        .layer(middleware::from_fn_with_state(app.clone(), auth));
    Router::new().route("/health", get(|| async { Json(json!({"status": "ok"})) })).merge(v1).with_state(app)
}

async fn auth(State(app): State<Arc<App>>, req: Request, next: Next) -> Response {
    let ok = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .is_some_and(|t| ct_eq(t.as_bytes(), app.token.as_bytes()));
    if ok {
        next.run(req).await
    } else {
        err(StatusCode::UNAUTHORIZED, "invalid or missing bearer token")
    }
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn err(code: StatusCode, msg: &str) -> Response {
    (code, Json(json!({"error": {"message": msg, "type": "invalid_request_error"}}))).into_response()
}

async fn models(State(app): State<Arc<App>>) -> Json<Value> {
    Json(json!({"object": "list", "data": [{"id": app.model_name, "object": "model", "owned_by": "basalt"}]}))
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

async fn chat_completions(State(app): State<Arc<App>>, body: axum::body::Bytes) -> Response {
    let Ok(req) = serde_json::from_slice::<Value>(&body) else {
        return err(StatusCode::BAD_REQUEST, "invalid JSON body");
    };
    let Some(messages) = req["messages"].as_array() else {
        return err(StatusCode::BAD_REQUEST, "messages is required");
    };
    let tools: Vec<Value> =
        if req["tool_choice"] == "none" { vec![] } else { req["tools"].as_array().cloned().unwrap_or_default() };
    let thinking =
        req["chat_template_kwargs"]["enable_thinking"].as_bool().or(req["enable_thinking"].as_bool()).unwrap_or(true);
    let prompt = chat::render_prompt(messages, &tools, thinking);
    let mut sampling = Sampling::default();
    if let Some(t) = req["temperature"].as_f64() {
        sampling.temperature = t as f32;
    }
    if let Some(t) = req["top_p"].as_f64() {
        sampling.top_p = t as f32;
    }
    if let Some(t) = req["top_k"].as_u64() {
        sampling.top_k = t as usize;
    }
    if let Some(t) = req["repeat_penalty"].as_f64() {
        sampling.repeat_penalty = t as f32;
    }
    if let Some(t) = req["seed"].as_u64() {
        sampling.seed = t;
    }
    let max_tokens =
        req["max_completion_tokens"].as_u64().or(req["max_tokens"].as_u64()).map_or(app.ctx / 2, |v| v as usize);
    let stop: Vec<String> = match &req["stop"] {
        Value::String(s) => vec![s.clone()],
        Value::Array(a) => a.iter().filter_map(|v| v.as_str().map(String::from)).collect(),
        _ => vec![],
    };
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    if app.engine.tx.send(Job { prompt, sampling, max_tokens, stop, events: tx }).is_err() {
        return err(StatusCode::INTERNAL_SERVER_ERROR, "engine stopped");
    }
    let id = format!("chatcmpl-{}", app.counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    let model = app.model_name.clone();
    if req["stream"].as_bool().unwrap_or(false) {
        let usage = req["stream_options"]["include_usage"].as_bool().unwrap_or(false);
        return stream_response(rx, id, model, thinking, tools, usage).into_response();
    }
    // non-streaming: collect
    let mut rx = rx;
    let mut text = String::new();
    while let Some(ev) = rx.recv().await {
        match ev {
            Event::Text(t) => text += &t,
            Event::Error(e) => return err(StatusCode::INTERNAL_SERVER_ERROR, &e),
            Event::Done { finish, prompt_tokens, completion_tokens, cached_tokens, prompt_ms, decode_ms } => {
                let p = chat::parse_output(&text, thinking, &tools);
                let calls: Vec<Value> = p
                    .tool_calls
                    .iter()
                    .enumerate()
                    .map(|(i, c)| chat::tool_call_json(c, &format!("call_{id}_{i}"), None))
                    .collect();
                let mut msg = json!({"role": "assistant", "content": if p.content.is_empty() && !calls.is_empty() { Value::Null } else { json!(p.content) }});
                if let Some(r) = p.reasoning {
                    msg["reasoning_content"] = json!(r);
                }
                if !calls.is_empty() {
                    msg["tool_calls"] = json!(calls);
                }
                let fr = if calls.is_empty() { finish } else { "tool_calls" };
                return Json(json!({
                    "id": id, "object": "chat.completion", "created": now(), "model": model,
                    "choices": [{"index": 0, "message": msg, "finish_reason": fr}],
                    "usage": {"prompt_tokens": prompt_tokens, "completion_tokens": completion_tokens, "total_tokens": prompt_tokens + completion_tokens,
                              "prompt_tokens_details": {"cached_tokens": cached_tokens}},
                    "timings": {"prompt_ms": prompt_ms, "predict_ms": decode_ms},
                })).into_response();
            }
        }
    }
    err(StatusCode::INTERNAL_SERVER_ERROR, "engine dropped the request")
}

fn chunk(id: &str, model: &str, delta: Value, finish: Option<&str>) -> Sse {
    Sse::default().data(
        json!({"id": id, "object": "chat.completion.chunk", "created": now(), "model": model,
        "choices": [{"index": 0, "delta": delta, "finish_reason": finish}]})
        .to_string(),
    )
}

fn stream_response(
    rx: tokio::sync::mpsc::UnboundedReceiver<Event>,
    id: String,
    model: String,
    thinking: bool,
    tools: Vec<Value>,
    usage: bool,
) -> SseResp<impl Stream<Item = Result<Sse, Infallible>>> {
    struct S {
        rx: tokio::sync::mpsc::UnboundedReceiver<Event>,
        split: StreamSplitter,
        queue: std::collections::VecDeque<Sse>,
        started: bool,
        done: bool,
    }
    let st = S { rx, split: StreamSplitter::new(thinking), queue: Default::default(), started: false, done: false };
    let s = stream::unfold((st, id, model, tools), move |(mut st, id, model, tools)| async move {
        loop {
            if let Some(e) = st.queue.pop_front() {
                return Some((Ok(e), (st, id, model, tools)));
            }
            if st.done {
                return None;
            }
            if !st.started {
                st.started = true;
                st.queue.push_back(chunk(&id, &model, json!({"role": "assistant", "content": ""}), None));
                continue;
            }
            match st.rx.recv().await {
                Some(Event::Text(t)) => {
                    for d in st.split.push(&t, false) {
                        st.queue.push_back(delta_chunk(&id, &model, d));
                    }
                }
                Some(Event::Error(e)) => {
                    st.queue.push_back(Sse::default().data(json!({"error": {"message": e}}).to_string()));
                    st.queue.push_back(Sse::default().data("[DONE]"));
                    st.done = true;
                }
                Some(Event::Done { finish, prompt_tokens, completion_tokens, cached_tokens, .. }) => {
                    for d in st.split.push("", true) {
                        st.queue.push_back(delta_chunk(&id, &model, d));
                    }
                    let calls = chat::parse_output(&st.split.tool_text, false, &tools).tool_calls;
                    for (i, c) in calls.iter().enumerate() {
                        st.queue.push_back(chunk(
                            &id,
                            &model,
                            json!({"tool_calls": [chat::tool_call_json(c, &format!("call_{id}_{i}"), Some(i))]}),
                            None,
                        ));
                    }
                    st.queue.push_back(chunk(
                        &id,
                        &model,
                        json!({}),
                        Some(if calls.is_empty() { finish } else { "tool_calls" }),
                    ));
                    if usage {
                        st.queue.push_back(Sse::default().data(json!({"id": id, "object": "chat.completion.chunk", "created": now(), "model": model, "choices": [],
                            "usage": {"prompt_tokens": prompt_tokens, "completion_tokens": completion_tokens, "total_tokens": prompt_tokens + completion_tokens,
                                      "prompt_tokens_details": {"cached_tokens": cached_tokens}}}).to_string()));
                    }
                    st.queue.push_back(Sse::default().data("[DONE]"));
                    st.done = true;
                }
                None => return None,
            }
        }
    });
    SseResp::new(s).keep_alive(KeepAlive::default())
}

fn delta_chunk(id: &str, model: &str, d: Delta) -> Sse {
    match d {
        Delta::Reasoning(t) => chunk(id, model, json!({"reasoning_content": t}), None),
        Delta::Content(t) => chunk(id, model, json!({"content": t}), None),
    }
}

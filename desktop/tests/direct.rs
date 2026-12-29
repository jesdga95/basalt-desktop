//! A CLI server shared with Desktop. Exercise the bundled Agent without a Manager or GPU.
mod support;
use axum::{Json, Router, extract::Request, http::StatusCode, response::IntoResponse};
use basalt_desktop::{host::Session, state::*};
use serde_json::{Value, json};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use support::Memory;

#[track_caller]
fn drive(rt: &tokio::runtime::Runtime, host: &Session, state: &mut State, done: impl Fn(&State) -> bool) {
    let step = std::panic::Location::caller();
    rt.block_on(async {
        tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                for req in std::mem::take(&mut state.outbox) {
                    let channel = text(&req["channel"]);
                    assert!(!channel.starts_with("manager:") && channel != "pair:local", "{channel}");
                    if channel == "pair:gpu" {
                        state.receive(json!({"id":req["id"],"reply":{"ok":true,"value":true}}));
                    } else if channel == "machines:discover" {
                        state.receive(json!({"id":req["id"],"reply":{"ok":true,"value":[]}}));
                    } else {
                        host.requests.send(req).await.unwrap();
                    }
                }
                if done(state) {
                    return;
                }
                assert!(state.error.is_empty(), "{}", state.error);
                if state.outbox.is_empty() {
                    state.receive(host.events.recv().await.unwrap());
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("direct chat timed out at {step} on {:?}", state.page))
    })
}

#[test]
fn direct_chat_discovers_streams_and_reopens_without_a_manager() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    for key in ["", "fixture-key"] {
        let requests = Arc::new(Mutex::new(Vec::new()));
        let online = Arc::new(AtomicBool::new(true));
        let available = online.clone();
        let seen = requests.clone();
        let service = Router::new().fallback(move |req: Request| {
            let seen = seen.clone();
            let online = available.load(Ordering::Relaxed);
            async move {
                let path = req.uri().path().to_owned();
                let expected = (!key.is_empty()).then(|| format!("Bearer {key}"));
                let auth = req.headers().get("authorization").map(|h| h.to_str().unwrap().to_owned());
                seen.lock().unwrap().push(path.clone());
                if auth != expected {
                    return StatusCode::UNAUTHORIZED.into_response();
                }
                if !online {
                    return StatusCode::SERVICE_UNAVAILABLE.into_response();
                }
                match path.as_str() {
                    "/v1/models" => {
                        Json(json!({"data":[{"id":"first"},{"id":"chosen","context_length":8192}]})).into_response()
                    }
                    "/v1/chat/completions" => {
                        let bytes = axum::body::to_bytes(req.into_body(), 1024 * 1024).await.unwrap();
                        let body: Value = serde_json::from_slice(&bytes).unwrap();
                        if body["stream"] != true {
                            return Json(json!({"choices":[{"message":{"content":"Fixture title"}}]})).into_response();
                        }
                        assert_eq!(body["model"], "chosen");
                        let delta = json!({"choices":[{"delta":{"content":"Direct reply"},"finish_reason":"stop"}]});
                        ([("content-type", "text/event-stream")], format!("data: {delta}\n\ndata: [DONE]\n\n"))
                            .into_response()
                    }
                    _ => StatusCode::NOT_FOUND.into_response(),
                }
            }
        });
        let listener = rt.block_on(tokio::net::TcpListener::bind("127.0.0.1:0")).unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let server = rt.spawn(async move { axum::serve(listener, service).await.unwrap() });
        let profile = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let keys = Memory::default();
        let start = || Session::start(profile.path().into(), Box::new(keys.clone())).unwrap();
        let host = start();
        let mut s = State::default();
        s.begin();
        drive(&rt, &host, &mut s, |s| s.page == Page::Machines && s.setup.found.is_array());
        s.go(Page::Direct);
        s.fields.insert("api-address", format!("{address}/v1"));
        s.fields.insert("api-key", "wrong".into());
        s.advance();
        drive(&rt, &host, &mut s, |s| !s.error.is_empty());
        assert!(s.error.contains("API key"));
        assert!(!profile.path().join("paired-machines.json").exists());
        s.fields.insert("api-key", key.into());
        s.advance();
        drive(&rt, &host, &mut s, |s| s.model() == "first" && !s.folders.is_null());
        assert_eq!(s.page, Page::Chat);
        assert!(s.field("api-key").is_empty());
        let saved = std::fs::read_to_string(profile.path().join("paired-machines.json")).unwrap();
        assert!(!saved.contains("fixture-key") && !saved.contains("\"token\""));
        s.add_project(project.path().to_str().unwrap().into());
        drive(&rt, &host, &mut s, |s| !s.chat.folder.is_null());
        s.pick_model("chosen");
        s.fields.insert("message", "Say hello".into());
        s.send(false);
        drive(&rt, &host, &mut s, |s| !s.chat.streaming && s.chat.turns.iter().any(|v| v["content"] == "Direct reply"));
        if !key.is_empty() {
            online.store(false, Ordering::Relaxed);
            drive(&rt, &host, &mut s, |s| !s.connected);
            assert!(s.error.contains("503"));
            assert!(s.chat_model().is_empty());
            s.error.clear();
            online.store(true, Ordering::Relaxed);
            drive(&rt, &host, &mut s, |s| s.connected);
            assert_eq!(s.chat_model(), "chosen");
        }
        drop(host);
        let host = start();
        let mut s = State::default();
        s.begin();
        drive(&rt, &host, &mut s, |s| s.direct() && s.connected);
        s.go(Page::Settings);
        let id = text(&s.machine["id"]).to_owned();
        s.forget_machine(&id);
        drive(&rt, &host, &mut s, |s| s.machine.is_null() && s.page == Page::Machines);
        let saved = std::fs::read_to_string(profile.path().join("paired-machines.json")).unwrap();
        assert!(!saved.contains(&address));
        drop(host);
        assert!(!profile.path().join("manager.log").exists());
        assert!(
            requests.lock().unwrap().iter().all(|path| matches!(path.as_str(), "/v1/models" | "/v1/chat/completions"))
        );
        server.abort();
    }
}

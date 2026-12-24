//! Closing the app while a command is running must stop its children and leave the approval in the chat.
#![cfg(unix)]

use std::process::Stdio;
use std::time::Duration;

use axum::{routing::post, Router};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::time::{sleep, timeout};

#[tokio::test]
async fn closing_stdin_stops_an_approved_command() {
    timeout(Duration::from_secs(15), quit(false)).await.unwrap();
}

#[tokio::test]
async fn sigterm_stops_an_approved_command_even_with_stdin_open() {
    timeout(Duration::from_secs(15), quit(true)).await.unwrap();
}

async fn quit(signal: bool) {
    basalt_common::fetch::install_tls_provider();
    let data = tempfile::tempdir().unwrap();
    let folder = tempfile::tempdir().unwrap();
    let command = "sh -c 'trap \"touch ended; exit\" TERM; sleep 15 & touch started; wait'; echo done";
    let args = json!({"command":command}).to_string();
    let call = json!({"index":0,"type":"function","id":"c1","function":{"name":"run","arguments":args}});
    let frame = json!({"choices":[{"delta":{"tool_calls":[call]},"finish_reason":"tool_calls"}]});
    let mock =
        Router::new().route(
            "/v1/chat/completions",
            post(move || async move {
                ([("content-type", "text/event-stream")], format!("data: {frame}\n\ndata: [DONE]\n\n"))
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, mock).await.unwrap() });
    let mut agent = tokio::process::Command::new(env!("CARGO_BIN_EXE_basalt-agent"))
        .arg("--stop-with-stdin")
        .arg("--data-dir")
        .arg(data.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut input = agent.stdin.take();
    let hello = BufReader::new(agent.stdout.take().unwrap()).lines().next_line().await.unwrap().unwrap();
    let info: Value = serde_json::from_str(&hello).unwrap();
    let token = std::fs::read_to_string(info["token_file"].as_str().unwrap()).unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let chats = format!("http://127.0.0.1:{}/a/v1/chats", info["agent_port"]);
    let create = json!({"title":"test","folder":{"path":folder.path()}});
    let chat: Value = client
        .post(&chats)
        .bearer_auth(&token)
        .json(&create)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = chat["id"].as_str().unwrap();
    let url = format!("{chats}/{id}");
    let send = json!({"agent":"work","text":"test","model":"demo","max_context":8192,
        "endpoint":{"host":"127.0.0.1","port":port,"token":"test"}});
    client
        .post(format!("{url}/send"))
        .bearer_auth(&token)
        .json(&send)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let pending = loop {
        let v: Value = client.get(&url).bearer_auth(&token).send().await.unwrap().json().await.unwrap();
        if let Some(id) = v["turns"][2]["pending"]["id"].as_str() {
            break id.to_string();
        }
        assert_eq!(v["streaming"], true, "{v}");
        sleep(Duration::from_millis(20)).await;
    };
    client
        .post(format!("{url}/decide"))
        .bearer_auth(&token)
        .json(&json!({"id":pending,"approve":true}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    while !folder.path().join("started").exists() {
        sleep(Duration::from_millis(20)).await;
    }
    let saved = || -> Value {
        serde_json::from_slice(&std::fs::read(data.path().join(format!("chats/{id}.json"))).unwrap()).unwrap()
    };
    assert_eq!(saved()["turns"][2]["decided"], "approved");
    if signal {
        assert!(std::process::Command::new("kill")
            .args(["-TERM", &agent.id().unwrap().to_string()])
            .status()
            .unwrap()
            .success());
    } else {
        drop(input.take());
    }
    assert!(agent.wait().await.unwrap().success());
    assert!(folder.path().join("ended").exists());
    let turns = &saved()["turns"];
    assert_eq!(turns[2]["command"], command);
    assert_eq!(turns[2]["decided"], "approved");
    assert_eq!(turns[3]["stopped"], true, "{turns}");
}

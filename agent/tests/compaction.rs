//! A long chat against the fake engine: the agent summarizes the older turns when the context is nearly full, the
//! chat file keeps every message, and the next request is smaller.
#![cfg(unix)]

use std::process::Stdio;
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::time::{sleep, timeout};

const CONTEXT: u64 = 2000;

#[tokio::test]
async fn a_chat_that_fills_the_context_is_summarized_and_goes_on() {
    timeout(Duration::from_secs(90), long_chat(false)).await.unwrap();
}

#[tokio::test]
async fn one_question_with_many_tool_rounds_is_summarized_between_rounds_and_finishes() {
    timeout(Duration::from_secs(90), long_chat(true)).await.unwrap();
}

/// The fake engine, built once for both tests: a second build puts its file in place again, and macOS kills an engine
/// started from the one before.
fn fake_engine() -> &'static std::path::Path {
    static BUILT: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    BUILT.get_or_init(build_fake_engine)
}

fn build_fake_engine() -> std::path::PathBuf {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let target = std::path::Path::new(env!("CARGO_BIN_EXE_basalt-agent")).parent().unwrap().to_path_buf();
    let status = std::process::Command::new(cargo)
        .args(["build", "-q", "-p", "basalt-fake-engine"])
        .env("CARGO_TARGET_DIR", target.parent().unwrap())
        .status()
        .unwrap();
    assert!(status.success());
    target.join("basalt")
}

async fn long_chat(sweep: bool) {
    basalt_common::fetch::install_tls_provider();
    let data = tempfile::tempdir().unwrap();
    let config = data.path().join("config.json");
    std::fs::write(&config, json!({"models": [{"alias": "fake", "model": "/m/fake.basalt"}]}).to_string()).unwrap();
    let folder = tempfile::tempdir().unwrap();
    let line = format!("{}\n", "lorem ipsum dolor sit amet ".repeat(4));
    std::fs::write(folder.path().join("big.txt"), line.repeat(9)).unwrap();
    let port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let mut engine = tokio::process::Command::new(fake_engine())
        .args(["serve", "--config"])
        .arg(&config)
        .args(["--host", "127.0.0.1", "--port", &port.to_string()])
        .stdout(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut agent = tokio::process::Command::new(env!("CARGO_BIN_EXE_basalt-agent"))
        .arg("--stop-with-stdin")
        .arg("--data-dir")
        .arg(data.path().join("agent"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let _input = agent.stdin.take();
    let hello = BufReader::new(agent.stdout.take().unwrap()).lines().next_line().await.unwrap().unwrap();
    let info: Value = serde_json::from_str(&hello).unwrap();
    let token = std::fs::read_to_string(info["token_file"].as_str().unwrap()).unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    while client.get(format!("http://127.0.0.1:{port}/health")).send().await.is_err() {
        if let Some(status) = engine.try_wait().unwrap() {
            panic!("the fake engine ended before it answered: {status}");
        }
        sleep(Duration::from_millis(50)).await;
    }
    let chats = format!("http://127.0.0.1:{}/a/v1/chats", info["agent_port"]);
    let chat: Value = client
        .post(&chats)
        .bearer_auth(&token)
        .json(&json!({"title": "long", "folder": {"path": folder.path()}}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = chat["id"].as_str().unwrap().to_string();
    let url = format!("{chats}/{id}");
    let ask = |n: usize| {
        let (client, token, url) = (client.clone(), token.clone(), url.clone());
        async move {
            let text = format!("Question {n}: {}", "lorem ipsum dolor sit amet ".repeat(55));
            let send = json!({"agent": "none", "text": text, "model": "fake", "max_context": CONTEXT,
                "endpoint": {"host": "127.0.0.1", "port": port, "token": "test"}});
            client
                .post(format!("{url}/send"))
                .bearer_auth(&token)
                .json(&send)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap();
            loop {
                sleep(Duration::from_millis(100)).await;
                let v: Value = client.get(&url).bearer_auth(&token).send().await.unwrap().json().await.unwrap();
                if v["streaming"] == false {
                    return v["turns"].as_array().unwrap().clone();
                }
            }
        }
    };
    if sweep {
        return sweep_once(&client, &token, &url, &id, port, data.path()).await;
    }
    let prompt = |turns: &[Value]| turns.last().unwrap()["usage"]["prompt"].as_u64().unwrap();
    let mut grew = vec![];
    let mut turns = vec![];
    for n in 1..=4 {
        turns = ask(n).await;
        assert!(turns.iter().all(|t| t["role"] != "summary"), "no summary at question {n}");
        grew.push(prompt(&turns));
    }
    assert!(grew.windows(2).all(|w| w[1] > w[0] + 300), "{grew:?}");
    // the fifth question finds the last round at over 85% with its own text on top: the older turns are summarized
    turns = ask(5).await;
    let marker = turns.iter().position(|t| t["role"] == "summary").expect("a summary");
    assert_eq!(turns[marker]["content"], "Goal: keep talking. The fake engine summarized the earlier turns.");
    let after = prompt(&turns);
    assert!(after * 2 < grew[3] + 400, "the request shrank from about {} to {after}", grew[3] + 400);
    assert_eq!(turns.iter().filter(|t| t["role"] == "user").count(), 5, "every question stays in the chat");
    assert!(turns[0]["content"].as_str().unwrap().starts_with("Question 1"));
    // it goes on, and the file on disk holds the same chat
    turns = ask(6).await;
    assert_eq!(turns.last().unwrap()["content"], "Hello from the fake engine.");
    let saved: Value =
        serde_json::from_slice(&std::fs::read(data.path().join(format!("agent/chats/{id}.json"))).unwrap()).unwrap();
    assert_eq!(saved["turns"].as_array().unwrap(), &turns);
    println!("prompt tokens: {grew:?} then {after} after the summary");
}

/// One question, eight rounds of reads: the context fills inside it, and the summary goes between two rounds.
async fn sweep_once(client: &reqwest::Client, token: &str, url: &str, id: &str, port: u16, data: &std::path::Path) {
    let send = json!({"agent": "work", "text": "Read big.txt over and over [sweep]", "model": "fake", "max_context": CONTEXT,
        "endpoint": {"host": "127.0.0.1", "port": port, "token": "test"}});
    client.post(format!("{url}/send")).bearer_auth(token).json(&send).send().await.unwrap().error_for_status().unwrap();
    let turns = loop {
        sleep(Duration::from_millis(100)).await;
        let v: Value = client.get(url).bearer_auth(token).send().await.unwrap().json().await.unwrap();
        if v["streaming"] == false {
            break v["turns"].as_array().unwrap().clone();
        }
    };
    let roles: Vec<&str> = turns.iter().map(|t| t["role"].as_str().unwrap()).collect();
    let prompts0: Vec<u64> = turns.iter().filter_map(|t| t["usage"]["prompt"].as_u64()).collect();
    let marker = roles
        .iter()
        .position(|r| *r == "summary")
        .unwrap_or_else(|| panic!("a summary: {roles:?} {prompts0:?} {}", turns[3]["content"]));
    assert_eq!(turns[marker]["mid"], true);
    assert_eq!(roles[marker - 1], "tool", "between rounds, never between a call and its result: {roles:?}");
    assert_eq!(roles[marker + 1], "assistant");
    assert!(marker > 3 && roles.iter().filter(|r| **r == "user").count() == 1, "{roles:?}");
    // the question and every round are still in the chat, and the question ends with a plain answer
    assert!(turns[0]["content"].as_str().unwrap().contains("[sweep]"));
    let last = turns.last().unwrap();
    assert_eq!(last["content"], "Swept big.txt, and the summary kept me from reading it again.");
    let prompts: Vec<u64> = turns.iter().filter_map(|t| t["usage"]["prompt"].as_u64()).collect();
    let peak = *prompts.iter().max().unwrap();
    assert!(*prompts.last().unwrap() * 10 < peak * 6, "{prompts:?}");
    let saved: Value =
        serde_json::from_slice(&std::fs::read(data.join(format!("agent/chats/{id}.json"))).unwrap()).unwrap();
    assert_eq!(saved["turns"].as_array().unwrap(), &turns);
    println!("prompt tokens per round: {prompts:?}");
}

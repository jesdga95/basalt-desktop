//! Several chats run in one Agent at once: each holds its own approvals, its events are numbered per chat, and the
//! list says which of them run. A model that answers by what the question says tells the chats apart.
#![cfg(unix)]

use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::{extract::Json, routing::post, Router};
use futures_util::StreamExt;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::time::{sleep, timeout};

/// The model: a question "run X" or "edit X" is answered with that tool call, a tool result with a closing line.
async fn model() -> u16 {
    async fn chat(Json(b): Json<Value>) -> axum::response::Response {
        use axum::response::IntoResponse;
        // the title the Agent asks for once a reply is in
        if b["stream"] != true {
            return Json(json!({"choices":[{"message":{"content":"Title"},"finish_reason":"stop"}]})).into_response();
        }
        let messages = b["messages"].as_array().unwrap();
        let last = messages.last().unwrap();
        let frame = if last["role"] == "tool" {
            json!({"choices":[{"delta":{"content":format!("Done: {}", last["content"].as_str().unwrap_or(""))},"finish_reason":"stop"}]})
        } else {
            let asked = last["content"].as_str().unwrap_or("");
            let (name, args) = match asked.split_once(' ') {
                Some(("run", what)) => ("run", json!({"command": format!("echo {what}")})),
                Some(("edit", with)) => ("edit", json!({"path":"greet.txt","old":"Hello","new":with})),
                _ => panic!("unexpected question {asked}"),
            };
            let call =
                json!({"index":0,"type":"function","id":"c1","function":{"name":name,"arguments":args.to_string()}});
            json!({"choices":[{"delta":{"tool_calls":[call]},"finish_reason":"tool_calls"}]})
        };
        ([("content-type", "text/event-stream")], format!("data: {frame}\n\ndata: [DONE]\n\n")).into_response()
    }
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        axum::serve(listener, Router::new().route("/v1/chat/completions", post(chat))).await.unwrap()
    });
    port
}

struct Rig {
    _agent: tokio::process::Child,
    _stdin: Option<tokio::process::ChildStdin>,
    client: reqwest::Client,
    base: String,
    token: String,
    engine: u16,
    folder: tempfile::TempDir,
    _data: tempfile::TempDir,
    events: Arc<Mutex<Vec<Value>>>,
}

impl Rig {
    async fn start() -> Rig {
        basalt_common::fetch::install_tls_provider();
        let data = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("greet.txt"), "Hello world\n").unwrap();
        let mut agent = tokio::process::Command::new(env!("CARGO_BIN_EXE_basalt-agent"))
            .arg("--stop-with-stdin")
            .arg("--data-dir")
            .arg(data.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let stdin = agent.stdin.take();
        let hello = BufReader::new(agent.stdout.take().unwrap()).lines().next_line().await.unwrap().unwrap();
        let info: Value = serde_json::from_str(&hello).unwrap();
        let token = std::fs::read_to_string(info["token_file"].as_str().unwrap()).unwrap().trim().to_string();
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let base = format!("http://127.0.0.1:{}/a/v1", info["agent_port"]);
        let events = Arc::new(Mutex::new(Vec::new()));
        let stream = client.get(format!("{base}/events")).bearer_auth(&token).send().await.unwrap();
        let seen = events.clone();
        tokio::spawn(async move {
            let (mut bytes, mut buf) = (stream.bytes_stream(), String::new());
            while let Some(Ok(chunk)) = bytes.next().await {
                buf.push_str(&String::from_utf8_lossy(&chunk));
                while let Some(at) = buf.find("\n\n") {
                    let data: Vec<_> = buf[..at].lines().filter_map(|l| l.strip_prefix("data:")).collect();
                    if let Ok(v) = serde_json::from_str::<Value>(data.join("\n").trim()) {
                        seen.lock().unwrap().push(v);
                    }
                    buf.drain(..at + 2);
                }
            }
        });
        Rig { _agent: agent, _stdin: stdin, client, base, token, engine: model().await, folder, _data: data, events }
    }

    async fn call(&self, method: reqwest::Method, path: &str, body: Value) -> (u16, Value) {
        let r = self.client.request(method, format!("{}{path}", self.base)).bearer_auth(&self.token).json(&body);
        let r = r.send().await.unwrap();
        (r.status().as_u16(), r.json().await.unwrap_or(Value::Null))
    }

    async fn chat(&self) -> String {
        let (_, v) = self.call(reqwest::Method::POST, "/chats", json!({"folder":{"path":self.folder.path()}})).await;
        v["id"].as_str().unwrap().to_string()
    }

    async fn ask(&self, id: &str, text: &str) {
        let body = json!({"agent":"work","text":text,"model":"m","max_context":8192,"mode":"ask",
            "endpoint":{"host":"127.0.0.1","port":self.engine,"token":"t"}});
        assert_eq!(self.call(reqwest::Method::POST, &format!("/chats/{id}/send"), body).await.0, 200);
    }

    async fn view(&self, id: &str) -> Value {
        self.call(reqwest::Method::GET, &format!("/chats/{id}"), Value::Null).await.1
    }

    /// The id of the action the chat holds, once it holds one.
    async fn held(&self, id: &str) -> String {
        timeout(Duration::from_secs(15), async {
            loop {
                let v = self.view(id).await;
                if let Some(p) = v["turns"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find_map(|t| t["pending"]["id"].as_str().filter(|_| t["decided"].is_null()).map(String::from))
                {
                    return p;
                }
                sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("an approval")
    }

    async fn ended(&self, id: &str) -> Value {
        timeout(Duration::from_secs(15), async {
            loop {
                let v = self.view(id).await;
                if v["streaming"] == false {
                    return v;
                }
                sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the reply to end")
    }

    async fn decide(&self, id: &str, action: &str, approve: bool) -> u16 {
        let body = json!({"id":action,"approve":approve});
        self.call(reqwest::Method::POST, &format!("/chats/{id}/decide"), body).await.0
    }

    async fn running(&self) -> Vec<(String, u64)> {
        let (_, v) = self.call(reqwest::Method::GET, "/chats", Value::Null).await;
        let mut out: Vec<_> = v["chats"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["streaming"] == true)
            .map(|c| (c["id"].as_str().unwrap().to_string(), c["seq"].as_u64().unwrap()))
            .collect();
        out.sort();
        out
    }

    /// The numbers of a chat's events, as sent.
    fn seqs(&self, id: &str) -> Vec<u64> {
        let events = self.events.lock().unwrap();
        events.iter().filter(|e| e["chat"] == id && e["type"] != "title").map(|e| e["seq"].as_u64().unwrap()).collect()
    }
}

#[tokio::test]
async fn two_chats_hold_their_own_approvals_and_number_their_own_events() {
    timeout(Duration::from_secs(60), async {
        let rig = Rig::start().await;
        let (a, b) = (rig.chat().await, rig.chat().await);
        rig.ask(&a, "run alpha").await;
        rig.ask(&b, "run beta").await;
        let (pa, pb) = (rig.held(&a).await, rig.held(&b).await);
        assert_ne!(pa, pb);
        // both run, and the list says so, each with the number its events have reached
        let running = rig.running().await;
        assert_eq!(running.iter().map(|r| r.0.as_str()).collect::<Vec<_>>().len(), 2, "{running:?}");
        // an approval answered through the other chat is refused and still waits where it came up
        assert_eq!(rig.decide(&a, &pb, true).await, 400);
        assert_eq!(rig.decide(&b, &pa, true).await, 400);
        assert_eq!(rig.held(&a).await, pa);
        assert_eq!(rig.view(&b).await["streaming"], true);
        // the second chat is answered while the first still waits
        assert_eq!(rig.decide(&b, &pb, true).await, 200);
        let done = rig.ended(&b).await;
        assert!(done["turns"].to_string().contains("Done:"), "{done}");
        assert_eq!(rig.view(&a).await["streaming"], true);
        assert_eq!(rig.running().await.len(), 1);
        assert_eq!(rig.decide(&a, &pa, true).await, 200);
        let first = rig.ended(&a).await;
        let out = |v: &Value| {
            v["turns"].as_array().unwrap().iter().filter_map(|t| t["content"].as_str()).collect::<Vec<_>>().join("|")
        };
        assert!(out(&first).contains("alpha") && !out(&first).contains("beta"), "{}", out(&first));
        assert!(out(&done).contains("beta") && !out(&done).contains("alpha"), "{}", out(&done));
        // every chat's events are numbered one after another, and what a read of the chat says is where they stand
        sleep(Duration::from_millis(200)).await;
        for (id, view) in [(&a, &first), (&b, &done)] {
            let seqs = rig.seqs(id);
            assert!(seqs.len() > 4, "{seqs:?}");
            assert!(seqs.iter().zip(1..).all(|(s, n)| *s == n), "{seqs:?}");
            assert_eq!(view["seq"].as_u64(), seqs.last().copied(), "{view}");
        }
        assert!(rig.running().await.is_empty());
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn two_chats_editing_one_file_apply_one_edit_and_refuse_the_other() {
    timeout(Duration::from_secs(60), async {
        let rig = Rig::start().await;
        let (a, b) = (rig.chat().await, rig.chat().await);
        rig.ask(&a, "edit Hi").await;
        rig.ask(&b, "edit Hey").await;
        let (pa, pb) = (rig.held(&a).await, rig.held(&b).await);
        let file = rig.folder.path().join("greet.txt");
        assert_eq!(rig.decide(&a, &pa, true).await, 200);
        rig.ended(&a).await;
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "Hi world\n");
        // the second was planned against the file as it was
        assert_eq!(rig.decide(&b, &pb, true).await, 200);
        let second = rig.ended(&b).await;
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "Hi world\n");
        assert!(second["turns"].to_string().contains("changed since the edit was proposed"), "{second}");
    })
    .await
    .unwrap();
}

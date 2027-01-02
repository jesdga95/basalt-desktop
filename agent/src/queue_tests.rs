//! Messages sent while a reply runs, through the Agent's routes: when they join, what Stop and "Send now" do, and
//! what is left after a restart. The model finishes a reply only when the test says so.
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::extract::State;
use axum::response::IntoResponse;
use axum::routing::post;
use axum::Json;
use futures_util::StreamExt;
use reqwest::Method;
use serde_json::{json, Value};
use tokio::sync::mpsc;

use crate::app::App;
use crate::loop_tests::{call_reply, frame, text_reply};
use crate::paths::Paths;

pub(crate) type Requests = Arc<Mutex<Vec<Value>>>;
type Rest = Arc<tokio::sync::Mutex<mpsc::UnboundedReceiver<String>>>;

/// A model that starts each reply with "Half " and ends it with the next text the test gives.
async fn slow_model() -> (Value, Requests, mpsc::UnboundedSender<String>) {
    async fn chat(State((asked, rest)): State<(Requests, Rest)>, Json(b): Json<Value>) -> axum::response::Response {
        if b["stream"] != true {
            return Json(json!({"choices": [{"message": {"content": "Title"}, "finish_reason": "stop"}]}))
                .into_response();
        }
        asked.lock().unwrap().push(b);
        let first = futures_util::stream::iter([frame(json!({"choices": [{"delta": {"content": "Half "}}]}))]);
        let end = futures_util::stream::once(async move { rest.lock().await.recv().await.unwrap_or_default() });
        let body = Body::from_stream(first.chain(end).map(Ok::<_, std::io::Error>));
        ([("content-type", "text/event-stream")], body).into_response()
    }
    let (asked, (tx, rx)) = (Requests::default(), mpsc::unbounded_channel());
    let state = (asked.clone(), Arc::new(tokio::sync::Mutex::new(rx)));
    let app = axum::Router::new().route("/v1/chat/completions", post(chat)).with_state(state);
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ep = json!({"host": "127.0.0.1", "port": l.local_addr().unwrap().port(), "token": "t"});
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (ep, asked, tx)
}

/// A chat in a folder of its own, answered by a model that ends each reply when the test says so.
pub(crate) struct Rig {
    pub(crate) app: Arc<App>,
    pub(crate) base: String,
    pub(crate) client: reqwest::Client,
    pub(crate) ep: Value,
    pub(crate) asked: Requests,
    pub(crate) model: mpsc::UnboundedSender<String>,
    pub(crate) dir: tempfile::TempDir,
    pub(crate) data: tempfile::TempDir,
    pub(crate) id: String,
}

pub(crate) async fn serve(data: &std::path::Path) -> (Arc<App>, String) {
    let app = App::new(Paths::new(data.to_path_buf(), None), "box".into(), "tok".into()).unwrap();
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://127.0.0.1:{}/a/v1", l.local_addr().unwrap().port());
    let router = crate::api::router(app.clone());
    tokio::spawn(async move { axum::serve(l, router).await.unwrap() });
    (app, base)
}

impl Rig {
    /// A chat in a folder of its own, nothing asked yet.
    pub(crate) async fn new() -> Rig {
        basalt_common::fetch::install_tls_provider();
        let (data, dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        std::fs::write(dir.path().join("a.txt"), "old\n").unwrap();
        let (app, base) = serve(data.path()).await;
        let (ep, asked, model) = slow_model().await;
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let mut r = Rig { app, base, client, ep, asked, model, dir, data, id: String::new() };
        let chat = r.ok(Method::POST, "/chats", json!({"folder": {"path": r.dir.path()}})).await;
        r.id = chat["id"].as_str().unwrap().into();
        r
    }
    /// The Agent goes and comes back on the same data.
    pub(crate) async fn again(&mut self) {
        self.app.shutdown().await;
        (self.app, self.base) = serve(self.data.path()).await;
    }
    pub(crate) async fn call(&self, method: Method, path: &str, body: Value) -> (u16, Value) {
        let r = self.client.request(method, format!("{}{path}", self.base)).bearer_auth("tok").json(&body);
        let r = r.send().await.unwrap();
        (r.status().as_u16(), r.json().await.unwrap())
    }
    pub(crate) async fn ok(&self, method: Method, path: &str, body: Value) -> Value {
        let (code, v) = self.call(method, path, body).await;
        assert_eq!(code, 200, "{path}: {v}");
        v
    }
    pub(crate) async fn send(&self, body: Value) -> Value {
        let mut b = json!({"agent": "work", "model": "m", "max_context": 8192, "mode": "ask", "endpoint": self.ep});
        body.as_object().unwrap().iter().for_each(|(k, v)| b[k] = v.clone());
        self.ok(Method::POST, &format!("/chats/{}/send", self.id), b).await
    }
    pub(crate) async fn say(&self, text: &str) -> Value {
        self.send(json!({"text": text})).await
    }
    pub(crate) async fn view(&self) -> Value {
        self.ok(Method::GET, &format!("/chats/{}", self.id), json!({})).await
    }
    /// Wait until the chat is as `done` says.
    pub(crate) async fn until(&self, what: &str, done: impl Fn(&Value) -> bool) -> Value {
        for _ in 0..1000 {
            let v = self.view().await;
            if done(&v) {
                return v;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("{what}: {}", self.view().await);
    }
    /// Wait until the model has started its `n`th reply.
    pub(crate) async fn replying(&self, n: usize) -> Value {
        self.until("a reply", |v| {
            let turns = v["turns"].as_array().unwrap();
            let begun = |t: &&Value| t["content"].as_str().is_some_and(|c| c.starts_with("Half "));
            turns.iter().filter(begun).count() == n && turns.last().unwrap()["content"] == "Half "
        })
        .await
    }
    pub(crate) async fn queue(&self, method: Method, id: &str, body: Value) -> (u16, Value) {
        self.call(method, &format!("/chats/{}/queue/{id}", self.id), body).await
    }
    pub(crate) fn request(&self, n: usize) -> Vec<Value> {
        self.asked.lock().unwrap()[n]["messages"].as_array().unwrap().clone()
    }
}

fn waiting(v: &Value) -> Vec<&str> {
    v["queue"].as_array().unwrap().iter().map(|q| q["text"].as_str().unwrap()).collect()
}
fn talk(v: &Value) -> Vec<String> {
    let line = |t: &Value| format!("{}: {}", t["role"].as_str().unwrap(), t["content"].as_str().unwrap());
    v["turns"].as_array().unwrap().iter().filter(|t| t["role"] != "tool").map(line).collect()
}

#[tokio::test]
async fn what_waits_joins_after_the_tools_and_before_the_next_round() {
    let r = Rig::new().await;
    r.say("go").await;
    r.replying(1).await;
    r.say("one").await;
    let v = r.send(json!({"text": "two", "files": [{"name": "n.txt", "size": 2, "text": "hi"}]})).await;
    assert_eq!((waiting(&v), v["due"].clone(), v["streaming"].clone()), (vec!["one", "two"], Value::Null, json!(true)));
    assert_eq!(v["queue"][1]["files"], json!([{"name": "n.txt", "size": 2, "image": false}]), "no contents");
    r.model.send(call_reply(&[("c1", "read", r#"{"path":"a.txt"}"#), ("c2", "list", "{}")])).unwrap();
    let v = r.replying(2).await;
    assert!(waiting(&v).is_empty());
    let roles: Vec<_> = r.request(1).iter().map(|m| m["role"].as_str().unwrap().to_string()).collect();
    assert_eq!(roles, ["system", "user", "assistant", "tool", "tool", "user", "user"]);
    assert_eq!(r.request(1)[5]["content"], "one");
    assert_eq!(r.request(1)[6]["content"], "two\n\nn.txt:\n```\nhi\n```");
    // the part before it says how long it took, and the clock starts again
    let turns = v["turns"].as_array().unwrap();
    assert!(turns[3]["took"].is_f64() && turns[6]["took"].is_null(), "{v}");
    r.model.send(text_reply("done")).unwrap();
    let v = r.until("the end", |v| v["streaming"] == false).await;
    assert_eq!(talk(&v), ["user: go", "assistant: Half ", "user: one", "user: two", "assistant: Half done"]);
    assert!(v["due"].is_null(), "nothing left to ask");
}

#[tokio::test]
async fn what_comes_during_the_last_words_is_answered_next() {
    let r = Rig::new().await;
    r.say("go").await;
    r.replying(1).await;
    r.say("next").await;
    r.model.send(text_reply("done")).unwrap();
    let v = r.replying(2).await;
    assert_eq!(talk(&v), ["user: go", "assistant: Half done", "user: next", "assistant: Half "]);
    assert!(v["turns"][1]["took"].is_f64() && waiting(&v).is_empty() && v["streaming"] == true, "{v}");
}

#[tokio::test]
async fn a_message_for_another_model_makes_the_chat_due_and_a_resume_asks_it() {
    let r = Rig::new().await;
    let mut events = r.app.events.subscribe();
    r.say("go").await;
    r.replying(1).await;
    r.send(json!({"text": "next", "model": "n"})).await;
    // it does not join a task of the first model
    r.model.send(call_reply(&[("c1", "list", "{}")])).unwrap();
    assert_eq!(waiting(&r.replying(2).await), ["next"]);
    r.model.send(text_reply("done")).unwrap();
    let v = r.until("the end", |v| v["streaming"] == false).await;
    assert_eq!((waiting(&v), &v["due"]), (vec!["next"], &json!("n")));
    // the app hears of it in an event numbered like the others
    let (mut last, mut due) = (0, None);
    while let Ok(e) = events.try_recv() {
        if let Some(n) = e["seq"].as_u64().filter(|_| e["chat"] == r.id.as_str()) {
            assert_eq!(n, last + 1, "{e}");
            last = n;
        }
        if e["type"] == "queue" {
            due = e["due"].as_str().map(str::to_string);
        }
    }
    assert_eq!(due.as_deref(), Some("n"));
    let v = r.send(json!({"resume": true, "model": "n"})).await;
    assert_eq!((v["streaming"].clone(), waiting(&v)), (json!(true), vec![]));
    // asking again while it runs changes nothing
    r.send(json!({"resume": true, "model": "n"})).await;
    let v = r.replying(3).await;
    assert_eq!(talk(&v)[2..], ["assistant: Half done", "user: next", "assistant: Half "]);
    assert_eq!(r.asked.lock().unwrap()[2]["model"], "n");
}

#[tokio::test]
async fn stop_pauses_the_queue_and_a_restart_keeps_it() {
    let mut r = Rig::new().await;
    r.say("go").await;
    r.replying(1).await;
    r.say("one").await;
    let picture = json!([{"name": "a.png", "size": 3, "image": "data:image/png;base64,AAAA"}]);
    r.send(json!({"text": "two", "files": picture})).await;
    r.ok(Method::POST, &format!("/chats/{}/stop", r.id), json!({})).await;
    let v = r.until("the stop", |v| v["streaming"] == false).await;
    assert_eq!((waiting(&v), &v["paused"], &v["due"]), (vec!["one", "two"], &json!(true), &Value::Null));
    r.again().await;
    let v = r.view().await;
    assert_eq!((waiting(&v), &v["paused"], &v["due"]), (vec!["one", "two"], &json!(true), &Value::Null));
    // the next message takes them along, in order and with their files
    let v = r.say("three").await;
    assert_eq!((waiting(&v), &v["paused"]), (vec![], &json!(false)));
    let v = r.replying(2).await;
    let said: Vec<_> = talk(&v).into_iter().filter(|t| t.starts_with("user")).collect();
    assert_eq!(said, ["user: go", "user: one", "user: two", "user: three"]);
    assert_eq!(v["turns"][3]["files"], picture);
}

#[tokio::test]
async fn send_now_cuts_the_reply_being_written_and_goes_alone() {
    let r = Rig::new().await;
    r.say("go").await;
    r.replying(1).await;
    r.say("later").await;
    let v = r.say("now").await;
    let id = v["queue"][1]["id"].as_str().unwrap().to_string();
    assert_eq!(r.queue(Method::PATCH, &id, json!({"now": true})).await.0, 200);
    let v = r.replying(2).await;
    assert_eq!(talk(&v), ["user: go", "assistant: Half ", "user: now", "assistant: Half "]);
    assert!(v["turns"][1]["stopped"].is_null(), "cut short, not stopped");
    assert_eq!(waiting(&v), ["later"]);
    // what was written so far stays in the conversation the model sees
    let asked = r.request(1);
    assert_eq!((&asked[2]["role"], &asked[2]["content"]), (&json!("assistant"), &json!("Half ")));
    r.model.send(call_reply(&[("c1", "list", "{}")])).unwrap();
    let v = r.replying(3).await;
    assert_eq!(talk(&v)[4..], ["user: later", "assistant: Half "]);
    assert_eq!(r.queue(Method::PATCH, &id, json!({"text": "too late"})).await.0, 409);
}

#[tokio::test]
async fn send_now_waits_for_a_tool_that_runs() {
    let r = Rig::new().await;
    r.say("go").await;
    r.replying(1).await;
    r.model.send(call_reply(&[("c1", "edit", r#"{"path":"a.txt","old":"old","new":"new"}"#)])).unwrap();
    let held =
        |v: &Value| v["turns"].as_array().unwrap().iter().find_map(|t| t["pending"]["id"].as_str().map(String::from));
    let v = r.until("an approval", |v| held(v).is_some()).await;
    let action = held(&v).unwrap();
    let id = r.say("now").await["queue"][0]["id"].as_str().unwrap().to_string();
    r.queue(Method::PATCH, &id, json!({"now": true})).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let v = r.view().await;
    assert_eq!((waiting(&v), r.asked.lock().unwrap().len()), (vec!["now"], 1));
    r.ok(Method::POST, &format!("/chats/{}/decide", r.id), json!({"id": action, "approve": true})).await;
    r.replying(2).await;
    assert_eq!(std::fs::read_to_string(r.dir.path().join("a.txt")).unwrap(), "new\n");
    assert_eq!(r.request(1).last().unwrap()["content"], "now");
}

#[tokio::test]
async fn a_waiting_message_is_changed_moved_and_deleted() {
    let r = Rig::new().await;
    r.say("go").await;
    r.replying(1).await;
    for t in ["one", "two", "three"] {
        r.say(t).await;
    }
    let v = r.view().await;
    let id = |i: usize| v["queue"][i]["id"].as_str().unwrap().to_string();
    r.queue(Method::PATCH, &id(0), json!({"held": true})).await;
    r.queue(Method::PATCH, &id(2), json!({"at": 0})).await;
    r.queue(Method::DELETE, &id(1), json!({})).await;
    assert_eq!(waiting(&r.view().await), ["three", "one"]);
    // the one being changed stays behind
    r.model.send(call_reply(&[("c1", "list", "{}")])).unwrap();
    let v = r.replying(2).await;
    assert_eq!((waiting(&v), r.request(1).last().unwrap()["content"].clone()), (vec!["one"], json!("three")));
    r.queue(Method::PATCH, &id(0), json!({"text": "uno", "held": false})).await;
    r.model.send(call_reply(&[("c2", "list", "{}")])).unwrap();
    r.replying(3).await;
    assert_eq!(r.request(2).last().unwrap()["content"], "uno");
    assert_eq!(r.queue(Method::DELETE, &id(0), json!({})).await.0, 409);
}

#[tokio::test]
async fn a_message_waits_for_a_model_in_a_chat_of_its_own() {
    let mut r = Rig::new().await;
    let v = r.send(json!({"text": "look at this", "model": ""})).await;
    assert_eq!((waiting(&v), &v["due"], &v["streaming"]), (vec!["look at this"], &json!(""), &json!(false)));
    let chats = r.ok(Method::GET, "/chats", json!({})).await;
    assert_eq!((&chats["chats"][0]["title"], &chats["chats"][0]["due"]), (&json!("look at this"), &json!("")));
    r.again().await;
    assert_eq!(waiting(&r.view().await), ["look at this"]);
    // taken back, the chat has nothing and is not listed
    let id = r.view().await["queue"][0]["id"].as_str().unwrap().to_string();
    r.queue(Method::DELETE, &id, json!({})).await;
    assert!(r.ok(Method::GET, "/chats", json!({})).await["chats"].as_array().unwrap().is_empty());
    r.send(json!({"text": "again", "model": ""})).await;
    r.send(json!({"resume": true})).await;
    assert_eq!(talk(&r.replying(1).await), ["user: again", "assistant: Half "]);
}

#[tokio::test]
async fn the_pictures_that_wait_count_and_an_edit_of_the_past_waits_for_an_empty_queue() {
    let r = Rig::new().await;
    r.app.pictures_max.store(60, std::sync::atomic::Ordering::Relaxed);
    r.say("go").await;
    r.replying(1).await;
    let picture = json!([{"name": "a.png", "size": 9, "image": "x".repeat(40)}]);
    r.send(json!({"text": "one", "files": picture})).await;
    let body = json!({"agent": "work", "text": "two", "files": picture, "model": "m", "endpoint": r.ep});
    let path = format!("/chats/{}/send", r.id);
    let (code, v) = r.call(Method::POST, &path, body).await;
    assert_eq!((code, v["error"].as_str().unwrap().contains("too many pictures")), (413, true), "{v}");
    r.ok(Method::POST, &format!("/chats/{}/stop", r.id), json!({})).await;
    r.until("the stop", |v| v["streaming"] == false).await;
    let again = json!({"agent": "work", "text": "go", "from": 0, "model": "m", "endpoint": r.ep});
    assert_eq!(r.call(Method::POST, &path, again).await.0, 409);
    assert_eq!(talk(&r.view().await)[0], "user: go", "nothing was dropped");
}

#[tokio::test]
async fn what_waits_stays_back_while_the_model_asks_and_follows_the_answer() {
    let ask = |id: &str| call_reply(&[(id, "ask", r#"{"question":"Which one?","options":["A","B"]}"#)]);
    let r = Rig::new().await;
    r.say("go").await;
    r.replying(1).await;
    r.say("later").await;
    r.model.send(ask("c1")).unwrap();
    let v = r.until("the question", |v| v["streaming"] == false).await;
    assert_eq!((waiting(&v), &v["due"], &v["paused"]), (vec!["later"], &Value::Null, &json!(false)));
    let resume = json!({"agent": "work", "resume": true, "model": "m", "endpoint": r.ep});
    assert_eq!(r.call(Method::POST, &format!("/chats/{}/send", r.id), resume).await.0, 409, "nothing starts");
    // words of the user's own are the answer: they go before what waited
    r.say("C").await;
    r.replying(2).await;
    let asked: Vec<_> = r.request(1)[3..].iter().map(|m| m["content"].as_str().unwrap().to_string()).collect();
    assert_eq!(asked, ["The user answers in their own words in the next message.", "C", "later"]);
    // a pick goes on with the queue behind it
    r.say("and then").await;
    r.model.send(ask("c2")).unwrap();
    r.until("the second question", |v| v["streaming"] == false).await;
    r.send(json!({"answer": {"id": "c2", "picked": [1]}})).await;
    let v = r.replying(3).await;
    assert!(waiting(&v).is_empty());
    assert_eq!(r.request(2).last().unwrap()["content"], "and then");
}

#[tokio::test]
async fn a_message_takes_the_mode_of_the_reply_it_joins() {
    let r = Rig::new().await;
    r.say("go").await;
    r.replying(1).await;
    r.say("next").await;
    r.ok(Method::PATCH, &format!("/chats/{}", r.id), json!({"mode": "auto"})).await;
    r.model.send(call_reply(&[("c1", "list", "{}")])).unwrap();
    let v = r.replying(2).await;
    let modes: Vec<_> =
        v["turns"].as_array().unwrap().iter().filter(|t| t["role"] == "user").map(|t| &t["mode"]).collect();
    assert_eq!(modes, ["ask", "auto"]);
}

/// Keeps a chat's file from being replaced until the result is dropped, as a program that has it open does.
#[cfg(windows)]
fn hold(chat: &std::path::Path) -> std::fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ: u32 = 1;
    std::fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).open(chat).unwrap()
}

/// Keeps a chat's file from being replaced until the result is dropped: its folder takes no new file.
#[cfg(unix)]
fn hold(chat: &std::path::Path) -> ReadOnlyFolder {
    use std::os::unix::fs::PermissionsExt;
    let dir = chat.parent().unwrap().to_path_buf();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
    ReadOnlyFolder(dir)
}

#[cfg(unix)]
struct ReadOnlyFolder(std::path::PathBuf);

#[cfg(unix)]
impl Drop for ReadOnlyFolder {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
}

/// A file that stays held costs nothing: the old chat stays whole, the reply stays in the open chat with the reason
/// under it, the Agent keeps answering meanwhile, and the next save writes everything.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reply_whose_chat_cannot_be_saved_says_so_and_is_written_with_the_next_save() {
    let r = Rig::new().await;
    r.say("go").await;
    r.replying(1).await;
    r.model.send(text_reply("done")).unwrap();
    r.until("the first end", |v| v["streaming"] == false).await;
    let file = r.data.path().join("chats").join(format!("{}.json", r.id));
    let saved = || serde_json::from_slice::<Value>(&std::fs::read(&file).unwrap()).unwrap();
    // the chat gets its title after its first reply, which saves it once more
    r.until("the title", |v| v["title"] == "Title").await;
    tokio::time::sleep(Duration::from_millis(200)).await;

    r.say("two").await;
    r.replying(2).await;
    let before = std::fs::read(&file).unwrap();
    let held = hold(&file);
    r.model.send(text_reply("second")).unwrap();
    let mut slowest = Duration::ZERO;
    let v = loop {
        let asked = std::time::Instant::now();
        let v = r.view().await;
        slowest = slowest.max(asked.elapsed());
        if v["streaming"] == false {
            break v;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    assert!(slowest < Duration::from_millis(400), "the Agent did not answer for {slowest:?}");
    let last = v["turns"].as_array().unwrap().last().unwrap();
    assert_eq!(last["content"], "Half second");
    assert!(last["error"].as_str().is_some_and(|e| e.starts_with("Could not save this chat.")), "{last}");
    assert_eq!(std::fs::read(&file).unwrap(), before, "the old file is whole");

    drop(held);
    r.say("three").await;
    r.replying(3).await;
    r.model.send(text_reply("third")).unwrap();
    r.until("the last end", |v| v["streaming"] == false).await;
    let turns = saved()["turns"].as_array().unwrap().clone();
    let said: Vec<_> = turns.iter().map(|t| t["content"].as_str().unwrap()).collect();
    assert_eq!(said, ["go", "Half done", "two", "Half second", "three", "Half third"]);
}

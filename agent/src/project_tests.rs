//! Projects through the Agent's routes: what the list says, and what is left after one is removed.
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use reqwest::Method;
use serde_json::{json, Value};

use crate::app::App;
use crate::loop_tests::{call_reply, fake_model, text_reply};
use crate::model::Endpoint;
use crate::paths::Paths;

pub(crate) struct Rig {
    pub(crate) app: Arc<App>,
    base: String,
    client: reqwest::Client,
    data: tempfile::TempDir,
    /// Two folders to work in, each with a file.
    pub(crate) dirs: [tempfile::TempDir; 2],
}

fn open_app(data: &Path) -> Arc<App> {
    App::new(Paths::new(data.to_path_buf(), None), "box".into(), "tok".into()).unwrap()
}

async fn serve(app: &Arc<App>) -> String {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://127.0.0.1:{}/a/v1", l.local_addr().unwrap().port());
    let router = crate::api::router(app.clone());
    tokio::spawn(async move { axum::serve(l, router).await.unwrap() });
    base
}

impl Rig {
    async fn on(data: tempfile::TempDir) -> Rig {
        basalt_common::fetch::install_tls_provider();
        let app = open_app(data.path());
        let dirs = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
        for d in &dirs {
            std::fs::write(d.path().join("a.txt"), "old\n").unwrap();
        }
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        Rig { base: serve(&app).await, app, client, data, dirs }
    }
    pub(crate) async fn new() -> Rig {
        Self::on(tempfile::tempdir().unwrap()).await
    }
    /// The Agent quits and starts again on the same data.
    pub(crate) async fn restart(&mut self) {
        self.app.shutdown().await;
        self.app = open_app(self.data.path());
        self.base = serve(&self.app).await;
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
    async fn chats(&self) -> Vec<Value> {
        self.ok(Method::GET, "/chats", json!({})).await["chats"].as_array().unwrap().clone()
    }
    async fn folders(&self) -> Vec<Value> {
        self.ok(Method::GET, "/folders", json!({})).await["folders"].as_array().unwrap().clone()
    }
    /// A chat in folder `dir` whose question is answered by `ep`.
    pub(crate) async fn ask(&self, dir: usize, ep: &Endpoint, mode: &str) -> String {
        let folder = json!({"folder": {"path": self.dirs[dir].path()}});
        let id = self.ok(Method::POST, "/chats", folder).await["id"].as_str().unwrap().to_string();
        let ep = json!({"host": ep.host, "port": ep.port, "token": ep.token});
        let q = json!({"agent": "work", "text": "go", "model": "m", "max_context": 8192, "mode": mode, "endpoint": ep});
        self.ok(Method::POST, &format!("/chats/{id}/send"), q).await;
        id
    }
    pub(crate) async fn listed(&self, id: &str) -> Value {
        self.chats().await.into_iter().find(|c| c["id"] == id).unwrap_or(Value::Null)
    }
    pub(crate) async fn until(&self, id: &str, what: &str, test: impl Fn(&Value) -> bool) -> Value {
        for _ in 0..400 {
            let c = self.listed(id).await;
            if test(&c) {
                return c;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("{what}: {}", self.listed(id).await)
    }
    fn file(&self, id: &str) -> PathBuf {
        self.data.path().join("chats").join(format!("{id}.json"))
    }
    /// Every reply has ended and saved what it is going to save.
    pub(crate) async fn settled(&self) {
        let ended = async {
            while self.app.replies.lock().unwrap().as_mut().is_some_and(|r| {
                while r.try_join_next().is_some() {}
                !r.is_empty()
            }) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(10), ended).await.expect("the replies to end");
    }
}

fn names(v: &[Value]) -> Vec<&str> {
    v.iter().map(|f| f["name"].as_str().unwrap()).collect()
}

pub(crate) const EDIT: &str = r#"{"path":"a.txt","old":"old","new":"new"}"#;

/// "resume" answers what a chat ends with, here a notice, and adds no question; after a finished reply it does nothing.
#[tokio::test]
async fn a_reply_can_go_on_from_a_notice_without_a_new_question() {
    let r = Rig::new().await;
    let (ep, script) = fake_model(vec![&text_reply("one"), &text_reply("The build is through.")]).await;
    let id = r.ask(0, &ep, "ask").await;
    r.settled().await;
    let ep = json!({"host": ep.host, "port": ep.port, "token": ep.token});
    let resume = json!({"agent": "work", "resume": true, "model": "m", "max_context": 8192, "endpoint": ep});
    let route = format!("/chats/{id}/send");
    // what waited may have been taken back while the app asked: nothing starts, and that is no error
    assert_eq!(r.ok(Method::POST, &route, resume.clone()).await["streaming"], false);
    r.app.session(&id).unwrap().turns.push(json!({"role": "notice", "content": "The build ended: exit 0"}));
    r.ok(Method::POST, &route, resume).await;
    r.settled().await;
    let c = r.ok(Method::GET, &format!("/chats/{id}"), json!({})).await;
    let turns = c["turns"].as_array().unwrap();
    assert_eq!(
        turns.iter().map(|t| t["role"].as_str().unwrap()).collect::<Vec<_>>(),
        ["user", "assistant", "notice", "assistant"]
    );
    assert_eq!(turns[3]["content"], "The build is through.");
    let sent = script.lock().unwrap().1.iter().rfind(|b| b["stream"] == true).cloned().unwrap();
    let last = sent["messages"].as_array().unwrap().last().unwrap();
    assert_eq!((&last["role"], &last["content"]), (&json!("user"), &json!("The build ended: exit 0")));
}

#[tokio::test]
async fn a_removed_project_takes_its_running_chats_and_nothing_brings_it_back() {
    let r = Rig::new().await;
    let edit = call_reply(&[("c1", "edit", EDIT)]);
    let sleep = call_reply(&[("c1", "run", r#"{"command":"echo started && sleep 60"}"#)]);
    let done = text_reply("done");
    let (waits, _) = fake_model(vec![&edit, &done]).await;
    let (runs, _) = fake_model(vec![&sleep, &done]).await;
    let (other, _) = fake_model(vec![&edit, &done]).await;
    let (ended, _) = fake_model(vec![&done]).await;
    let finished = r.ask(0, &ended, "ask").await;
    r.until(&finished, "a finished chat", |c| c["streaming"] == false).await;
    let held = r.ask(0, &waits, "ask").await;
    let running = r.ask(0, &runs, "auto").await;
    let kept = r.ask(1, &other, "ask").await;
    r.until(&held, "an approval", |c| c["waiting"] == true).await;
    r.until(&kept, "an approval elsewhere", |c| c["waiting"] == true).await;
    let run = r.until(&running, "a running command", |c| c["streaming"] == true).await;
    assert_eq!(run["waiting"], false);
    let sessions: Vec<_> = [&held, &running].iter().map(|id| r.app.session(id).unwrap()).collect();
    // a chat that was made and not sent yet has no file, and goes too
    let empty = r.ok(Method::POST, "/chats", json!({"folder": {"path": r.dirs[0].path()}})).await["id"].clone();
    let folder = r.listed(&held).await["folder"].clone();
    let id = folder["id"].as_str().unwrap();
    r.app.work.allow(id, "make").unwrap();
    let mut events = r.app.events.subscribe();

    let gone = r.ok(Method::DELETE, &format!("/folders/{id}"), json!({})).await;
    let mut ids: Vec<&str> = gone["chats"].as_array().unwrap().iter().map(|c| c.as_str().unwrap()).collect();
    let mut want = vec![finished.as_str(), &held, &running, empty.as_str().unwrap()];
    ids.sort_unstable();
    want.sort_unstable();
    assert_eq!(ids, want);
    // the replies end after the removal, and so does anything that saves for them
    for s in &sessions {
        for _ in 0..500 {
            if s.running.lock().unwrap().is_none() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(s.running.lock().unwrap().is_none());
        r.app.save(s).unwrap();
        assert!(s.turns.checkpoint(&r.app).is_err());
    }
    for gone in [&finished, &held, &running] {
        assert!(!r.file(gone).exists());
        for (method, path) in [(Method::GET, ""), (Method::POST, "/stop"), (Method::PATCH, "")] {
            assert_eq!(r.call(method, &format!("/chats/{gone}{path}"), json!({"title": "back"})).await.0, 404);
        }
    }
    assert!(events.try_recv().is_ok());
    // the other project goes on: its approval still waits and is answered
    assert_eq!(r.chats().await.len(), 1);
    assert_eq!(r.folders().await.len(), 1);
    assert_eq!(r.listed(&kept).await["waiting"], true);
    let pending = r.app.session(&kept).unwrap().turns.read(|t| t.last().unwrap()["pending"]["id"].clone());
    r.ok(Method::POST, &format!("/chats/{kept}/decide"), json!({"id": pending, "approve": true})).await;
    r.until(&kept, "the other reply", |c| c["streaming"] == false && c["waiting"] == false).await;
    assert_eq!(std::fs::read_to_string(r.dirs[1].path().join("a.txt")).unwrap(), "new\n");
    // the files in the removed folder stay as they were
    assert_eq!(std::fs::read_to_string(r.dirs[0].path().join("a.txt")).unwrap(), "old\n");
    // opened again it is a new project: no chats, no allowed commands, on top
    let again = r.ok(Method::POST, "/folders", json!({"path": r.dirs[0].path()})).await;
    assert_ne!(again["id"], folder["id"]);
    assert!(again["allow"].is_null());
    assert_eq!(r.folders().await[0]["id"], again["id"]);
    assert_eq!(r.chats().await.len(), 1);
    // removing it twice is not an error
    r.ok(Method::DELETE, &format!("/folders/{id}"), json!({})).await;
}

#[tokio::test]
async fn a_deleted_chat_is_not_saved_by_the_reply_that_ends_after_it() {
    let r = Rig::new().await;
    let (waits, _) = fake_model(vec![&call_reply(&[("c1", "edit", EDIT)]), &text_reply("done")]).await;
    let id = r.ask(0, &waits, "ask").await;
    r.until(&id, "an approval", |c| c["waiting"] == true).await;
    let session = r.app.session(&id).unwrap();
    r.ok(Method::DELETE, &format!("/chats/{id}"), json!({})).await;
    r.settled().await;
    r.app.save(&session).unwrap();
    assert!(!r.file(&id).exists());
    assert_eq!(r.call(Method::GET, &format!("/chats/{id}"), json!({})).await.0, 404);
    // its project is still there, without it
    assert_eq!((r.chats().await.len(), r.folders().await.len()), (0, 1));
    assert_eq!(std::fs::read_to_string(r.dirs[0].path().join("a.txt")).unwrap(), "old\n");
}

#[tokio::test]
async fn unreadable_history_blocks_removal_before_any_chat_is_deleted() {
    let mut r = Rig::new().await;
    let (ep, _) = fake_model(vec![&text_reply("one")]).await;
    let id = r.ask(0, &ep, "ask").await;
    r.settled().await;
    r.restart().await;
    let folder = r.folders().await[0]["id"].as_str().unwrap().to_owned();
    let route = format!("/folders/{folder}");
    let bad = crate::chats::new_id();
    let file = r.file(&bad);
    for bytes in ["{".to_owned(), std::fs::read_to_string(r.file(&id)).unwrap()] {
        std::fs::write(&file, bytes).unwrap();
        let (code, v) = r.call(Method::DELETE, &route, json!({})).await;
        assert_eq!(code, 400);
        assert!(v["error"].as_str().unwrap().contains(&bad));
        assert!(r.file(&id).is_file());
        assert_eq!(r.folders().await[0]["id"], folder);
    }
    std::fs::remove_file(file).unwrap();
    assert_eq!(r.ok(Method::DELETE, &route, json!({})).await["chats"], json!([id]));
}

#[tokio::test]
async fn a_copied_chat_file_does_not_block_removal() {
    let mut r = Rig::new().await;
    let (ep, _) = fake_model(vec![&text_reply("one")]).await;
    let id = r.ask(0, &ep, "ask").await;
    r.settled().await;
    r.restart().await;
    let folder = r.folders().await[0]["id"].as_str().unwrap().to_owned();
    let copy = r.file(&id).with_file_name(format!("{id} copy.json"));
    std::fs::copy(r.file(&id), &copy).unwrap();
    assert_eq!(r.ok(Method::DELETE, &format!("/folders/{folder}"), json!({})).await["chats"], json!([id]));
    assert!(copy.is_file(), "a file that is no chat is left alone");
}

#[tokio::test]
async fn a_removal_that_fails_halfway_keeps_the_project_and_the_next_one_finishes_it() {
    let r = Rig::new().await;
    let (ep, _) = fake_model(vec![&text_reply("one"), &text_reply("two"), &text_reply("three")]).await;
    let mut ids = vec![];
    for _ in 0..3 {
        let id = r.ask(0, &ep, "ask").await;
        r.until(&id, "a reply", |c| c["streaming"] == false).await;
        ids.push(id);
    }
    let folder = r.folders().await[0]["id"].as_str().unwrap().to_string();
    r.app.work.allow(&folder, "make").unwrap();
    r.chats().await;
    // a folder in the place of a chat's file cannot be deleted as a file
    let (stuck, aside) = (r.file(&ids[1]), r.data.path().join("aside"));
    std::fs::rename(&stuck, &aside).unwrap();
    std::fs::create_dir(&stuck).unwrap();
    let (code, v) = r.call(Method::DELETE, &format!("/folders/{folder}"), json!({})).await;
    assert_eq!(code, 400);
    let error = v["error"].as_str().unwrap();
    assert!(error.starts_with("1 of 3 chats could not be deleted"), "{error}");
    assert!(!r.file(&ids[0]).exists() && !r.file(&ids[2]).exists());
    // the project stays with that chat and its allowed commands
    assert_eq!(r.chats().await.iter().map(|c| c["id"].as_str().unwrap()).collect::<Vec<_>>(), [&ids[1]]);
    assert_eq!(r.folders().await[0]["allow"], json!(["make"]));
    std::fs::remove_dir(&stuck).unwrap();
    std::fs::rename(&aside, &stuck).unwrap();
    let gone = r.ok(Method::DELETE, &format!("/folders/{folder}"), json!({})).await;
    assert_eq!(gone["chats"], json!([ids[1]]));
    assert!(r.chats().await.is_empty() && r.folders().await.is_empty());
}

#[tokio::test]
async fn data_of_earlier_versions_loads_and_every_chat_has_a_project() {
    let data = tempfile::tempdir().unwrap();
    let chats = data.path().join("chats");
    std::fs::create_dir(&chats).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let real = basalt_common::realpath::real_path(dir.path()).unwrap();
    // as 0.1.1 writes it: oldest first, with the time of the last pick
    let list = json!([
        {"id": "f_old", "path": real, "name": "listed", "used": 100},
        {"id": "f_top", "path": "/gone/top", "name": "top", "allow": ["make"], "used": 200}
    ]);
    std::fs::write(data.path().join("folders.json"), list.to_string()).unwrap();
    let id = |n: usize| format!("c_00000000-0000-0000-0000-{n:012}");
    let save = |n: usize, folder: Value| {
        let c = json!({"id": id(n), "title": format!("Chat {n}"), "folder": folder, "updated": n, "named": true,
                       "turns": [{"role": "user", "content": "hi"}, {"role": "assistant", "content": "hello"}]});
        std::fs::write(chats.join(format!("{}.json", id(n))), c.to_string()).unwrap();
    };
    // an id the list no longer has, a path through `..`, folders not in the list, and no folder at all
    save(1, json!({"id": "f_before", "name": "listed", "path": real}));
    save(2, json!({"id": "f_x", "name": "listed", "path": real.join("..").join(real.file_name().unwrap())}));
    save(3, json!({"id": "f_y", "name": "lost", "path": "/gone/lost"}));
    save(4, json!({"id": "f_z", "name": "later", "path": "/gone/later"}));
    save(5, Value::Null);
    let mut r = Rig::on(data).await;
    let folders = r.folders().await;
    assert_eq!(names(&folders), ["top", "listed", "later", "lost"]);
    let of = |chats: &[Value], n: usize| chats.iter().find(|c| c["id"] == id(n)).unwrap()["folder"]["id"].clone();
    let listed = r.chats().await;
    assert_eq!(listed.len(), 5);
    assert_eq!((of(&listed, 1), of(&listed, 2)), (json!("f_old"), json!("f_old")));
    assert_eq!((of(&listed, 3), of(&listed, 4)), (folders[3]["id"].clone(), folders[2]["id"].clone()));
    assert!(of(&listed, 5).is_null());
    // opening each of them changes neither the list nor its order
    for n in 1..=5 {
        let c = r.ok(Method::GET, &format!("/chats/{}", id(n)), json!({})).await;
        assert_eq!(c["folder"]["id"], of(&listed, n));
        assert_eq!(c["turns"].as_array().unwrap().len(), 2);
    }
    assert_eq!(r.folders().await, folders);
    r.restart().await;
    assert_eq!(names(&r.folders().await), ["top", "listed", "later", "lost"]);
    // a project whose folder is gone from the disk is removed like any other
    let lost = r.folders().await[3]["id"].as_str().unwrap().to_string();
    let gone = r.ok(Method::DELETE, &format!("/folders/{lost}"), json!({})).await;
    assert_eq!(gone["chats"], json!([id(3)]));
    r.restart().await;
    assert_eq!(names(&r.folders().await), ["top", "listed", "later"]);
    assert_eq!(r.chats().await.len(), 4);
    // a question in a folder that is gone is refused, and the project stays where it is
    let (ep, _) = fake_model(vec![]).await;
    let q = json!({"agent": "work", "text": "go", "model": "m", "endpoint": {"host": ep.host, "port": ep.port, "token": "t"}});
    let (code, v) = r.call(Method::POST, &format!("/chats/{}/send", id(4)), q).await;
    assert_eq!((code, v["error"].as_str().unwrap()), (400, "/gone/later is not a folder"));
    assert_eq!(names(&r.folders().await), ["top", "listed", "later"]);
}

#[tokio::test]
async fn using_a_project_never_moves_it_and_a_new_one_goes_on_top() {
    let r = Rig::new().await;
    let (ep, _) = fake_model(vec![&text_reply("one"), &text_reply("two")]).await;
    let first = r.ask(0, &ep, "ask").await;
    r.until(&first, "a reply", |c| c["streaming"] == false).await;
    let second = r.ask(1, &ep, "ask").await;
    r.until(&second, "a reply", |c| c["streaming"] == false).await;
    let order = r.folders().await;
    assert_eq!(order[0]["id"], r.listed(&second).await["folder"]["id"]);
    r.ok(Method::GET, &format!("/chats/{first}"), json!({})).await;
    r.ask(0, &ep, "ask").await;
    r.settled().await;
    r.ok(Method::POST, "/folders", json!({"path": r.dirs[0].path()})).await;
    assert_eq!(r.folders().await, order);
}

#[tokio::test]
async fn the_events_say_when_a_chat_waits_and_when_it_no_longer_does() {
    let r = Rig::new().await;
    let (ep, _) = fake_model(vec![&call_reply(&[("c1", "edit", EDIT)]), &text_reply("done")]).await;
    let mut rx = r.app.events.subscribe();
    let id = r.ask(0, &ep, "ask").await;
    let c = r.until(&id, "an approval", |c| c["waiting"] == true).await;
    let pending = r.app.session(&id).unwrap().turns.read(|t| t.last().unwrap()["pending"]["id"].clone());
    r.ok(Method::POST, &format!("/chats/{id}/decide"), json!({"id": pending, "approve": false})).await;
    r.settled().await;
    let mut seen = vec![];
    while let Ok(e) = rx.try_recv() {
        if e["chat"] == id && !e["seq"].is_null() {
            seen.push((e["seq"].as_u64().unwrap(), e["waiting"].as_bool().unwrap()));
        }
    }
    assert!(seen.iter().zip(1..).all(|(e, n)| e.0 == n), "{seen:?}");
    // it waits from one event on, the list's number is one of those, and the answer ends it
    let from = seen.iter().position(|e| e.1).unwrap();
    let to = seen.iter().rposition(|e| e.1).unwrap();
    assert!(seen[from..=to].iter().all(|e| e.1), "{seen:?}");
    let at = c["seq"].as_u64().unwrap();
    assert!((seen[from].0..=seen[to].0).contains(&at), "{at} {seen:?}");
    assert!(!seen.last().unwrap().1);
}

#[test]
fn only_an_open_request_of_the_latest_question_waits() {
    let held = json!({"role": "tool", "pending": {"id": "a"}});
    let done = json!({"role": "tool", "pending": {"id": "a"}, "decided": "denied"});
    let user = json!({"role": "user"});
    let wait = |t: &[&Value]| crate::turns::waiting(&t.iter().map(|v| (*v).clone()).collect::<Vec<_>>(), true);
    assert!(wait(&[&user, &held]));
    assert!(wait(&[&user, &held, &done]), "one of a batch");
    assert!(!wait(&[&user, &done]));
    // left behind by an Agent that was killed while it waited
    assert!(!wait(&[&user, &held, &user, &json!({"role": "assistant"})]));
    let task = json!({"role": "tool", "steps": [{"call": {}, "res": null}, {"call": {}, "res": held}]});
    assert!(wait(&[&user, &task]), "a subagent's request");
}

/// What is typed in a chat and not sent is there after a restart, and goes with the chat.
#[tokio::test]
async fn a_draft_outlives_the_agent_and_not_its_chat() {
    let mut r = Rig::new().await;
    let turns = json!([{"role": "user", "content": "q"}, {"role": "assistant", "content": "a"}]);
    let folder = json!({"path": r.dirs[0].path()});
    let id = r.ok(Method::POST, "/chats", json!({"folder": folder, "turns": turns})).await["id"].clone();
    let chat = format!("/chats/{}", id.as_str().unwrap());
    let picture = json!([{"name": "a.png", "size": 3, "image": "data:image/png;base64,AAAA"}]);
    r.ok(Method::PUT, &format!("{chat}/draft"), json!({"text": "half a thought", "files": picture})).await;
    r.ok(Method::PUT, "/chats/new/draft", json!({"text": "an idea"})).await;
    r.restart().await;
    let opened = r.ok(Method::GET, &chat, Value::Null).await;
    assert_eq!(opened["draft"], json!({"text": "half a thought", "files": picture}));
    assert_eq!(opened["turns"].as_array().unwrap().len(), 2);
    assert_eq!(r.ok(Method::GET, "/chats/new/draft", Value::Null).await["text"], "an idea");
    let listed = r.ok(Method::GET, "/chats", Value::Null).await;
    assert_eq!(listed["chats"].as_array().unwrap().len(), 1, "a draft is no chat");
    r.ok(Method::DELETE, &chat, Value::Null).await;
    let (status, _) = r.call(Method::PUT, &format!("{chat}/draft"), json!({"text": "late"})).await;
    assert_eq!(status, 404, "a change that arrives after the deletion leaves nothing behind");
}

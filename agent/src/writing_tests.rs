//! A file on the screen while its call is still being written: what the events carry, what a reader finds, and that
//! nothing of it is kept, sent or run.
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::response::IntoResponse;
use axum::routing::post;
use basalt_common::writing::Writing;
use serde_json::{json, Value};

use crate::agents;
use crate::app::{App, Sess};
use crate::loop_tests::{call_reply, frame, text_reply};
use crate::model::Endpoint;
use crate::paths::Paths;
use crate::runloop::{run, Ctx, Decision, Mode, Model, Outcome};
use crate::settings::Settings;
use crate::turns::Turns;

const PIECE: Duration = Duration::from_millis(8);

/// A model that sends each scripted reply frame by frame, as an engine does.
async fn slow_model(replies: Vec<Vec<String>>) -> Endpoint {
    let replies = Arc::new(Mutex::new(replies.into_iter().rev().collect::<Vec<_>>()));
    let chat = move || {
        let frames = replies.lock().unwrap().pop().unwrap_or_default();
        async move {
            let body = futures_util::stream::unfold(frames.into_iter(), |mut left| async move {
                let next = left.next()?;
                tokio::time::sleep(PIECE).await;
                Some((Ok::<_, std::convert::Infallible>(next), left))
            });
            ([("content-type", "text/event-stream")], axum::body::Body::from_stream(body)).into_response()
        }
    };
    let app = axum::Router::new().route("/v1/chat/completions", post(chat));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    Endpoint { host: "127.0.0.1".into(), port, fingerprint: None, token: "t".into() }
}

/// A round that writes `text` to `path`, in pieces of `size` characters.
fn in_pieces(path: &str, text: &str, size: usize) -> Vec<String> {
    let args: Vec<char> = format!(r#"{{"path": {}, "content": {}}}"#, json!(path), json!(text)).chars().collect();
    let call = |f: Value| frame(json!({"choices": [{"delta": {"tool_calls": [f]}}]}));
    let mut out =
        vec![call(json!({"index": 0, "id": "w", "type": "function", "function": {"name": "write", "arguments": ""}}))];
    out.extend(
        args.chunks(size).map(|p| call(json!({"index": 0, "function": {"arguments": p.iter().collect::<String>()}}))),
    );
    out.push(frame(json!({"choices": [{"delta": {}, "finish_reason": "tool_calls"}]})));
    out.push("data: [DONE]\n\n".into());
    out
}

struct Rig {
    app: Arc<App>,
    ctx: Arc<Ctx>,
    session: Arc<Sess>,
    agent: agents::Agent,
    dir: tempfile::TempDir,
    _data: tempfile::TempDir,
}

async fn rig(replies: Vec<Vec<String>>, mode: Mode, settings: Settings) -> Rig {
    let ep = slow_model(replies).await;
    let (data, dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let app = App::new(Paths::new(data.path().to_path_buf(), None), "box".into(), "tok".into()).unwrap();
    let id = crate::chats::new_id();
    let session = Arc::new(Sess {
        turns: Turns::new(vec![json!({"role": "user", "content": "go"})], Some((app.events.clone(), id.clone()))),
        id: id.clone(),
        folder: Default::default(),
        title: Default::default(),
        named: Default::default(),
        ephemeral: false,
        running: Default::default(),
        parked: Default::default(),
        saved: Default::default(),
        mode: Default::default(),
    });
    app.sessions.lock().unwrap().insert(id, session.clone());
    let model = Model { ep, name: "m".into(), think: None, max_context: 100_000, images: true, tz_min: 0 };
    let folder = app.work.add(dir.path().to_str().unwrap()).unwrap();
    let agent = agents::work(&folder, "box", false, &settings);
    let ctx = Ctx::new(app.clone(), model, settings);
    ctx.set_mode(mode);
    Rig { ctx, app, session, agent, dir, _data: data }
}

/// The chat as the app holds it: every event applied in order.
#[derive(Default)]
struct Screen {
    turns: Vec<Value>,
    writing: Writing,
    seq: u64,
    /// The types of the events, and how much of files they brought.
    seen: Vec<String>,
    brought: usize,
}
impl Screen {
    fn take(&mut self, e: &Value) {
        assert_eq!(e["seq"].as_u64(), Some(self.seq + 1), "an event is missing: {e}");
        self.seq += 1;
        let kind = e["type"].as_str().unwrap();
        self.seen.push(kind.into());
        self.writing.keep(&e["writing"]);
        match kind {
            "turns" => {
                self.turns.truncate(e["from"].as_u64().unwrap() as usize);
                self.turns.extend_from_slice(e["turns"].as_array().unwrap());
            }
            "writing" => {
                let at = e["turn"].as_u64().unwrap() as usize;
                let calls = e["calls"].as_array().unwrap();
                self.brought += calls.iter().map(|c| c["text"].as_str().map_or(0, str::len)).sum::<usize>();
                assert!(at < self.turns.len() && self.writing.grow(at, calls));
            }
            _ => {}
        }
    }
    /// The turn that writes, and its first file.
    fn file(&self) -> Option<(usize, &Value)> {
        self.writing.turns().next().map(|(turn, calls)| (turn, &calls[0]))
    }
}

fn page(lines: usize) -> String {
    (0..lines).map(|i| format!("line {i} \"quoted\" \\ é 😀\n")).collect()
}

#[tokio::test]
async fn a_file_grows_in_the_chat_and_reaches_the_disk_only_after_the_yes() {
    let text = page(150);
    let write = in_pieces("src/new.txt", &text, 20);
    let r = rig(vec![write, vec![text_reply("ok")]], Mode::Ask, Settings::default()).await;
    let mut events = r.app.events.subscribe();
    let (ctx, turns, agent) = (r.ctx.clone(), r.session.turns.clone(), r.agent.clone());
    let task = tokio::spawn(async move { run(&ctx, &turns, Some(&agent), true).await });
    let mut screen = Screen { turns: r.session.turns.snapshot(), ..Default::default() };
    let (mut lengths, mut read) = (vec![], None);
    let id = loop {
        let e = tokio::time::timeout(Duration::from_secs(20), events.recv()).await.unwrap().unwrap();
        let had = screen.file().is_some();
        screen.take(&e);
        if let Some(id) = screen.turns.iter().find_map(|t| t["pending"]["id"].as_str()) {
            break id.to_owned();
        }
        if let Some((turn, file)) = screen.file() {
            assert_eq!(turn, 1);
            let so_far = file["text"].as_str().unwrap_or_default();
            assert!(text.starts_with(so_far));
            assert_eq!((&file["tool"], &file["path"]), (&json!("write"), &json!("src/new.txt")));
            lengths.push(so_far.len());
            assert!(!r.dir.path().join("src").exists(), "nothing is written before the yes");
            if lengths.len() == 5 {
                // a chat opened now reads the text so far, and a chat saved now holds nothing of it
                read = Some(r.session.turns.observe(|_| r.session.turns.writing()));
                r.app.save(&r.session).unwrap();
                let kept = r.app.chats.get(&r.session.id).unwrap().turns;
                assert_eq!(kept.len(), 2);
                assert!(!json!(kept).to_string().contains("line 0"));
            }
            if let Some((writing, _)) = read.as_ref().filter(|(_, seq)| *seq == screen.seq) {
                let text = writing[0]["calls"][0]["text"].as_str().unwrap();
                assert!(text.starts_with(so_far), "a reader has at least what the events up to its number brought");
            }
        } else if had {
            assert!(screen.turns[1]["tool_calls"].is_array(), "the file gives way to its call in one change");
        }
    };
    assert!(lengths.len() > 8 && lengths.is_sorted(), "{lengths:?}");
    assert!(screen.seen.iter().filter(|k| *k == "writing").count() > 8);
    assert_eq!(screen.brought, *lengths.last().unwrap(), "each piece goes out once");
    assert!(r.ctx.decide(&id, Decision { yes: true, prefix: None, reason: String::new() }));
    assert_eq!(task.await.unwrap(), Outcome::Done);
    assert_eq!(std::fs::read_to_string(r.dir.path().join("src/new.txt")).unwrap(), text);
    assert_eq!(r.session.turns.writing(), json!([]));
    assert_eq!(r.session.turns.snapshot()[1]["tool_calls"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn a_call_that_comes_whole_shows_no_file() {
    let whole = in_pieces("a.txt", &page(20), 1 << 20);
    let r = rig(vec![whole, vec![text_reply("ok")]], Mode::Auto, Settings::default()).await;
    let mut events = r.app.events.subscribe();
    assert_eq!(run(&r.ctx, &r.session.turns, Some(&r.agent), true).await, Outcome::Done);
    r.session.turns.flush();
    let mut screen = Screen { turns: r.session.turns.snapshot()[..1].to_vec(), ..Default::default() };
    while let Ok(e) = events.try_recv() {
        screen.take(&e);
        assert!(screen.file().is_none(), "{e}");
    }
    assert_eq!(screen.turns, r.session.turns.snapshot());
    assert!(!screen.seen.contains(&"writing".to_owned()));
    assert!(r.dir.path().join("a.txt").exists());
}

#[tokio::test]
async fn a_file_cut_off_by_stop_an_error_or_the_limit_is_gone_and_never_written() {
    let whole = in_pieces("a.txt", &page(60), 20);
    let cut = |end: &[String]| [&whole[..40], end].concat();
    let limit = frame(json!({"choices": [{"delta": {}, "finish_reason": "length"}]}));
    for (reply, stop, left) in [
        (whole.clone(), true, "stopped"),
        (cut(&[]), false, "error"),
        (cut(&[limit, "data: [DONE]\n\n".into()]), false, "error"),
    ] {
        let r = rig(vec![reply], Mode::Auto, Settings::default()).await;
        let (ctx, turns, agent) = (r.ctx.clone(), r.session.turns.clone(), r.agent.clone());
        let task = tokio::spawn(async move { run(&ctx, &turns, Some(&agent), true).await });
        if stop {
            while r.session.turns.writing() == json!([]) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            r.ctx.stop();
        }
        assert_ne!(task.await.unwrap(), Outcome::Done);
        let turns = r.session.turns.snapshot();
        assert_eq!(turns.len(), 2, "{left}: {turns:?}");
        assert!(turns[1]["tool_calls"].is_null() && !turns[1][left].is_null());
        assert_eq!(r.session.turns.writing(), json!([]));
        assert!(!r.dir.path().join("a.txt").exists());
    }
}

#[tokio::test]
async fn a_file_starts_over_when_the_reply_is_asked_for_again() {
    let (first, second) = (page(60), page(80).replace("line", "row"));
    let cut = in_pieces("a.txt", &first, 20)[..40].to_vec();
    let whole = in_pieces("a.txt", &second, 20);
    let r = rig(vec![cut, whole, vec![text_reply("ok")]], Mode::Auto, Settings::default()).await;
    let mut events = r.app.events.subscribe();
    let mut screen = Screen { turns: r.session.turns.snapshot(), ..Default::default() };
    assert_eq!(run(&r.ctx, &r.session.turns, Some(&r.agent), true).await, Outcome::Done);
    r.session.turns.flush();
    let mut seen = [0, 0];
    while let Ok(e) = events.try_recv() {
        screen.take(&e);
        if let Some((_, file)) = screen.file() {
            let text = file["text"].as_str().unwrap_or_default();
            let at = [&first, &second].iter().position(|whole| whole.starts_with(text));
            seen[at.unwrap_or_else(|| panic!("two tries run into one: {text}"))] += 1;
        }
    }
    assert!(seen[0] > 2 && seen[1] > 5, "{seen:?}");
    assert_eq!(std::fs::read_to_string(r.dir.path().join("a.txt")).unwrap(), second);
}

#[tokio::test]
async fn a_file_a_subagent_writes_shows_on_its_task() {
    let text = page(60);
    let settings = Settings { subagents: true, subagents_edit: true, ..Settings::default() };
    let task = call_reply(&[("t", "task", r#"{"task":"write it"}"#)]);
    let write = in_pieces("sub.txt", &text, 20);
    let r =
        rig(vec![vec![task], write, vec![text_reply("written")], vec![text_reply("ok")]], Mode::Auto, settings).await;
    let mut events = r.app.events.subscribe();
    let mut screen = Screen { turns: r.session.turns.snapshot(), ..Default::default() };
    assert_eq!(run(&r.ctx, &r.session.turns, Some(&r.agent), true).await, Outcome::Done);
    r.session.turns.flush();
    let mut longest = 0;
    while let Ok(e) = events.try_recv() {
        screen.take(&e);
        if let Some((turn, file)) = screen.file() {
            assert_eq!(screen.turns[turn]["tool_call_id"], "t");
            longest = longest.max(file["text"].as_str().map_or(0, str::len));
        }
    }
    assert!(longest > text.len() / 2, "{longest} of {}", text.len());
    assert!(screen.file().is_none());
    assert_eq!(std::fs::read_to_string(r.dir.path().join("sub.txt")).unwrap(), text);
}

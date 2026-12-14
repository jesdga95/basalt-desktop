//! The settings against the loop: round limits, command limits, subagents (read-only and editing), the user's
//! instructions and AGENTS.md.
use std::time::Duration;

use serde_json::{json, Value};

use crate::agents::{self, AGENTS_MD_MAX};
use crate::loop_tests::{call_reply, rig, text_reply, Rig};
use crate::runloop::{run, Ctx, Decision, Outcome};
use crate::settings::Settings;

/// A rig whose context and agent use `st`.
async fn with(replies: Vec<&str>, st: Settings) -> (Rig, agents::Agent) {
    let mut r = rig(replies).await;
    r.ctx = Ctx::new(r.app.clone(), r.ctx.model.clone(), st.clone());
    let f = r.app.work.add(r.dir.path().to_str().unwrap()).unwrap();
    let a = agents::work(&f, "box", r.ctx.model.auto, false, &st);
    (r, a)
}

fn system_of(sent: &Value) -> String {
    sent["messages"][0]["content"].as_str().unwrap().to_string()
}

fn tool_names(a: &agents::Agent) -> Vec<String> {
    a.tools.iter().map(|t| t["function"]["name"].as_str().unwrap().to_string()).collect()
}

#[tokio::test]
async fn the_assistants_rounds_come_from_the_settings_and_the_last_round_message_only_with_a_limit() {
    let again = call_reply(&[("x", "list", "{}")]);
    let st = Settings { tool_rounds: 2, ..Settings::default() };
    let (r, agent) = with(vec![&again, &again, &again], st).await;
    assert_eq!(agent.max_rounds, 2);
    assert_eq!(run(&r.ctx, &r.turns, Some(&agent), true).await, Outcome::Capped);
    let sent = r.script.lock().unwrap().1.clone();
    assert_eq!(sent.len(), 3);
    assert!(sent[2].get("tools").is_none());
    assert_eq!(sent[2]["messages"].as_array().unwrap().last().unwrap()["content"], agent.last_round);

    // 0 is no limit: thirty rounds of tools, then the answer, and the budget message is never sent
    let mut replies: Vec<String> = (0..30).map(|_| again.clone()).collect();
    replies.push(text_reply("done"));
    let (r, agent) = with(replies.iter().map(String::as_str).collect(), Settings::default()).await;
    assert_eq!(agent.max_rounds, 0);
    assert_eq!(run(&r.ctx, &r.turns, Some(&agent), true).await, Outcome::Done);
    let sent = r.script.lock().unwrap().1.clone();
    assert_eq!(sent.len(), 31);
    assert!(sent.iter().all(|b| b.get("tools").is_some() && !b["messages"].to_string().contains(agent.last_round)));
}

#[tokio::test]
async fn saltys_rounds_stay_fixed() {
    assert_eq!(agents::salty().max_rounds, 6);
}

#[tokio::test]
async fn a_subagents_rounds_come_from_the_settings() {
    let ask = call_reply(&[("t1", "task", r#"{"task":"look"}"#)]);
    let again = call_reply(&[("x", "list", "{}")]);
    let st = Settings { subagent_rounds: 1, ..Settings::default() };
    let (r, agent) = with(vec![&ask, &again, &again, &text_reply("final")], st).await;
    assert_eq!(run(&r.ctx, &r.turns, Some(&agent), true).await, Outcome::Done);
    let sent = r.script.lock().unwrap().1.clone();
    // the subagent's second round is its last: no tools, and it is told
    assert!(sent[2].get("tools").is_none());
    assert!(sent[2]["messages"].to_string().contains(agent.last_round));
    assert!(r.turns.snapshot()[2]["content"].as_str().unwrap().contains("kept calling tools"));
}

#[cfg(unix)]
#[tokio::test]
async fn a_command_ends_at_the_settings_time_limit_and_keeps_the_settings_output_size() {
    let call = call_reply(&[("r1", "run", r#"{"command":"seq 1 6000; sleep 30"}"#)]);
    let st = Settings { command_timeout_s: 1, command_output_kb: 4, ..Settings::default() };
    let (mut r, agent) = with(vec![&call, &text_reply("ok")], st.clone()).await;
    r.ctx = Ctx::new(r.app.clone(), crate::runloop::Model { auto: true, ..r.ctx.model.clone() }, st);
    let t0 = std::time::Instant::now();
    assert_eq!(run(&r.ctx, &r.turns, Some(&agent), true).await, Outcome::Done);
    assert!(t0.elapsed() < Duration::from_secs(10));
    let t = r.turns.snapshot();
    assert_eq!(t[2]["note"], "stopped at the time limit");
    let out = t[2]["output"].as_str().unwrap();
    assert!(out.contains("bytes left out") || out.len() > 4096, "the live output is the tail; the result is clipped");
    let content = t[2]["content"].as_str().unwrap();
    assert!(content.contains("bytes left out") && content.len() < 5000, "{}", content.len());
}

#[tokio::test]
async fn without_subagents_the_assistant_has_no_task_tool_and_a_call_to_it_is_refused() {
    let ask = call_reply(&[("t1", "task", r#"{"task":"look"}"#)]);
    let st = Settings { subagents: false, ..Settings::default() };
    let (r, agent) = with(vec![&ask, &text_reply("ok")], st).await;
    assert!(!tool_names(&agent).contains(&"task".to_string()));
    assert!(!agent.prompt.contains("task"));
    assert_eq!(run(&r.ctx, &r.turns, Some(&agent), true).await, Outcome::Done);
    assert!(r.turns.snapshot()[2]["content"].as_str().unwrap().starts_with("Error:"));
    let sent = r.script.lock().unwrap().1.clone();
    assert!(!sent[0]["tools"].to_string().contains("\"task\""));
}

#[tokio::test]
async fn a_subagent_can_edit_only_when_the_settings_say_so() {
    let f = rig(vec![]).await;
    let folder = f.app.work.add(f.dir.path().to_str().unwrap()).unwrap();
    let read_only = agents::subagent(&folder, &Settings::default(), false);
    assert_eq!(tool_names(&read_only), ["read", "search", "list"]);
    let st = Settings { subagents_edit: true, ..Settings::default() };
    let sub = agents::subagent(&folder, &st, false);
    assert_eq!(tool_names(&sub), ["read", "search", "list", "write", "edit", "run"]);
    assert!(sub.prompt.contains("wait for the user's approval"));
    // its tasks never run side by side
    let work = agents::work(&folder, "box", false, false, &st);
    assert!(!work.parallel(&json!({"function": {"name": "task"}})));
    assert!(agents::work(&folder, "box", false, false, &Settings::default())
        .parallel(&json!({"function": {"name": "task"}})));
}

/// Wait until the task turn shows a held action in its steps; its id.
async fn held_in_steps(r: &Rig) -> String {
    loop {
        let t = r.turns.snapshot();
        if let Some(id) = t
            .iter()
            .flat_map(|x| x["steps"].as_array().cloned().unwrap_or_default())
            .find_map(|s| s["res"]["pending"]["id"].as_str().map(String::from))
        {
            return id;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn a_subagents_edit_waits_in_the_chat_and_its_steps_show_under_the_task() {
    let ask = call_reply(&[("t1", "task", r#"{"task":"change old to new"}"#)]);
    let edit = call_reply(&[("e1", "edit", r#"{"path":"a.txt","old":"old","new":"new"}"#)]);
    let st = Settings { subagents_edit: true, ..Settings::default() };
    let (r, agent) = with(vec![&ask, &edit, &text_reply("changed it"), &text_reply("all done")], st).await;
    let (ctx, turns, a2) = (r.ctx.clone(), r.turns.clone(), agent.clone());
    let task = tokio::spawn(async move { run(&ctx, &turns, Some(&a2), true).await });
    let id = held_in_steps(&r).await;
    assert_eq!(std::fs::read_to_string(r.dir.path().join("a.txt")).unwrap(), "old\n");
    // the card is what the chat's own edits show: the file and its diff
    let steps = r.turns.snapshot()[2]["steps"].clone();
    assert_eq!(steps[0]["call"]["function"]["name"], "edit");
    assert_eq!(steps[0]["res"]["pending"]["path"], "a.txt");
    assert!(r.ctx.decide(&id, Decision { yes: true, prefix: None, reason: String::new() }));
    assert_eq!(task.await.unwrap(), Outcome::Done);
    assert_eq!(std::fs::read_to_string(r.dir.path().join("a.txt")).unwrap(), "new\n");
    let t = r.turns.snapshot();
    assert_eq!(t[2]["content"], "changed it");
    assert_eq!(t[2]["steps"][0]["res"]["decided"], "approved");
    assert_eq!(t[2]["steps"][0]["res"]["edit"]["added"], 1);
    assert_eq!(t[2]["note"], "1 step");
}

#[tokio::test]
async fn stop_denies_what_a_subagent_holds_and_ends_the_question() {
    let ask = call_reply(&[("t1", "task", r#"{"task":"change old to new"}"#)]);
    let edit = call_reply(&[("e1", "edit", r#"{"path":"a.txt","old":"old","new":"new"}"#)]);
    let st = Settings { subagents_edit: true, ..Settings::default() };
    let (r, agent) = with(vec![&ask, &edit, &text_reply("never")], st).await;
    let (ctx, turns) = (r.ctx.clone(), r.turns.clone());
    let task = tokio::spawn(async move { run(&ctx, &turns, Some(&agent), true).await });
    held_in_steps(&r).await;
    r.ctx.stop();
    assert_eq!(task.await.unwrap(), Outcome::Stopped);
    assert_eq!(std::fs::read_to_string(r.dir.path().join("a.txt")).unwrap(), "old\n");
    let t = r.turns.snapshot();
    assert_eq!(t[2]["steps"][0]["res"]["decided"], "denied");
    assert_eq!(t.last().unwrap()["stopped"], true);
}

#[tokio::test]
async fn the_users_instructions_go_to_the_assistant_and_its_subagents_not_to_salty() {
    let st =
        Settings { system_prompt: "  Always answer in French.  ".into(), subagents_edit: true, ..Settings::default() };
    let r = rig(vec![]).await;
    let f = r.app.work.add(r.dir.path().to_str().unwrap()).unwrap();
    for p in [agents::work(&f, "box", false, false, &st).prompt, agents::subagent(&f, &st, false).prompt] {
        assert!(p.ends_with("Always answer in French."), "{p}");
    }
    assert!(!agents::salty().prompt.contains("French"));
    // none set: nothing is added
    assert!(!agents::work(&f, "box", false, false, &Settings::default()).prompt.contains("own instructions"));
}

#[tokio::test]
async fn agents_md_is_loaded_when_on_and_present() {
    let r = rig(vec![]).await;
    let f = r.app.work.add(r.dir.path().to_str().unwrap()).unwrap();
    let on = Settings::default();
    let off = Settings { read_agents_md: false, ..Settings::default() };
    // missing: nothing is added, and nothing fails
    assert!(!agents::work(&f, "box", false, false, &on).prompt.contains("AGENTS.md"));
    std::fs::write(r.dir.path().join("AGENTS.md"), "Run cargo test before you finish.\n").unwrap();
    let p = agents::work(&f, "box", false, false, &on).prompt;
    assert!(p.contains("The folder's AGENTS.md") && p.contains("Run cargo test before you finish."), "{p}");
    assert!(!agents::work(&f, "box", false, false, &off).prompt.contains("cargo test"));
    // a read-only subagent does not get it; one that edits does
    assert!(!agents::subagent(&f, &on, false).prompt.contains("cargo test"));
    let edits = Settings { subagents_edit: true, ..Settings::default() };
    assert!(agents::subagent(&f, &edits, false).prompt.contains("cargo test"));
    // the text reaches the model in the system message
    let (r2, agent) = with(vec![&text_reply("ok")], on).await;
    std::fs::write(r2.dir.path().join("AGENTS.md"), "Use tabs.\n").unwrap();
    let f2 = r2.app.work.add(r2.dir.path().to_str().unwrap()).unwrap();
    let agent2 = agents::work(&f2, "box", false, false, &Settings::default());
    assert!(agent.prompt != agent2.prompt);
    assert_eq!(run(&r2.ctx, &r2.turns, Some(&agent2), true).await, Outcome::Done);
    assert!(system_of(&r2.script.lock().unwrap().1[0]).contains("Use tabs."));
}

#[tokio::test]
async fn a_long_agents_md_is_cut_and_says_so_and_a_link_out_of_the_folder_is_not_followed() {
    let r = rig(vec![]).await;
    let f = r.app.work.add(r.dir.path().to_str().unwrap()).unwrap();
    std::fs::write(r.dir.path().join("AGENTS.md"), "é".repeat(AGENTS_MD_MAX)).unwrap();
    let t = agents::agents_md_of(&f).unwrap();
    assert!(t.contains("only its first 16 KB are shown"), "{}", &t[t.len() - 80..]);
    assert!(t.len() < AGENTS_MD_MAX + 100 && !t.contains('\u{fffd}'));
    #[cfg(unix)]
    {
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("secret.md"), "outside").unwrap();
        std::fs::remove_file(r.dir.path().join("AGENTS.md")).unwrap();
        std::os::unix::fs::symlink(outside.path().join("secret.md"), r.dir.path().join("AGENTS.md")).unwrap();
        assert!(agents::agents_md_of(&f).is_none());
    }
}

#[tokio::test]
async fn the_settings_and_allowed_commands_are_served_to_the_app() {
    let data = tempfile::tempdir().unwrap();
    let app =
        crate::app::App::new(crate::paths::Paths::new(data.path().to_path_buf(), None), "box".into(), "tok".into())
            .unwrap();
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(std::future::IntoFuture::into_future(axum::serve(l, crate::api::router(app.clone()))));
    let c = reqwest::Client::new();
    let call = |m: reqwest::Method, p: &str| c.request(m, format!("{base}{p}")).bearer_auth("tok");
    let got: Value = call(reqwest::Method::GET, "/a/v1/settings").send().await.unwrap().json().await.unwrap();
    assert_eq!(got["tool_rounds"], 0);
    assert_eq!(got["command_timeout_s"], 600);
    let put = call(reqwest::Method::PATCH, "/a/v1/settings").json(&json!({"tool_rounds": 12, "subagents": false}));
    let after: Value = put.send().await.unwrap().json().await.unwrap();
    assert_eq!((after["tool_rounds"].clone(), after["subagents"].clone()), (json!(12), json!(false)));
    assert_eq!(app.settings.get().tool_rounds, 12);
    let bad =
        call(reqwest::Method::PATCH, "/a/v1/settings").json(&json!({"command_output_kb": 7})).send().await.unwrap();
    assert_eq!(bad.status(), 400);
    // an allowed command is listed with its folder, and taken back
    let dir = tempfile::tempdir().unwrap();
    let f = app.work.add(dir.path().to_str().unwrap()).unwrap();
    app.work.allow(&f.id, "cargo test").unwrap();
    let list: Value = call(reqwest::Method::GET, "/a/v1/folders").send().await.unwrap().json().await.unwrap();
    assert_eq!(list["folders"][0]["allow"], json!(["cargo test"]));
    let del =
        call(reqwest::Method::DELETE, &format!("/a/v1/folders/{}/allow", f.id)).json(&json!({"prefix": "cargo test"}));
    assert!(del.send().await.unwrap().status().is_success());
    assert!(app.work.folder(&f.id).unwrap().allow.is_empty());
}

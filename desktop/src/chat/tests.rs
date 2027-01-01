use super::*;
#[test]
fn a_refused_message_goes_back_ahead_of_the_new_draft() {
    let mut s = State::default();
    ready(&mut s);
    s.chat.id = "c".into();
    s.chat.folder = json!({"id":"f"});
    s.chat.files.push(json!({"name":"old"}));
    s.fields.insert("message", "first".into());
    s.send(false);
    s.fields.insert("message", "second".into());
    s.send(false);
    assert_eq!(requests(&s), ["POST /a/v1/chats/c/send"], "one after another, in order");
    assert!(s.chat.streaming && s.waits(false));
    s.chat.files.push(json!({"name":"new"}));
    s.fields.insert("message", "draft".into());
    let id = s.outbox.pop().unwrap()["id"].clone();
    s.receive(json!({"id":id,"reply":{"ok":false,"error":"no"}}));
    assert_eq!(s.field("message"), "first\nsecond\ndraft");
    assert_eq!(s.chat.files, [json!({"name":"old"}), json!({"name":"new"})]);
    assert!(!s.chat.streaming && !s.waits(false));
}
#[test]
fn follow_only_new_successful_writes_and_respect_other_panels() {
    let mut s = State::default();
    s.chat.id = "c".into();
    s.chat.folder = json!({"id":"f"});
    s.page = Page::Chat;
    let patch = |id, content| json!({"type":"turns","chat":"c","from":0,"len":1,"turns":[{"role":"tool","tool_call_id":id,"edit":{"path":"a.rs"},"content":content}]});
    s.agent_event(&patch("1", "Error writing"));
    assert!(s.outbox.is_empty());
    s.panel = Panel::Changes;
    s.agent_event(&patch("2", "ok"));
    s.panel = Panel::Closed;
    s.agent_event(&patch("2", "ok"));
    assert!(s.outbox.is_empty());
    s.agent_event(&patch("3", "ok"));
    s.agent_event(&patch("3", "ok"));
    assert_eq!(s.outbox.len(), 1);
    assert_eq!(s.field("view-path"), "a.rs");
}
#[test]
fn the_panel_keeps_what_the_user_chose_until_the_next_message() {
    let mut s = State::default();
    ready(&mut s);
    s.chat.id = "c".into();
    s.chat.folder = json!({"id":"f"});
    s.page = Page::Chat;
    let mut call = 0;
    let mut edit = |s: &mut State, path: &str| {
        call += 1;
        let turn = json!({"role":"tool","tool_call_id":call.to_string(),"edit":{"path":path},"content":"ok"});
        s.agent_event(&json!({"type":"turns","chat":"c","from":0,"len":1,"turns":[turn]}));
    };
    let read = |s: &mut State, content: &str| {
        let id = s.outbox.pop().unwrap()["id"].clone();
        s.receive(json!({"id":id,"reply":{"ok":true,"value":{"text":content}}}));
    };
    edit(&mut s, "a.rs");
    read(&mut s, "one");
    // the open file is read again in its place
    let shown = s.project.viewer_generation;
    edit(&mut s, "a.rs");
    assert_eq!((text(&s.data("viewer")["text"]), s.project.viewer_generation), ("one", shown));
    read(&mut s, "two");
    assert_eq!(s.data("viewer")["text"], "two");
    assert!(s.project.viewer_generation > shown);
    // back to the list, another file, the output of a command, a closed panel: none of them is replaced
    s.close_file();
    edit(&mut s, "a.rs");
    assert!(s.data("viewer").is_null() && s.outbox.is_empty());
    s.open_file("b.rs".into());
    read(&mut s, "mine");
    edit(&mut s, "a.rs");
    assert_eq!((s.field("view-path"), s.outbox.len()), ("b.rs", 0));
    // the user's file is kept up to date too
    edit(&mut s, "b.rs");
    read(&mut s, "edited");
    assert_eq!(s.data("viewer")["text"], "edited");
    s.open_output("run-1");
    s.outbox.clear();
    edit(&mut s, "a.rs");
    assert_eq!((s.open_output_name(), s.outbox.len()), (Some("run-1"), 0));
    s.show_panel(Panel::Files);
    s.outbox.clear();
    edit(&mut s, "a.rs");
    assert_eq!((s.panel, s.outbox.len()), (Panel::Closed, 0));
    // the reply to the next message is followed again
    s.fields.insert("message", "go on".into());
    s.send(false);
    s.outbox.clear();
    edit(&mut s, "a.rs");
    assert_eq!((s.panel, s.field("view-path")), (Panel::Files, "a.rs"));
}
#[test]
fn patches_replace_only_the_changed_tail() {
    let mut t = vec![json!(1), json!(2)];
    assert!(patch(&mut t, &json!({"from":1,"len":3,"turns":[3,4]})));
    assert_eq!(t, vec![json!(1), json!(3), json!(4)]);
    assert!(!patch(&mut t, &json!({"from":6,"len":7,"turns":[1]})));
}
#[test]
fn a_file_grows_by_its_pieces_goes_with_its_call_and_a_missing_piece_reads_the_chat_again() {
    let mut s = State::default();
    s.chat.id = "c".into();
    s.chat.turns = vec![json!({"role":"user"}), json!({"role":"assistant","content":""})];
    let piece = |seq: u64, piece: V| json!({"type":"writing","chat":"c","seq":seq,"turn":1,"streaming":true,"writing":[1],"calls":[piece]});
    s.agent_event(&piece(1, json!({"i":0,"tool":"write","path":"a.rs","text":"fn "})));
    s.agent_event(&piece(2, json!({"i":0,"text":"main"})));
    let file = json!([{"turn":1,"calls":[{"tool":"write","path":"a.rs","text":"fn main"}]}]);
    assert_eq!(s.chat.writing.read(), file);
    s.agent_event(&piece(2, json!({"i":0,"text":"again"})));
    assert!(s.outbox.is_empty());
    s.agent_event(&piece(3, json!({"i":4,"text":"lost"})));
    assert_eq!(s.outbox.len(), 1);
    let read = s.outbox.remove(0);
    assert_eq!(read["args"][1], "/a/v1/chats/c");
    // the chat as it is read holds the file so far; the event that brings the call takes it away
    let turns = s.chat.turns.clone();
    let chat = json!({"id":"c","turns":turns,"writing":file,"streaming":true,"seq":5});
    s.receive(json!({"id":read["id"],"reply":{"ok":true,"value":chat}}));
    assert_eq!(s.chat.writing.read(), file);
    let turn = |seq: u64, turn: V| json!({"type":"turns","chat":"c","seq":seq,"streaming":true,"from":1,"len":2,"turns":[turn]});
    let mut still = turn(6, json!({"role":"assistant","content":"","stats":"9 tokens"}));
    still["writing"] = json!([1]);
    s.agent_event(&still);
    assert_eq!(s.chat.writing.read(), file);
    s.agent_event(&turn(7, json!({"role":"assistant","content":"","tool_calls":[{"id":"w"}]})));
    assert!(s.chat.writing.is_empty());
    // the file of a chat that is not open changes nothing here
    s.outbox.clear();
    s.agent_event(&json!({"type":"writing","chat":"d","seq":9,"turn":1,"streaming":true,"writing":[1],"calls":[]}));
    assert!(s.outbox.is_empty() && s.chat.writing.is_empty());
}
#[test]
fn held_tools_include_workers_and_never_answer_twice() {
    let mut s = State::default();
    s.chat.id = "c".into();
    s.chat.turns = vec![json!({"role":"tool","steps":[{"res":{"role":"tool","pending":{"id":"one"}}}]})];
    s.decide(false, "one".into(), false, None);
    s.decide(false, "one".into(), true, None);
    assert_eq!(s.outbox.len(), 1);
    assert_eq!(s.outbox[0]["args"][2]["approve"], false);
}
fn requests(s: &State) -> Vec<String> {
    let line = |r: &V| format!("{} {}", r["args"][0].as_str().unwrap_or_default(), text(&r["args"][1]));
    let reloads = ["GET /a/v1/chats", "GET /a/v1/folders"];
    s.outbox.iter().map(line).filter(|r| !reloads.contains(&r.as_str())).collect()
}
/// Answer the oldest request that asked for `route` with `value`.
fn answer(s: &mut State, route: &str, value: V) {
    let at = s.outbox.iter().position(|r| r["args"][1] == route).unwrap_or_else(|| panic!("no request for {route}"));
    let id = s.outbox.remove(at)["id"].clone();
    s.receive(json!({"id":id,"reply":{"ok":true,"value":value}}));
}
fn ready(s: &mut State) {
    s.server = json!({"state":"running"});
    s.frame = json!({"models":[{"id":"ready","status":{"value":"loaded"}}]});
}
fn status(chat: &str, seq: u64, streaming: bool) -> V {
    json!({"type":"status","chat":chat,"seq":seq,"streaming":streaming})
}
fn say(chat: &str, seq: u64, content: &str) -> V {
    json!({"type":"turns","chat":chat,"seq":seq,"from":1,"len":2,"turns":[{"role":"assistant","content":content}]})
}
fn snapshot(id: &str, seq: u64, streaming: bool, content: &str) -> V {
    let turns = [json!({"role":"user","content":"q"}), json!({"role":"assistant","content":content})];
    json!({"id":id,"title":"T","folder":{"id":"f"},"turns":turns,"streaming":streaming,"seq":seq})
}
#[test]
fn opening_another_chat_or_a_new_one_never_stops_a_reply() {
    let mut s = State::default();
    s.chat.id = "a".into();
    s.chat.streaming = true;
    s.open_chat("b".into());
    answer(&mut s, "/a/v1/chats/b", snapshot("b", 0, false, "x"));
    s.open_chat(String::new());
    assert!(!requests(&s).iter().any(|r| r.ends_with("/stop")), "{:?}", requests(&s));
}
#[test]
fn a_branch_is_named_after_its_chat_and_holds_the_turns_up_to_the_reply() {
    let mut s = State::default();
    for title in ["Fix the parser", "Branch: Fix the parser"] {
        s.chat.title = title.into();
        s.chat.turns = vec![json!({"role":"user"}), json!({"role":"assistant"}), json!({"role":"user"})];
        s.branch_chat(2);
        let asked = &s.outbox.last().unwrap()["args"];
        assert_eq!(asked[2]["title"], "Branch: Fix the parser");
        assert_eq!(list(&asked[2]["turns"]).len(), 2);
    }
}
#[test]
fn a_reply_that_ends_while_its_chat_is_being_reopened_leaves_the_composer_usable() {
    let mut s = State::default();
    s.chat.id = "a".into();
    s.chat.streaming = true;
    s.open_chat("b".into());
    answer(&mut s, "/a/v1/chats/b", snapshot("b", 0, false, "x"));
    s.open_chat("a".into());
    // The end of the reply reaches the app before the answer that was read while it still ran.
    s.agent_event(&status("a", 6, false));
    answer(&mut s, "/a/v1/chats/a", snapshot("a", 5, true, "ab"));
    assert!(!s.chat.streaming);
    assert_eq!(s.chat.id, "a");
}
#[test]
fn coming_back_continues_the_live_text_without_loss_or_repeats() {
    let mut s = State::default();
    s.chat.id = "b".into();
    s.open_chat("a".into());
    // before the snapshot (stale), after it, and the end
    s.agent_event(&say("a", 4, "a"));
    s.agent_event(&say("a", 6, "abc"));
    s.agent_event(&say("a", 7, "abcd"));
    answer(&mut s, "/a/v1/chats/a", snapshot("a", 5, true, "ab"));
    assert_eq!(s.chat.turns.len(), 2);
    assert_eq!(s.chat.turns[1]["content"], "abcd");
    assert!(s.chat.streaming);
    // a duplicate or an old patch never takes text back
    s.agent_event(&say("a", 6, "abc"));
    assert_eq!(s.chat.turns[1]["content"], "abcd");
    s.agent_event(&say("a", 8, "abcde"));
    s.agent_event(&status("a", 9, false));
    assert_eq!(s.chat.turns[1]["content"], "abcde");
    assert!(!s.chat.streaming);
}
#[test]
fn a_missed_event_reads_the_chat_again() {
    let mut s = State::default();
    s.chat.id = "a".into();
    s.chat.streaming = true;
    s.open_chat("b".into());
    answer(&mut s, "/a/v1/chats/b", snapshot("b", 0, false, "x"));
    s.open_chat("a".into());
    answer(&mut s, "/a/v1/chats/a", snapshot("a", 5, true, "ab"));
    s.agent_event(&say("a", 6, "abc"));
    // 7 is lost
    s.agent_event(&say("a", 8, "abcde"));
    assert_eq!(requests(&s), ["GET /a/v1/chats/a"]);
    s.agent_event(&status("a", 9, false));
    answer(&mut s, "/a/v1/chats/a", snapshot("a", 8, true, "abcde"));
    assert_eq!(s.chat.turns[1]["content"], "abcde");
    assert!(!s.chat.streaming, "the end that came while it was read is applied after");
}
#[test]
fn a_new_connection_to_the_agent_reads_the_open_chat_again() {
    let mut s = State::default();
    s.chat.id = "a".into();
    s.chat.streaming = true;
    // the Agent stopped and came back: its replies are gone
    s.agent_event(&json!({"type":"resync"}));
    assert!(requests(&s).contains(&"GET /a/v1/chats/a".to_string()), "{:?}", requests(&s));
    answer(&mut s, "/a/v1/chats/a", snapshot("a", 0, false, "ab"));
    assert!(!s.chat.streaming);
    assert_eq!(s.chat.turns[1]["content"], "ab");
}
#[test]
fn switching_chats_keeps_the_screen_until_the_other_one_is_read() {
    let mut s = State::default();
    s.chat.id = "a".into();
    s.chat.turns = vec![json!({"role":"user","content":"q"})];
    s.open_chat("b".into());
    assert_eq!((s.chat.id.as_str(), s.chat.turns.len()), ("a", 1));
    answer(&mut s, "/a/v1/chats/b", snapshot("b", 0, false, "x"));
    assert_eq!((s.chat.id.as_str(), s.chat.turns.len()), ("b", 2));
    // two clicks in a row: the one read last wins, an older answer is dropped
    s.open_chat("c".into());
    s.open_chat("a".into());
    answer(&mut s, "/a/v1/chats/c", snapshot("c", 0, false, "x"));
    assert_eq!(s.chat.id, "b");
    answer(&mut s, "/a/v1/chats/a", snapshot("a", 0, false, "x"));
    assert_eq!(s.chat.id, "a");
    // a click on the chat that is open drops a pending switch
    s.open_chat("b".into());
    s.open_chat("a".into());
    answer(&mut s, "/a/v1/chats/b", snapshot("b", 0, false, "x"));
    assert_eq!(s.chat.id, "a");
}
/// What the Agent says of a chat's queue.
fn queue(chat: &str, seq: u64, waiting: &[&str], due: V) -> V {
    let items: Vec<_> =
        waiting.iter().map(|t| json!({"id":format!("q_{t}"),"text":t,"files":[],"model":"ready"})).collect();
    json!({"type":"queue","chat":chat,"seq":seq,"streaming":due.is_null(),"queue":items,"paused":false,"due":due})
}
#[test]
fn a_chat_that_is_due_gets_its_reply_also_in_the_background() {
    let mut s = State::default();
    ready(&mut s);
    s.chat.id = "b".into();
    s.panel = crate::state::Panel::Browser;
    s.agent_event(&queue("a", 3, &["next"], json!("gone")));
    let sent = s.outbox.pop().unwrap();
    assert_eq!(sent["args"][1], "/a/v1/chats/a/send");
    let body = &sent["args"][2];
    assert_ne!(body["browser"], true);
    assert_eq!((&body["resume"], &body["model"], &sent["args"][3]), (&json!(true), &json!("ready"), &json!(true)));
    // the open one shows its reply at once, and asks only once
    s.agent_event(&queue("b", 1, &["next"], json!("ready")));
    s.resume_due();
    assert_eq!(requests(&s), ["POST /a/v1/chats/b/send"]);
    assert!(s.chat.streaming);
    // nothing was left to answer
    let id = s.outbox.pop().unwrap()["id"].clone();
    s.receive(json!({"id":id,"reply":{"ok":true,"value":{"id":"b","seq":1,"streaming":false}}}));
    assert!(!s.chat.streaming);
}
/// The changes to waiting messages that are on their way, taken out of the requests: one of a chat at a time.
fn changes(s: &mut State) -> Vec<V> {
    s.outbox.extract_if(.., |r| text(&r["args"][1]).contains("/queue/")).collect()
}
#[test]
fn a_waiting_message_is_changed_in_its_row_while_it_is_held() {
    let mut s = State::default();
    s.chat.id = "a".into();
    s.chat.streaming = true;
    s.agent_event(&queue("a", 1, &["one", "two"], V::Null));
    s.fields.insert("message", "draft".into());
    s.edit_queued(false, "q_two");
    assert_eq!((s.field("edit-message"), s.focus), ("two", Some("edit-message")));
    // the Agent takes each change before the next one goes out
    let change = |s: &mut State| {
        let sent = changes(s);
        let [r] = &sent[..] else { panic!("not one change: {sent:?}") };
        s.receive(json!({"id":r["id"],"reply":{"ok":true,"value":{}}}));
        (r["args"][0].clone(), text(&r["args"][1]).to_owned(), r["args"][2].clone())
    };
    let route = |id: &str| format!("/a/v1/chats/a/queue/{id}");
    assert_eq!(change(&mut s), (json!("PATCH"), route("q_two"), json!({"held":true})));
    s.fields.insert("edit-message", " ".into());
    s.submit_edit(false);
    assert!(changes(&mut s).is_empty(), "never an empty message");
    s.fields.insert("edit-message", "zwei ".into());
    s.submit_edit(false);
    assert_eq!(change(&mut s), (json!("PATCH"), route("q_two"), json!({"text":"zwei","held":false})));
    assert_eq!((s.field("message"), s.chat.queue.editing.is_none()), ("draft", true));
    // cancelled, or the chat is left: it goes on waiting as it was
    s.edit_queued(false, "q_one");
    s.cancel_edit(false);
    s.edit_queued(false, "q_one");
    s.leave();
    let held: Vec<_> = (0..4).map(|_| change(&mut s).2["held"].clone()).collect();
    assert_eq!(held, [json!(true), json!(false), json!(true), json!(false)]);
    // it went out after all: the row is gone, and with it the field
    s.edit_queued(false, "q_one");
    s.agent_event(&queue("a", 2, &["two"], V::Null));
    assert!(s.chat.queue.editing.is_none() && s.field("edit-message").is_empty());
    change(&mut s);
    s.send_queued_now(false, "q_two");
    s.move_queued(false, "q_two", 0);
    s.delete_queued(false, "q_two");
    assert_eq!(change(&mut s).2, json!({"now":true}));
    assert_eq!(change(&mut s).2, json!({"at":0}));
    assert_eq!(change(&mut s).0, "DELETE");
}
#[test]
fn changes_to_a_waiting_message_go_in_order_and_end_with_its_deletion() {
    let mut s = State::default();
    s.chat.id = "a".into();
    s.agent_event(&queue("a", 1, &["one", "two"], V::Null));
    s.edit_queued(false, "q_one");
    s.fields.insert("edit-message", "eins".into());
    s.submit_edit(false);
    s.delete_queued(false, "q_one");
    // clicked again before the Agent answered
    s.delete_queued(false, "q_one");
    s.edit_queued(false, "q_one");
    s.release_queued(false);
    // another chat has a line of its own, and this one goes on when it is left
    s.chat.id = "b".into();
    s.delete_queued(false, "q_x");
    s.chat.id = "a".into();
    let answer = |s: &mut State, r: &V, reply: V| {
        s.receive(json!({"id":r["id"],"reply":reply}));
        format!("{} {} {}", text(&r["args"][0]), text(&r["args"][1]), r["args"][2])
    };
    let ok = json!({"ok":true,"value":{}});
    let sent = changes(&mut s);
    assert_eq!(sent.len(), 2);
    assert_eq!(answer(&mut s, &sent[0], ok.clone()), r#"PATCH /a/v1/chats/a/queue/q_one {"held":true}"#);
    assert_eq!(answer(&mut s, &sent[1], ok.clone()), "DELETE /a/v1/chats/b/queue/q_x {}");
    // a refused change is said and holds nothing up
    let sent = changes(&mut s);
    assert_eq!(sent.len(), 1);
    let patch = answer(&mut s, &sent[0], json!({"ok":false,"error":"no"}));
    assert!(patch.starts_with("PATCH") && patch.contains("eins") && s.error == "no", "{patch}");
    s.error.clear();
    let sent = changes(&mut s);
    assert_eq!(sent.len(), 1);
    assert_eq!(answer(&mut s, &sent[0], ok), "DELETE /a/v1/chats/a/queue/q_one {}");
    assert_eq!(s.chat.queue.items.len(), 1, "the row is gone before the Agent's event");
    assert!(
        changes(&mut s).is_empty() && s.changing.is_empty() && s.error.is_empty() && s.chat.queue.editing.is_none()
    );
}
#[test]
fn a_picture_waits_when_the_model_that_came_cannot_read_it() {
    let mut s = State::default();
    ready(&mut s);
    s.frame["models"][0]["architecture"] = json!({"input_modalities":["text"]});
    s.chat.id = "a".into();
    let mut event = queue("a", 1, &["look", "and this"], json!(""));
    event["queue"][0]["files"] = json!([{"name":"a.png","image":true}]);
    s.agent_event(&event);
    assert_eq!(s.outbox.len(), 1);
    assert_eq!(s.outbox[0]["args"][2], json!({"held":true}));
    assert!(s.error.contains("images") && !s.chat.streaming);
}
#[test]
fn a_message_whose_chat_is_still_being_created_goes_out_after_leaving() {
    let mut s = State::default();
    ready(&mut s);
    s.chat.folder = json!({"id":"f"});
    s.fields.insert("message", "hello".into());
    s.send(false);
    assert_eq!(requests(&s), ["POST /a/v1/chats"]);
    s.fields.insert("message", "and more".into());
    s.send(false);
    s.open_chat(String::new());
    answer(&mut s, "/a/v1/chats", json!({"id":"n"}));
    assert!(requests(&s).contains(&"POST /a/v1/chats/n/send".to_string()), "{:?}", requests(&s));
}
#[test]
fn running_chats_in_the_background_hold_back_a_restart() {
    let mut s = State::default();
    s.receive(json!({"event":"update","data":{"state":"ready","version":"1.1.0"}}));
    s.chat.id = "b".into();
    s.agent_event(&status("a", 1, true));
    s.restart_updated();
    assert!(s.outbox.is_empty());
    assert!(!s.error.is_empty());
    s.agent_event(&status("a", 2, false));
    s.error.clear();
    s.restart_updated();
    assert_eq!(s.outbox.iter().filter(|r| r["channel"] == "update:restart").count(), 1);
}
#[test]
fn an_approval_in_a_chat_that_is_not_open_waits_there() {
    let mut s = State::default();
    s.chat.id = "b".into();
    let asked = json!({"role":"tool","content":"","pending":{"id":"p","kind":"edit"}});
    s.agent_event(&json!({"type":"turns","chat":"a","seq":4,"from":0,"len":1,"turns":[asked]}));
    assert!(s.chat.turns.is_empty() && s.chat.approval.id.is_empty());
    s.open_chat("a".into());
    let turns = [asked.clone()];
    answer(&mut s, "/a/v1/chats/a", json!({"id":"a","turns":turns,"streaming":true,"seq":4,"folder":{"id":"f"}}));
    assert_eq!(s.chat.approval.id, "p");
    s.decide(false, "p".into(), true, None);
    assert_eq!(requests(&s), ["POST /a/v1/chats/a/decide"]);
}
#[test]
fn a_message_refused_after_its_chat_was_left_is_a_draft_when_it_is_opened_again() {
    let mut s = State::default();
    ready(&mut s);
    s.chat.id = "a".into();
    s.chat.folder = json!({"id":"f"});
    s.fields.insert("message", "next".into());
    s.send(false);
    s.open_chat("b".into());
    answer(&mut s, "/a/v1/chats/b", snapshot("b", 0, false, "x"));
    let id = s.outbox.iter().find(|r| r["args"][1] == "/a/v1/chats/a/send").unwrap()["id"].clone();
    s.receive(json!({"id":id,"reply":{"ok":false,"error":"no"}}));
    assert!(s.field("message").is_empty());
    s.open_chat("a".into());
    answer(&mut s, "/a/v1/chats/a", snapshot("a", 3, false, "ab"));
    assert_eq!(s.field("message"), "next");
    assert!(!s.chat.streaming && !s.waits(false));
}
#[test]
fn the_list_never_takes_a_chat_back_to_an_older_state_and_deleting_forgets_it() {
    let mut s = State::default();
    s.agent_event(&status("a", 7, true));
    s.merge_listed(&json!([{"id":"a","streaming":false,"seq":5},{"id":"b","streaming":true,"seq":2}]));
    assert!(s.replies_running());
    s.agent_event(&status("a", 8, false));
    assert!(s.replies_running(), "b runs");
    s.cache.insert("selected-chat".into(), json!({"id":"b"}));
    s.modal = Some("delete-chat".into());
    s.confirm_chat_action();
    let deleting = s.outbox.iter().find(|r| r["args"][0] == "DELETE").unwrap()["id"].clone();
    s.receive(json!({"id":deleting,"reply":{"ok":true,"value":{}}}));
    assert!(!s.replies_running());
    // a new connection starts from what the Agent lists now
    s.agent_event(&status("a", 9, true));
    s.agent_event(&json!({"type":"resync"}));
    assert!(!s.replies_running());
}
#[test]
fn a_new_connection_ends_a_conversation_with_salty_the_agent_no_longer_runs() {
    let mut s = State::default();
    s.salty.id = "e_1".into();
    s.salty.streaming = true;
    s.agent_event(&json!({"type":"resync"}));
    s.receive(json!({"id":s.outbox.iter().find(|r| r["args"][1] == "/a/v1/chats/e_1").unwrap()["id"],
        "reply":{"ok":false,"error":"no chat"}}));
    assert!(!s.salty.streaming);
}
#[test]
fn a_message_without_a_model_waits_in_the_agent_until_one_is_loaded() {
    let mut s = State::default();
    s.chat.folder = json!({"id":"folder"});
    s.server = json!({"state":"starting"});
    s.fields.insert("message", "hi".into());
    s.send(false);
    answer(&mut s, "/a/v1/chats", json!({"id":"abc","seq":0}));
    let sent = s.outbox.pop().unwrap();
    assert_eq!((&sent["args"][1], &sent["args"][2]["model"]), (&json!("/a/v1/chats/abc/send"), &json!("")));
    assert!(!s.chat.streaming, "nothing runs yet");
    s.receive(json!({"id":sent["id"],"reply":{"ok":true,"value":{"id":"abc","seq":1,"streaming":false}}}));
    s.agent_event(&queue("abc", 1, &["hi"], json!("")));
    assert!(requests(&s).is_empty());
    ready(&mut s);
    s.resume_due();
    s.resume_due();
    assert_eq!(requests(&s), ["POST /a/v1/chats/abc/send"]);
    assert_eq!(s.outbox.last().unwrap()["args"][2]["resume"], true);
}
#[test]
fn a_chat_opened_from_another_page_brings_the_chat_page_once_it_is_read() {
    let mut s = State::default();
    s.page = Page::Chat;
    s.chat.id = "a".into();
    s.show_panel(Panel::Files);
    s.go(Page::Models);
    s.open_chat("b".into());
    assert_eq!((s.page, s.chat.id.as_str()), (Page::Models, "a"));
    s.outbox.retain(|r| r["args"][1] == "/a/v1/chats/b");
    answer(&mut s, "/a/v1/chats/b", snapshot("b", 0, false, "x"));
    // the Files panel is back, and reads the folder of the chat that opened
    assert_eq!((s.page, s.panel, s.chat.id.as_str()), (Page::Chat, Panel::Files, "b"));
    assert!(requests(&s).iter().any(|r| r.contains("/tree?path=")), "{:?}", requests(&s));
    // another page opened while the chat is read stays
    s.go(Page::Models);
    s.open_chat("a".into());
    s.go(Page::Engine);
    answer(&mut s, "/a/v1/chats/a", snapshot("a", 0, false, "x"));
    assert_eq!((s.page, s.chat.id.as_str()), (Page::Engine, "a"));
}

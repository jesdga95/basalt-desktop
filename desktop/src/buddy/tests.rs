use super::*;
use serde_json::json;

fn at(ms: u64) -> impl Fn(Instant) -> Instant {
    move |start| start + Duration::from_millis(ms)
}
fn state() -> State {
    let mut s = State::default();
    s.page = Page::Chat;
    s.server = json!({"state":"running"});
    s.frame = json!({"engine":{"model":"tiny"},"live":{"state":"idle"}});
    s
}
fn call(name: &str, result: &str) -> Vec<V> {
    vec![
        json!({"role":"user","content":"Go"}),
        json!({"role":"assistant","content":"","tool_calls":[{"id":"c","function":{"name":name,"arguments":"{}"}}]}),
        json!({"role":"tool","tool_call_id":"c","content":result}),
    ]
}
#[test]
fn the_panel_decides_where_he_is_and_hide_leaves_him_in_its_empty_chat() {
    let mut s = state();
    assert_eq!(s.buddy_place(), Some(Place::Main));
    s.panel = Panel::Files;
    assert_eq!(s.buddy_place(), Some(Place::Main));
    s.panel = Panel::Salty;
    assert_eq!(s.buddy_place(), Some(Place::Panel));
    s.salty.turns.push(json!({"role":"user","content":"Hi"}));
    assert_eq!(s.buddy_place(), Some(Place::Field));
    s.page = Page::Settings;
    assert_eq!(s.buddy_place(), Some(Place::Field));
    s.buddy.hidden = true;
    assert_eq!(s.buddy_place(), None);
    s.salty.turns.clear();
    assert_eq!(s.buddy_place(), Some(Place::Panel));
    s.panel = Panel::Closed;
    assert_eq!(s.buddy_place(), None);
    s.buddy.hidden = false;
    assert_eq!(s.buddy_place(), None, "Settings has no text field to stand on");
    s.page = Page::Welcome;
    assert_eq!(s.buddy_place(), None);
}
#[test]
fn the_panel_waits_for_him_and_a_second_click_keeps_it_closed() {
    let mut s = state();
    s.buddy.in_the_way = true;
    s.show_panel(Panel::Salty);
    assert_eq!((s.panel, s.buddy.opening), (Panel::Closed, true));
    s.show_panel(Panel::Salty);
    assert_eq!((s.panel, s.buddy.opening), (Panel::Closed, false));
    s.show_panel(Panel::Salty);
    s.type_ahead("H", Some("H"));
    s.type_ahead("i", Some("i"));
    s.type_ahead("left", None);
    s.open_waiting_panel();
    assert_eq!((s.panel, s.field("salty")), (Panel::Salty, "Hi"));
    // closing never waits
    s.show_panel(Panel::Salty);
    assert_eq!(s.panel, Panel::Closed);
    // nor does another panel
    s.buddy.in_the_way = true;
    s.show_panel(Panel::Files);
    assert_eq!((s.panel, s.buddy.opening), (Panel::Files, false));
}
#[test]
fn work_shows_the_running_tool_and_an_approval_comes_first() {
    let shows = |turns: Vec<V>| work(&Conversation { turns, streaming: true, ..Default::default() });
    assert_eq!(shows(vec![json!({"role":"user","content":"Go"})]), Some(Mood::Think));
    assert_eq!(shows(call("read", "")), Some(Mood::Read));
    assert_eq!(shows(call("search_docs", "")), Some(Mood::Search));
    assert_eq!(shows(call("run", "")), Some(Mood::Run));
    assert_eq!(shows(call("read", "text")), Some(Mood::Think));
    let mut waits = call("run", "");
    waits[2]["pending"] = json!({"id":"c","kind":"run"});
    assert_eq!(shows(waits), Some(Mood::Waiting));
    let answer = json!({"role":"assistant","content":"Here"});
    assert_eq!(shows(vec![json!({"role":"user","content":"Go"}), answer]), Some(Mood::Write));
}
#[test]
fn detached_salty_can_follow_tools_and_approvals_without_the_panel() {
    let start = Instant::now();
    let mut s = state();
    let mut mind = Mind::new(start);
    mind.follow(&s, true);
    s.salty.streaming = true;
    s.salty.turns = call("search_docs", "");
    mind.follow(&s, true);
    mind.settle(start);
    mind.settle(at(2100)(start));
    assert_eq!(mind.mood(), Mood::Search);
    s.salty.turns[2]["pending"] = json!({"id":"c","kind":"run"});
    mind.follow(&s, true);
    mind.settle(at(2110)(start));
    assert_eq!(mind.mood(), Mood::Waiting);
    assert_eq!(s.panel, Panel::Closed);
    assert!(s.outbox.is_empty());
}

#[test]
fn moods_follow_a_reply_and_quick_tools_do_not_make_him_twitch() {
    let start = Instant::now();
    let mut s = state();
    let mut mind = Mind::new(start);
    let mut show = |s: &State, ms: u64| {
        mind.observe(s);
        mind.settle(at(ms)(start));
        mind.mood()
    };
    assert_eq!(show(&s, 0), Mood::Hello);
    s.chat.id = "c".into();
    s.chat.streaming = true;
    s.chat.turns = vec![json!({"role":"user","content":"Go"})];
    assert_eq!(show(&s, 100), Mood::Send);
    s.chat.turns = call("read", "");
    assert_eq!(show(&s, 1500), Mood::Send);
    assert_eq!(show(&s, 2200), Mood::Read);
    s.chat.turns = call("search", "");
    assert_eq!(show(&s, 2300), Mood::Read, "a tool stays for a moment");
    s.chat.turns = call("run", "");
    s.chat.turns[2]["pending"] = json!({"id":"c"});
    assert_eq!(show(&s, 2400), Mood::Waiting, "an approval does not wait");
    s.chat.turns = vec![json!({"role":"assistant","content":"Done"})];
    s.chat.streaming = false;
    assert_eq!(show(&s, 4000), Mood::Done);
    // the panel's own chat counts while the panel is open, and the main chat's end is not news afterwards
    s.panel = Panel::Salty;
    s.salty.turns = vec![json!({"role":"user","content":"Go"})];
    assert_eq!(show(&s, 6000), Mood::Idle);
    s.salty.streaming = true;
    assert_eq!(show(&s, 6100), Mood::Send);
    s.salty.streaming = false;
    s.salty.turns.push(json!({"role":"assistant","error":"The connection was lost."}));
    assert_eq!(show(&s, 6200), Mood::Failed);
    s.chat.streaming = true;
    s.chat.turns = call("run", "");
    s.chat.turns[2]["pending"] = json!({"id":"c"});
    assert_eq!(show(&s, 9000), Mood::Failed);
    assert!(mind.glance);
}

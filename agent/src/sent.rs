//! What the model gets: the conversation's turns as the messages of a request.
use std::collections::HashSet;

use serde_json::{json, Value};

use crate::agents::Agent;
use crate::runloop::Mode;

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}

/// A question as sent: its text files follow it in fenced blocks, and its images go as image parts. `reads` when the
/// model can read on in a file that was cut.
pub fn user_content(t: &Value, reads: bool) -> Value {
    let files = t["files"].as_array().cloned().unwrap_or_default();
    let mut text = s(t, "content").to_string();
    for f in files.iter().filter(|f| f["text"].is_string()) {
        text.push_str(&format!("\n\n{}", crate::attached::sent(f, reads)));
    }
    for f in files.iter().filter(|f| f["image_file"].is_string()) {
        text.push_str(&format!("\n\n[the image {} is missing]", s(f, "name")));
    }
    let images: Vec<&Value> = files.iter().filter(|f| f["image"].as_str().is_some_and(|i| !i.is_empty())).collect();
    if images.is_empty() {
        return json!(text);
    }
    let mut parts = vec![json!({"type": "text", "text": text})];
    parts.extend(images.iter().map(|f| json!({"type": "image_url", "image_url": {"url": f["image"]}})));
    json!(parts)
}

/// The conversation as sent: the system prompt, then every turn; a call without all its results goes as plain text.
pub fn messages(turns: &[Value], agent: Option<&Agent>) -> Vec<Value> {
    // the latest summary stands for every turn before it: they stay in the chat, and only the summary is sent
    let summary = crate::compact::last_marker(turns);
    let note = summary.map(|i| crate::compact::carried(s(&turns[i], "content")));
    let asked = summary.and_then(|i| crate::compact::kept_question(turns, i)).map(|q| turns[q].clone());
    let after = &turns[summary.map_or(0, |i| i + 1)..];
    let joined: Vec<Value>;
    let turns = match asked {
        Some(q) => {
            joined = std::iter::once(q).chain(after.iter().cloned()).collect();
            &joined[..]
        }
        None => after,
    };
    let mut out = Vec::new();
    // the system prompt stays as it is, so the engine's cache holds from there; the summary follows it as the
    // conversation's first exchange
    if let Some(a) = agent {
        out.push(json!({"role": "system", "content": a.prompt}));
    }
    if let Some(n) = note {
        out.push(json!({"role": "user", "content": n}));
        out.push(json!({"role": "assistant", "content": crate::compact::ACKNOWLEDGED}));
    }
    let reads = agent.is_some_and(Agent::reads);
    let mut allowed: Option<HashSet<String>> = None;
    let mut mode = Mode::Ask;
    for (i, m) in turns.iter().enumerate() {
        match s(m, "role") {
            "user" => {
                allowed = None;
                let before = mode;
                mode = Mode::of(&m["mode"]).unwrap_or(before);
                let mut content = user_content(m, reads);
                if let Some(note) = crate::plan::note(before, mode) {
                    // after the words, where the text of a question with images is its first part
                    let text = if content.is_array() { &mut content[0]["text"] } else { &mut content };
                    *text = json!(format!("{}\n\n{note}", text.as_str().unwrap_or("")));
                }
                out.push(json!({"role": "user", "content": content}));
            }
            // what happened outside the conversation (a command in the background ended) reaches the model as a message
            "notice" => {
                allowed = None;
                out.push(json!({"role": "user", "content": s(m, "content")}));
            }
            "assistant" => {
                let calls = m["tool_calls"].as_array().cloned().unwrap_or_default();
                let got: HashSet<&str> =
                    turns[i + 1..].iter().take_while(|t| t["role"] == "tool").map(|t| s(t, "tool_call_id")).collect();
                if agent.is_some() && !calls.is_empty() && calls.iter().all(|c| got.contains(s(c, "id"))) {
                    let sent: Vec<Value> = calls
                        .iter()
                        .map(|c| json!({"id": c["id"], "type": "function", "function": c["function"]}))
                        .collect();
                    out.push(json!({"role": "assistant", "content": s(m, "content"), "tool_calls": sent}));
                    allowed = Some(calls.iter().map(|c| s(c, "id").to_string()).collect());
                } else {
                    allowed = None;
                    // a reply cut short before its first word said nothing
                    let nothing = !calls.is_empty() || m["cut"] == true;
                    if !nothing || !s(m, "content").is_empty() {
                        out.push(json!({"role": "assistant", "content": s(m, "content")}));
                    }
                }
            }
            "tool" if agent.is_some() => {
                let id = s(m, "tool_call_id");
                if allowed.as_mut().is_some_and(|a| a.remove(id)) {
                    // a picture goes in the result itself: in a user message the model takes it for one the user sent
                    let content = if m["image_file"].is_string() && m["compacted"] != true {
                        json!(format!("{}\n[the image is missing]", s(m, "content")))
                    } else if s(m, "image").is_empty() || m["compacted"] == true {
                        json!(s(m, "content"))
                    } else {
                        json!([{"type": "text", "text": s(m, "content")},
                               {"type": "image_url", "image_url": {"url": m["image"]}}])
                    };
                    out.push(json!({"role": "tool", "tool_call_id": id, "content": content}));
                }
            }
            _ => {}
        }
    }
    out
}

/// What a model that reads no images gets in the place of one: the engine refuses a request with an image for it.
const UNSEEN: &str = "[An image was here. You cannot see it: this model does not read images.]";

/// Put words in the place of the images of `sent`. The chat keeps them for a model that reads them.
fn without_images(sent: &mut [Value]) {
    for content in sent.iter_mut().map(|m| &mut m["content"]) {
        let Some(parts) = content.as_array() else { continue };
        let words: Vec<&str> =
            parts.iter().map(|p| if p["type"] == "image_url" { UNSEEN } else { s(p, "text") }).collect();
        *content = json!(words.join("\n\n"));
    }
}

/// What the next request carries: the conversation, and for Salty the live state after his system prompt. `images` when
/// the model may be sent them.
pub fn outgoing(turns: &[Value], agent: Option<&Agent>, state: Option<&str>, images: bool) -> Vec<Value> {
    let mut sent = messages(turns, agent);
    if !images {
        without_images(&mut sent);
    }
    if let (Some(st), Some(sys)) = (state, sent.first_mut()) {
        sys["content"] = json!(format!("{}\n\n{st}", s(sys, "content")));
    }
    sent
}

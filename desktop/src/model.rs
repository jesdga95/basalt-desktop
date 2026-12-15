//! The shapes the pages and the service share: machines, chats, turns and events. Turns stay as JSON values
//! (the agent edits them in place and patches them to us); the accessors here name the fields the chat draws.

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MachineKind {
    Local,
    Lan,
    Ssh,
}

/// A paired machine as pages see it (the token never leaves the service).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MachineInfo {
    pub id: String,
    pub name: String,
    pub kind: MachineKind,
    pub host: String,
    pub port: u16,
    pub fingerprint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh_target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh_args: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub lan: bool,
}

/// A paired machine with its device token, for the Manager client.
#[derive(Debug, Clone)]
pub struct Machine {
    pub info: MachineInfo,
    pub token: String,
}

/// A Manager found on the local network (mDNS): where to pair, and the certificate it announced.
#[derive(Debug, Clone)]
#[allow(dead_code)] // the announcement's fields, kept whole for the machines page
pub struct FoundManager {
    pub name: String,
    pub host: String,
    pub port: u16,
    pub fingerprint: String,
    pub version: String,
    pub gpus: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ChatFolder {
    pub id: String,
    pub name: String,
    pub path: String,
}

#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)] // folder/named/snippet ride along for the list rows
pub struct ChatSummary {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub folder: Option<ChatFolder>,
    #[serde(default)]
    pub updated: f64,
    #[serde(default)]
    pub named: bool,
    #[serde(default)]
    pub snippet: Option<String>,
}

/// One chat as `GET /a/v1/chats/{id}` answers it.
#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)] // named/ephemeral/name mirror the agent's chat view
pub struct ChatView {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub named: bool,
    #[serde(default)]
    pub folder: Option<ChatFolder>,
    #[serde(default)]
    pub turns: Vec<Value>,
    #[serde(default)]
    pub streaming: bool,
    #[serde(default)]
    pub ephemeral: bool,
    #[serde(default)]
    pub name: String,
}

/// What the agent pushes: a patch of a chat's turns, stream status, a title, or the folder list changed.
#[derive(Debug, Clone)]
pub enum AgentEvent {
    Turns { chat: String, from: usize, len: usize, turns: Vec<Value> },
    Status { chat: String, streaming: bool, stopped: bool },
    Title { chat: String, title: String },
    Folders,
    Unknown,
}

pub fn parse_agent_event(v: &Value) -> AgentEvent {
    match v.get("type").and_then(|t| t.as_str()) {
        Some("turns") => AgentEvent::Turns {
            chat: v["chat"].as_str().unwrap_or_default().to_string(),
            from: v["from"].as_u64().unwrap_or(0) as usize,
            len: v["len"].as_u64().unwrap_or(0) as usize,
            turns: v["turns"].as_array().cloned().unwrap_or_default(),
        },
        Some("status") => AgentEvent::Status {
            chat: v["chat"].as_str().unwrap_or_default().to_string(),
            streaming: v["streaming"].as_bool().unwrap_or(false),
            stopped: v["stopped"].as_bool().unwrap_or(false),
        },
        Some("title") => AgentEvent::Title {
            chat: v["chat"].as_str().unwrap_or_default().to_string(),
            title: v["title"].as_str().unwrap_or_default().to_string(),
        },
        Some("folders") => AgentEvent::Folders,
        _ => AgentEvent::Unknown,
    }
}

/// The text of a turn: its `content` string, or the text parts of a content-parts array.
pub fn turn_text(t: &Value) -> String {
    match &t["content"] {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts.iter().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

pub fn turn_role(t: &Value) -> &str {
    t["role"].as_str().unwrap_or("")
}

/// A held edit or command on a tool turn, waiting for the user (`pending` on the turn).
#[derive(Debug, Clone)]
pub struct Pending {
    pub id: String,
    pub kind: String,
    pub path: Option<String>,
    pub diff: Option<String>,
    pub command: Option<String>,
    pub prefix: Option<String>,
}

pub fn pending_of(t: &Value) -> Option<Pending> {
    let p = t.get("pending")?;
    Some(Pending {
        id: p["id"].as_str()?.to_string(),
        kind: p["kind"].as_str().unwrap_or_default().to_string(),
        path: p["path"].as_str().map(str::to_string),
        diff: p["diff"].as_str().map(str::to_string),
        command: p["command"].as_str().map(str::to_string),
        prefix: p["prefix"].as_str().map(str::to_string),
    })
}

#[derive(Debug, Clone)]
pub struct InstallProgress {
    pub step: String,
    pub output: String,
}

fn is_false(b: &bool) -> bool {
    !*b
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_turn_patch() {
        let v = json!({"type":"turns","chat":"c1","from":2,"len":3,"turns":[{"role":"user","content":"hi"}]});
        match parse_agent_event(&v) {
            AgentEvent::Turns { chat, from, len, turns } => {
                assert_eq!((chat.as_str(), from, len), ("c1", 2, 3));
                assert_eq!(turn_text(&turns[0]), "hi");
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn text_of_content_parts() {
        let t = json!({"role":"user","content":[{"type":"text","text":"a"},{"type":"image_url","image_url":{"url":"data:..."}}]});
        assert_eq!(turn_text(&t), "a");
    }
}

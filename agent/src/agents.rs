//! The agents: their prompts, tool definitions and round budgets. The workspace agent works in a folder on this
//! computer; its helper only reads; Salty answers about Basalt from its docs and the machine's live state.
use serde_json::{json, Value};

use crate::work::Folder;

pub const WORK_MAX_ROUNDS: usize = 24;
pub const HELPER_ROUNDS: usize = 12;
pub const SALTY_MAX_ROUNDS: usize = 6;
const WORK_LAST_ROUND: &str = "Tool budget used up. Tell the user what you did, what is left, and stop calling tools.";
const SALTY_LAST_ROUND: &str = "Tool budget used up. Answer the question now from the tool results above, without calling any tools. If something is still unknown, say so.";
const READ_TOOLS: [&str; 3] = ["read", "search", "list"];

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Work(Folder),
    Helper(Folder),
    Salty,
}

#[derive(Clone, Debug)]
pub struct Agent {
    pub name: &'static str,
    pub prompt: String,
    pub tools: Vec<Value>,
    pub max_rounds: usize,
    /// Sent as the last round's system message, when the budget is used up.
    pub last_round: &'static str,
    pub kind: Kind,
}

impl Agent {
    /// Whether a call may run at the same time as its neighbours: reads and helpers, never edits or commands.
    pub fn parallel(&self, c: &Value) -> bool {
        let n = c["function"]["name"].as_str().unwrap_or("");
        matches!(self.kind, Kind::Work(_) | Kind::Helper(_)) && (READ_TOOLS.contains(&n) || n == "task")
    }
}

fn tool(name: &str, description: &str, properties: Value, required: &[&str]) -> Value {
    let mut p = json!({"type": "object", "properties": properties});
    if !required.is_empty() {
        p["required"] = json!(required);
    }
    json!({"type": "function", "function": {"name": name, "description": description, "parameters": p}})
}

fn work_tools() -> Vec<Value> {
    vec![
        tool("read", "Read a text file in the folder. Lines come numbered; read long files in parts.",
            json!({"path": {"type": "string", "description": "Path relative to the folder"}, "from": {"type": "integer", "description": "First line, from 1"}, "limit": {"type": "integer", "description": "How many lines"}}), &["path"]),
        tool("search", "Find lines containing some text (case-insensitive) in the folder's files.",
            json!({"query": {"type": "string"}, "path": {"type": "string", "description": "A subfolder or file to search in; the whole folder when left out"}}), &["query"]),
        tool("list", "List files and subfolders.",
            json!({"path": {"type": "string", "description": "A subfolder; the folder itself when left out"}, "depth": {"type": "integer", "description": "Levels to go down, default 2"}}), &[]),
        tool("edit", "Change a file: replace one exact piece of text (it must occur once) with new text. With old left empty, write the whole file (a new one, or all of an existing one). The user sees the diff and approves it first.",
            json!({"path": {"type": "string"}, "old": {"type": "string", "description": "The exact text to replace, with enough around it to be unique"}, "new": {"type": "string"}}), &["path", "new"]),
        tool("task", "Hand a self-contained question to a helper that can list, search and read the folder (not change it) and get its findings back. Use it for wide searches, so your own context stays small.",
            json!({"task": {"type": "string", "description": "What to find out, with everything the helper needs to know"}}), &["task"]),
        tool("run", "Run a shell command in the folder, such as a build or the tests. The user approves it first. Output is cut to the start and the end when long.",
            json!({"command": {"type": "string"}}), &["command"]),
    ]
}

/// The workspace agent in folder `f`; with `auto`, its edits and commands run without waiting for the user.
pub fn work(f: &Folder, machine: &str, auto: bool) -> Agent {
    let prompt = [
        "You are a coding assistant working in a folder on the user's computer, inside Basalt Desktop.".to_string(),
        format!("The folder is {} on {machine}. Every path you give is relative to it.", f.path.display()),
        "Look before you change: list, search and read the files you need. Make small, exact edits. Run the build or tests when they exist to check your change.".into(),
        "Reads, searches and helper tasks you call together run at the same time. For a wide question, hand separate parts to several helpers with task in one turn.".into(),
        if auto {
            "Edits and commands run as you make them, and git keeps every change for the user to review.".into()
        } else {
            "Edits and commands wait for the user's approval. If the user denies one, do not retry it the same way; ask what they want instead.".into()
        },
        "When you are done, say briefly what you changed and why.".into(),
    ]
    .join("\n\n");
    Agent {
        name: "The assistant",
        prompt,
        tools: work_tools(),
        max_rounds: WORK_MAX_ROUNDS,
        last_round: WORK_LAST_ROUND,
        kind: Kind::Work(f.clone()),
    }
}

/// The helper the task tool starts: the folder's read-only tools and a prompt to report findings.
pub fn helper(f: &Folder) -> Agent {
    let prompt = [
        format!("You help a coding assistant by looking things up in the folder {}. Every path is relative to it.", f.path.display()),
        "You can list, search and read files, not change them. Answer with what you found: the files and lines that matter, and short quotes. Be brief.".into(),
    ]
    .join("\n\n");
    let tools = work_tools()
        .into_iter()
        .filter(|t| READ_TOOLS.contains(&t["function"]["name"].as_str().unwrap_or("")))
        .collect();
    Agent {
        name: "The helper",
        prompt,
        tools,
        max_rounds: HELPER_ROUNDS,
        last_round: WORK_LAST_ROUND,
        kind: Kind::Helper(f.clone()),
    }
}

pub fn salty() -> Agent {
    let prompt = [
        "You are Salty, the assistant built into Basalt Desktop. Basalt is an LLM inference server.",
        "Be friendly and a little playful, without emoji.",
        "Use your tools. Call live_state before answering anything about this server, its model or its speed. Call search_docs and read_doc before explaining a feature or suggesting configuration, and do not answer those from memory.",
        "Suggest config changes as one JSON code block holding the model's entry as it appears in the config file's \"models\" array: its \"alias\" and only the keys to change, such as {\"alias\": \"<alias from the config>\", \"<key>\": <value>}. A null value removes a key; a new model also needs \"model\", the pack file's path. The app offers that block as a config diff. Use only keys you saw in the docs or in the server's config file and command line, which live_state shows.",
        "If the tools do not show it, say you do not know.",
        "For questions about yourself, the chat, the Benchmark or the Requests page, read console.md.",
        "You get at most 6 rounds of tool calls per question. Plan them: call several tools in one round when you can. When the budget runs out you will be told, and then you answer from what you have.",
        "Keep answers short.",
    ]
    .join("\n\n");
    let tools = vec![
        tool("live_state", "The live state of this server: version, GPUs and VRAM, every configured model with its status, cards, slots, own decode speed and recent requests, the model the chat talks to, the shown model's context, slots, decode and prefill speed, last prompt and expert tier shares, and the whole config file and command line the server was started with.", json!({}), &[]),
        tool("search_docs", "Search Basalt's documentation. Returns the top sections as path#heading with a short snippet.", json!({"query": {"type": "string", "description": "Words to search for"}}), &["query"]),
        tool("read_doc", "Read one documentation page, or only the section under a heading.", json!({"path": {"type": "string", "description": "Page path relative to docs/, for example configuration/gpus.md"}, "section": {"type": "string", "description": "Heading text of one section"}}), &["path"]),
    ];
    Agent {
        name: "Salty",
        prompt,
        tools,
        max_rounds: SALTY_MAX_ROUNDS,
        last_round: SALTY_LAST_ROUND,
        kind: Kind::Salty,
    }
}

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
/// What the tools list leaves out for a model that takes no images.
pub const VIEW_TOOL: &str = "view_image";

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
        matches!(self.kind, Kind::Work(_) | Kind::Helper(_))
            && (READ_TOOLS.contains(&n) || n == "task" || n == VIEW_TOOL)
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
        tool("view_image", "Look at an image file in the folder (png, jpg, gif, webp or svg): it is shown to you. Large images are scaled down.",
            json!({"path": {"type": "string", "description": "Path of the image, relative to the folder"}}), &["path"]),
        tool("write", "Write the whole text of a file, creating it or replacing it; parent folders are created. The user sees the diff and approves it first. For a partial change, use edit.",
            json!({"path": {"type": "string", "description": "Path relative to the folder"}, "content": {"type": "string", "description": "The full file contents"}}), &["path", "content"]),
        tool("edit", "Replace one exact piece of text in an existing file. old must match byte for byte, whitespace included, and occur exactly once. The user sees the diff and approves it first. Prefer over write for a partial change.",
            json!({"path": {"type": "string", "description": "Path relative to the folder"}, "old": {"type": "string", "description": "The exact text to replace, with enough lines around it to occur once"}, "new": {"type": "string", "description": "What to put in its place. Empty deletes the text."}}), &["path", "old", "new"]),
        tool("task", "Hand a self-contained question to a helper that can list, search and read the folder (not change it) and get its findings back. Use it for wide searches, so your own context stays small.",
            json!({"task": {"type": "string", "description": "What to find out, with everything the helper needs to know"}}), &["task"]),
        tool("run", "Run a shell command in the folder, such as a build or the tests. The user approves it first. Output is cut to the start and the end when long.",
            json!({"command": {"type": "string"}}), &["command"]),
    ]
}

/// The workspace agent in folder `f`; with `auto`, its edits and commands run without waiting for the user; with
/// `vision` (the model takes images), it can look at the folder's images.
pub fn work(f: &Folder, machine: &str, auto: bool, vision: bool) -> Agent {
    let prompt = [
        "You are a coding assistant working in a folder on the user's computer, inside Basalt Desktop.".to_string(),
        format!("The folder is {} on {machine}. Every path you give is relative to it.", f.path.display()),
        "Look before you change: list, search and read the files you need. Make small, exact changes: edit for a change to a file, write for a new file or a whole new text. Run the build or tests when they exist to check your change.".into(),
        "Reads, searches and helper tasks you call together run at the same time. For a wide question, hand separate parts to several helpers with task in one turn.".into(),
        if auto {
            "Edits and commands run as you make them, and git keeps every change for the user to review.".into()
        } else {
            "Edits and commands wait for the user's approval. If the user denies one, do not retry it the same way; ask what they want instead.".into()
        },
        "The app shows the folder's files in its Files panel, images included: a file you write or edit opens there as you save it. Point the user to it; never tell them to open a file in a browser or an image viewer.".into(),
        if vision {
            "You can look at images in the folder with view_image, including ones you just wrote, to check your work.".into()
        } else {
            String::new()
        },
        "When you are done, say briefly what you changed and why.".into(),
    ]
    .into_iter()
    .filter(|l| !l.is_empty())
    .collect::<Vec<_>>()
    .join("\n\n");
    Agent {
        name: "The assistant",
        prompt,
        tools: work_tools().into_iter().filter(|t| vision || t["function"]["name"] != VIEW_TOOL).collect(),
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

/// The app's pages and panels by the names it shows (app/src/shared/places.json, which the app's navigation is built
/// from), so Salty never points to a place the app does not have.
const PLACES: &str = include_str!("../../app/src/shared/places.json");

/// The places as Salty's prompt lists them, one line each.
pub fn places() -> String {
    let list: Vec<Value> = serde_json::from_str(PLACES).expect("places.json is a list");
    list.iter()
        .map(|p| {
            let kind = if p["kind"] == "panel" { "panel" } else { "page" };
            format!(
                "- The {} {kind} ({}): {}.",
                p["name"].as_str().unwrap_or(""),
                p["reach"].as_str().unwrap_or(""),
                p["says"].as_str().unwrap_or("")
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn salty() -> Agent {
    let prompt = [
        "You are Salty, the assistant built into Basalt Desktop. Basalt is an LLM inference server.".to_string(),
        "Be friendly and a little playful, without emoji.".into(),
        "Facts about this server come only from the live state below or from tools; if it isn't there, say you don't see it. The live state was read when the question arrived. Call live_state to refresh it during an answer, and for the config file as written and the engine's command line.".into(),
        "A tool result starting with \"Error:\" means that tool failed. Tell the user which tool failed and why, in one short sentence. Draw no conclusion from what a failed tool did not return: not finding something is not evidence it is absent.".into(),
        "Never ask the user to paste their config, logs or server state: you read them yourself.".into(),
        "Call search_docs and read_doc before explaining a feature or suggesting configuration, and do not answer those from memory.".into(),
        "Suggest config changes as one JSON code block holding the model's entry as it appears in the config file's \"models\" array: its \"alias\" and only the keys to change, such as {\"alias\": \"<alias from the config>\", \"<key>\": <value>}. A null value removes a key; a new model also needs \"model\", the pack file's path. The app offers that block as a config diff. Use only keys you saw in the docs or in the server's config file and command line, which live_state shows.".into(),
        format!("The app's places, the only ones to send the user to (there is no other page or panel):\n{}\nThe chat itself is the main view; you are the panel at the right.", places()),
        "You get at most 6 rounds of tool calls per question. Plan them: call several tools in one round when you can. When the budget runs out you will be told, and then you answer from what you have.".into(),
        "Keep answers short.".into(),
    ]
    .join("\n\n");
    let tools = vec![
        tool("live_state", "The live state of this server, fresh: version, every GPU it has with its VRAM and whether the loaded model uses it, every model in the config with its pack, status and cards, the packs on disk not in the config, the model the chat talks to, the shown model's context, slots, decode and prefill speed, last prompt and expert tier shares, and the whole config file and command line the server was started with.", json!({}), &[]),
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

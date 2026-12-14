//! The agent's data folder: folders it was given, chats, docs Salty reads, and the token the app reads.
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct Paths {
    pub root: PathBuf,
    chats: Option<PathBuf>,
}

impl Paths {
    pub fn new(root: PathBuf, chats: Option<PathBuf>) -> Self {
        Paths { root, chats }
    }
    pub fn folders(&self) -> PathBuf {
        self.root.join("folders.json")
    }
    /// How the agent works (rounds, command limits, subagents, instructions), set in the app.
    pub fn settings(&self) -> PathBuf {
        self.root.join("settings.json")
    }
    /// One JSON file per chat; the app may point this at the folder its earlier versions kept chats in.
    pub fn chats(&self) -> PathBuf {
        self.chats.clone().unwrap_or_else(|| self.root.join("chats"))
    }
    /// The docs Salty reads: the installed engine's pages, one folder per engine version and install.
    pub fn docs(&self) -> PathBuf {
        self.root.join("docs")
    }
    /// The bearer token the app presents; owner-only.
    pub fn token(&self) -> PathBuf {
        self.root.join("agent.token")
    }
}

/// The default data folder: ~/.local/share/basalt-agent, ~/Library/Application Support/Basalt/Agent on macOS, or
/// %LOCALAPPDATA%\Basalt\Agent on Windows.
pub fn default_root() -> PathBuf {
    let home = || std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    if cfg!(windows) {
        let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
        base.join("Basalt").join("Agent")
    } else if cfg!(target_os = "macos") {
        home().join("Library").join("Application Support").join("Basalt").join("Agent")
    } else {
        let base =
            std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".local").join("share"));
        base.join("basalt-agent")
    }
}

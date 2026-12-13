//! The agent's shared state: folders, chats, the conversations that are open, the event channel, and docs.
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde_json::Value;
use tokio::sync::broadcast;

use crate::chats::ChatStore;
use crate::model::{request, Clients, Endpoint};
use crate::paths::Paths;
use crate::runloop::Ctx;
use crate::turns::Turns;
use crate::work::Work;

/// The repository releases (and their docs) come from, until a machine's Manager names its own.
pub const DEFAULT_REPO: &str = "jesdga95/basalt";

/// One conversation the agent holds: its turns, and the question that is running in it, if any.
pub struct Sess {
    pub id: String,
    pub turns: Arc<Turns>,
    pub folder: Mutex<Value>,
    pub title: Mutex<String>,
    pub named: Mutex<bool>,
    /// Chats that are not saved: Salty's.
    pub ephemeral: bool,
    pub running: Mutex<Option<Arc<Ctx>>>,
}

pub struct App {
    pub paths: Paths,
    pub work: Work,
    pub chats: ChatStore,
    pub clients: Clients,
    pub http: reqwest::Client,
    pub events: broadcast::Sender<Value>,
    pub sessions: Mutex<HashMap<String, Arc<Sess>>>,
    /// This computer's name, as the workspace prompt tells the model.
    pub name: String,
    pub token: String,
    docs: Mutex<HashMap<String, PathBuf>>,
}

impl App {
    pub fn new(paths: Paths, name: String, token: String) -> Result<Arc<Self>, String> {
        let work = Work::load(&paths)?;
        let chats = ChatStore::new(paths.chats())?;
        Ok(Arc::new(App {
            work,
            chats,
            paths,
            clients: Clients::default(),
            http: basalt_common::fetch::client(),
            events: broadcast::channel(4096).0,
            sessions: Mutex::new(HashMap::new()),
            name,
            token,
            docs: Mutex::new(HashMap::new()),
        }))
    }

    pub fn session(&self, id: &str) -> Option<Arc<Sess>> {
        self.sessions.lock().unwrap().get(id).cloned()
    }

    pub fn emit(&self, v: Value) {
        let _ = self.events.send(v);
    }

    /// The docs folder that matches the machine the user is connected to: its engine's version, else the newest
    /// release. Fetched as data once per version and kept in the data folder.
    pub async fn docs_dir(&self, ep: Option<&Endpoint>) -> Result<PathBuf, String> {
        let (mut repo, mut tag) = (DEFAULT_REPO.to_string(), String::new());
        if let Some(ep) = ep {
            let e = request(&self.clients, ep, reqwest::Method::GET, "/m/v1/engine", None).await?;
            if let Some(r) = e["repo"].as_str().filter(|r| !r.is_empty()) {
                repo = r.to_string();
            }
            tag = e["active"].as_str().unwrap_or("").to_string();
        }
        if tag.is_empty() {
            let url = format!("https://api.github.com/repos/{repo}/releases/latest");
            let r = self
                .http
                .get(&url)
                .header("Accept", "application/vnd.github+json")
                .send()
                .await
                .map_err(|e| format!("{url}: {e}"))?;
            if !r.status().is_success() {
                return Err(format!("{url}: HTTP {}", r.status()));
            }
            let v: Value = r.json().await.map_err(|e| e.to_string())?;
            tag = v["tag_name"].as_str().ok_or("no Basalt release to read docs from")?.to_string();
        }
        let key = format!("{repo}@{tag}");
        if let Some(d) = self.docs.lock().unwrap().get(&key).filter(|d| d.is_dir()) {
            return Ok(d.clone());
        }
        let root = self.paths.docs();
        std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        let dir = crate::docs::book::book(&self.http, &crate::docs::book::GITHUB, &repo, &tag, &root).await?;
        self.docs.lock().unwrap().insert(key, dir.clone());
        Ok(dir)
    }

    /// Search the docs on the model's query and the user's latest message (`asked`).
    pub async fn docs_search(&self, ep: Option<&Endpoint>, q: &str, asked: &str) -> Result<Value, String> {
        let dir = self.docs_dir(ep).await?;
        let (q, asked) = (q.to_string(), asked.to_string());
        tokio::task::spawn_blocking(move || crate::docs::search(&dir, &q, &asked))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.message)
    }

    pub async fn docs_read(&self, ep: Option<&Endpoint>, path: &str, section: &str) -> Result<Value, String> {
        let dir = self.docs_dir(ep).await?;
        let (p, s) = (path.to_string(), section.to_string());
        tokio::task::spawn_blocking(move || crate::docs::read(&dir, &p, &s))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.message)
    }

    /// Save a conversation unless it is ephemeral.
    pub fn save(&self, s: &Sess) -> Result<(), String> {
        if s.ephemeral {
            return Ok(());
        }
        let turns = s.turns.snapshot();
        let named = *s.named.lock().unwrap();
        let mut title = s.title.lock().unwrap();
        if !named {
            *title = crate::chats::title_of(&turns);
        }
        let rec = crate::chats::Record {
            id: s.id.clone(),
            title: title.clone(),
            folder: s.folder.lock().unwrap().clone(),
            named,
            turns,
            updated: 0,
        };
        drop(title);
        self.chats.put(rec).map(|_| ())
    }
}

/// The time of day on the user's clock, from the minutes the clock is behind UTC (what JavaScript calls the timezone
/// offset).
pub fn clock(tz_min: i32) -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) as i64
        - i64::from(tz_min) * 60;
    let d = secs.rem_euclid(86400);
    format!("{:02}:{:02}:{:02}", d / 3600, d / 60 % 60, d % 60)
}

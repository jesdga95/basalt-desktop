//! The agent's shared state: folders, chats, the conversations that are open, the event channel, and docs.
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::Value;
use tokio::sync::broadcast;

use basalt_common::docs;
use futures_util::StreamExt;

use crate::chats::ChatStore;
use crate::jobs::Jobs;
use crate::model::{request, Clients, Endpoint};
use crate::outputs::Outputs;
use crate::paths::Paths;
use crate::queue::Queue;
use crate::runloop::{Ctx, Mode};
use crate::settings::SettingsStore;
use crate::turns::Turns;
use crate::work::Work;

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
    pub parked: Mutex<Option<crate::browser::Session>>,
    /// The time its file was last saved (`updated` in the file); 0 before the first time.
    pub saved: AtomicU64,
    /// The mode the user put it in; None in a chat from before there was one to keep.
    pub mode: Mutex<Option<Mode>>,
}

pub struct App {
    pub paths: Paths,
    pub work: Work,
    pub settings: SettingsStore,
    pub chats: ChatStore,
    pub outputs: Outputs,
    pub jobs: Arc<Jobs>,
    /// Serialize creating and reloading a chat with its final write or deletion. Taken after `replies`.
    pub chat_io: Mutex<()>,
    pub clients: Clients,
    pub events: broadcast::Sender<Value>,
    /// Taken at shutdown so no more replies can start while commands are stopping.
    pub replies: Mutex<Option<tokio::task::JoinSet<()>>>,
    pub sessions: Mutex<HashMap<String, Arc<Sess>>>,
    /// This computer's name, as the workspace prompt tells the model.
    pub name: String,
    pub token: String,
    docs: tokio::sync::Mutex<()>,
    /// What the pictures of one chat may hold as sent; a test sets it low.
    pub pictures_max: std::sync::atomic::AtomicUsize,
}

impl App {
    pub fn new(paths: Paths, name: String, token: String) -> Result<Arc<Self>, String> {
        let work = Work::load(&paths)?;
        let settings = SettingsStore::load(paths.settings())?;
        let chats = ChatStore::new(paths.chats())?;
        crate::projects::adopt(&work, &chats);
        let outputs = Outputs::new(paths.outputs());
        outputs.sweep(|chat| chats.path(chat).is_ok_and(|f| f.exists()));
        Ok(Arc::new(App {
            outputs,
            jobs: Jobs::load(paths.jobs()),
            work,
            settings,
            chats,
            chat_io: Mutex::new(()),
            paths,
            clients: Clients::default(),
            events: broadcast::channel(4096).0,
            replies: Mutex::new(Some(tokio::task::JoinSet::new())),
            sessions: Mutex::new(HashMap::new()),
            name,
            token,
            docs: tokio::sync::Mutex::new(()),
            pictures_max: basalt_common::attach::CHAT_PICTURES_MAX.into(),
        }))
    }

    pub async fn shutdown(&self) {
        let Some(mut replies) = self.replies.lock().unwrap().take() else { return };
        for session in self.sessions.lock().unwrap().values() {
            if let Some(ctx) = session.running.lock().unwrap().as_ref() {
                ctx.stop();
            }
        }
        // Allow the process groups their two-second grace period and the replies their final save.
        let _ = tokio::time::timeout(std::time::Duration::from_secs(6), async {
            tokio::join!(self.jobs.close(), async { while replies.join_next().await.is_some() {} })
        })
        .await;
        let parked: Vec<_> =
            self.sessions.lock().unwrap().values().filter_map(|s| s.parked.lock().unwrap().take()).collect();
        futures_util::future::join_all(parked.into_iter().map(|mut b| async move { b.shutdown().await })).await;
    }

    /// Put a chat in `mode`, and the reply that runs in it.
    pub fn set_mode(&self, s: &Sess, mode: Mode) {
        *s.mode.lock().unwrap() = Some(mode);
        if let Some(ctx) = s.running.lock().unwrap().as_ref() {
            ctx.set_mode(mode);
        }
    }

    pub fn session(&self, id: &str) -> Option<Arc<Sess>> {
        self.sessions.lock().unwrap().get(id).cloned()
    }

    pub fn emit(&self, v: Value) {
        let _ = self.events.send(v);
    }

    /// The docs folder of the engine on the machine the user is connected to: its installed `docs/` pages, read from
    /// the Manager and kept as `<tag>-<stamp>` in the data folder. The folder is current while the Manager's tag and
    /// stamp are the same; a new engine or a reinstall makes a new folder and drops the old ones.
    pub async fn docs_dir(&self, ep: &Endpoint) -> Result<PathBuf, String> {
        let _one = self.docs.lock().await;
        let list = match request(&self.clients, ep, reqwest::Method::GET, "/m/v1/engine/docs", None).await {
            Ok(v) => v,
            Err(e) if e.contains("no engine installed") => return Err("no engine installed".into()),
            Err(e) => return Err(format!("could not read the engine's docs: {e}")),
        };
        let (tag, stamp) = (list["tag"].as_str().unwrap_or(""), list["stamp"].as_str().unwrap_or(""));
        let plain = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
        if !plain(tag) || !plain(stamp) {
            return Err("the Manager sent no docs version".into());
        }
        let name = format!("{tag}-{stamp}");
        let root = self.paths.docs();
        let dir = root.join(&name);
        if dir.is_dir() {
            return Ok(dir);
        }
        let paths: Vec<String> = list["pages"]
            .as_array()
            .map(|a| a.iter().filter_map(|p| p["path"].as_str()).map(String::from).collect())
            .unwrap_or_default();
        if paths.len() > docs::MAX_FILES {
            return Err("the engine has too many docs pages".into());
        }
        let part = root.join(format!("{name}.part"));
        let _ = std::fs::remove_dir_all(&part);
        let fetches = paths.into_iter().map(|rel| {
            let part = part.clone();
            async move {
                if !docs::safe_page(&rel) {
                    return Err(format!("not a docs page: {rel}"));
                }
                let v =
                    request(&self.clients, ep, reqwest::Method::GET, &format!("/m/v1/engine/docs/{rel}"), None).await?;
                let text = v["content"].as_str().ok_or("a docs page came without content")?;
                if text.len() as u64 > docs::MAX_FILE {
                    return Err(format!("docs/{rel} is larger than {} bytes", docs::MAX_FILE));
                }
                let to = part.join(&rel);
                std::fs::create_dir_all(to.parent().unwrap()).map_err(|e| e.to_string())?;
                std::fs::write(&to, text).map_err(|e| e.to_string())
            }
        });
        let results: Vec<Result<(), String>> = futures_util::stream::iter(fetches).buffer_unordered(8).collect().await;
        if let Some(Err(e)) = results.into_iter().find(Result::is_err) {
            let _ = std::fs::remove_dir_all(&part);
            return Err(format!("could not read the engine's docs: {e}"));
        }
        std::fs::create_dir_all(&part).map_err(|e| e.to_string())?;
        std::fs::rename(&part, &dir).map_err(|e| e.to_string())?;
        // an earlier engine's pages are no longer read
        for e in std::fs::read_dir(&root).map_err(|e| e.to_string())?.flatten() {
            if e.file_name().to_string_lossy() != name && e.path().is_dir() {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
        Ok(dir)
    }

    /// Search the docs on the model's query and the user's latest message (`asked`).
    pub async fn docs_search(&self, ep: &Endpoint, q: &str, asked: &str) -> Result<Value, String> {
        let dir = self.docs_dir(ep).await?;
        let (q, asked) = (q.to_string(), asked.to_string());
        tokio::task::spawn_blocking(move || crate::docs::search(&dir, &q, &asked))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.message)
    }

    pub async fn docs_read(&self, ep: &Endpoint, path: &str, section: &str) -> Result<Value, String> {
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
        basalt_common::util::when_held(|| self.save_once(s))
    }

    fn save_once(&self, s: &Sess) -> Result<(), basalt_common::util::Unwritten> {
        let _guard = self.chat_io.lock().unwrap();
        let ((turns, queue), _) = s.turns.observe(|t| (t.to_vec(), s.turns.queued(Queue::saved)));
        let named = *s.named.lock().unwrap();
        let mut title = s.title.lock().unwrap();
        if !named {
            *title = crate::chats::title_of(turns.iter().chain(queue.iter().map(|w| &w.turn)));
        }
        let rec = crate::chats::Record {
            id: s.id.clone(),
            title: title.clone(),
            folder: s.folder.lock().unwrap().clone(),
            named,
            mode: serde_json::json!(*s.mode.lock().unwrap()),
            turns,
            queue,
            updated: 0,
        };
        drop(title);
        // A cancelled reply or a pending title may finish after DELETE.
        if !self.session(&s.id).is_some_and(|active| std::ptr::eq(active.as_ref(), s)) {
            return Ok(());
        }
        // nothing was asked yet, or the only message was taken back before it was
        if rec.turns.is_empty() && rec.queue.is_empty() {
            return Ok(self.chats.remove(&s.id)?);
        }
        s.saved.store(self.chats.put(rec)?, Ordering::SeqCst);
        Ok(())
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

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::{Path as P, State};
    use axum::routing::get;
    use axum::Json;
    use serde_json::json;

    /// (tag, stamp, page text) as the Manager serves them, and how many page reads it has answered.
    type Docs = Arc<Mutex<(String, String, String, usize)>>;

    async fn manager(docs: Docs) -> Endpoint {
        async fn list(State(d): State<Docs>) -> Json<Value> {
            let d = d.lock().unwrap();
            Json(json!({"tag": d.0, "stamp": d.1, "pages": [{"path": "a/b.md", "size": d.2.len()}]}))
        }
        async fn page(State(d): State<Docs>, P(p): P<String>) -> Json<Value> {
            let mut d = d.lock().unwrap();
            d.3 += 1;
            Json(json!({"path": p, "content": d.2}))
        }
        let app = axum::Router::new()
            .route("/m/v1/engine/docs", get(list))
            .route("/m/v1/engine/docs/{*path}", get(page))
            .with_state(docs);
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        Endpoint { host: "127.0.0.1".into(), port, fingerprint: None, token: "t".into() }
    }

    #[tokio::test]
    async fn the_docs_are_cached_per_engine_version_and_install() {
        let data = tempfile::tempdir().unwrap();
        let app = App::new(Paths::new(data.path().to_path_buf(), None), "box".into(), "tok".into()).unwrap();
        let docs: Docs = Arc::new(Mutex::new(("v1-dev".into(), "s1".into(), "# B\n\n## Vision\n\nold\n".into(), 0)));
        let ep = manager(docs.clone()).await;
        let a = app.docs_dir(&ep).await.unwrap();
        assert_eq!(std::fs::read_to_string(a.join("a/b.md")).unwrap(), "# B\n\n## Vision\n\nold\n");
        // the same engine and install: the copy is used, no page is read again
        assert_eq!(app.docs_dir(&ep).await.unwrap(), a);
        assert_eq!(docs.lock().unwrap().3, 1);
        // a reinstall of the same version (a new stamp) is read again, and the old copy is dropped
        *docs.lock().unwrap() = ("v1-dev".into(), "s2".into(), "# B\n\n## Vision\n\nnew\n".into(), 1);
        let b = app.docs_dir(&ep).await.unwrap();
        assert_ne!(a, b);
        assert!(!a.exists());
        assert!(std::fs::read_to_string(b.join("a/b.md")).unwrap().contains("new"));
        // another engine version
        docs.lock().unwrap().0 = "v2".into();
        let c = app.docs_dir(&ep).await.unwrap();
        assert_ne!(b, c);
        assert!(!b.exists() && c.is_dir());
        let found = app.docs_search(&ep, "vision", "").await.unwrap();
        assert_eq!(found["results"][0]["path"], "a/b.md");
    }

    #[tokio::test]
    async fn without_an_engine_the_docs_tools_say_so() {
        let data = tempfile::tempdir().unwrap();
        let app = App::new(Paths::new(data.path().to_path_buf(), None), "box".into(), "tok".into()).unwrap();
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let router = axum::Router::new().route(
            "/m/v1/engine/docs",
            get(|| async { (axum::http::StatusCode::NOT_FOUND, Json(json!({"error": "no engine installed"}))) }),
        );
        tokio::spawn(async move { axum::serve(l, router).await.unwrap() });
        let ep = Endpoint { host: "127.0.0.1".into(), port, fingerprint: None, token: "t".into() };
        assert_eq!(app.docs_dir(&ep).await.unwrap_err(), "no engine installed");
        assert_eq!(app.docs_read(&ep, "a.md", "").await.unwrap_err(), "no engine installed");
        assert!(!app.paths.docs().exists());
    }
}

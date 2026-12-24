//! Switching the engine to another version: install it when needed, check the config against it, stop the engine,
//! swap the active version, start it again and wait for its health. A version that does not come up healthy is
//! switched back, with the config as it was, and the reason is given in plain words.
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use serde_json::{json, Value};

use super::source::{self, Asset};
use super::{install, versions};
use crate::config::{self, Problem, Store, WriteError};
use crate::events::Hub;
use crate::server::{Launch, State, Supervisor};
use crate::settings::Paths;

/// What the current config means to a target version.
#[derive(Debug, Serialize, Clone, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Fit {
    /// The target reads it as it is (or there is no config, or the target ships no schema to check it with).
    Reads,
    /// The target wants a newer config shape; its own migration tool makes it, and the current file is kept.
    Migrate { from: u64, to: u64, tool: PathBuf },
    /// The target cannot read it: these keys are the problem. A copy without them can be kept for this version.
    Unreadable { keys: Vec<String>, problems: Vec<Problem> },
}

/// The keys a schema problem is about: an unexpected key names itself, any other problem names its place.
pub fn problem_keys(p: &Problem) -> Vec<String> {
    let base = p.at.trim_start_matches('/').replace('/', ".");
    if let Some(rest) = p.message.split("Additional properties are not allowed (").nth(1) {
        let names: Vec<String> = rest.split('\'').skip(1).step_by(2).map(String::from).collect();
        if !names.is_empty() {
            return names.into_iter().map(|n| if base.is_empty() { n } else { format!("{base}.{n}") }).collect();
        }
    }
    vec![if base.is_empty() { p.message.clone() } else { base }]
}

/// How the target in `dir` takes the config `text` (comments allowed), with model paths resolved in `config_dir`.
pub fn fit(text: Option<&str>, dir: &Path, config_dir: &Path) -> Fit {
    let (Some(text), Some(schema)) = (text, source::config_schema(dir)) else { return Fit::Reads };
    let problems: Vec<Problem> = config::check(text, Some(&schema), config_dir)
        .into_iter()
        .filter(|p| !p.message.ends_with("does not exist")) // the model files are the same for every version
        .collect();
    if problems.is_empty() {
        return Fit::Reads;
    }
    let have = serde_json::from_str::<Value>(&config::strip_comments(text)).ok().and_then(|v| v["version"].as_u64());
    let want = schema["properties"]["version"]["const"].as_u64();
    if let (Some(from), Some(to)) = (have, want) {
        let tool = dir.join("tools").join("migrations").join(format!("config_v{from}_to_v{to}.py"));
        if from < to && tool.exists() {
            return Fit::Migrate { from, to, tool };
        }
    }
    let mut keys: Vec<String> = problems.iter().flat_map(problem_keys).collect();
    keys.dedup();
    Fit::Unreadable { keys, problems }
}

/// The config text with the keys `fit` named removed (dotted paths, array indexes as numbers).
pub fn without_keys(text: &str, keys: &[String]) -> Result<String, String> {
    let mut v: Value = serde_json::from_str(&config::strip_comments(text)).map_err(|_| "Invalid syntax")?;
    for k in keys {
        let parts: Vec<&str> = k.split('.').collect();
        let (last, path) = parts.split_last().ok_or("empty key")?;
        let mut at = &mut v;
        for p in path {
            at = match at {
                Value::Object(m) => m.get_mut(*p),
                Value::Array(a) => p.parse::<usize>().ok().and_then(|i| a.get_mut(i)),
                _ => None,
            }
            .ok_or(format!("no {k} in the config"))?;
        }
        match at {
            Value::Object(m) => {
                m.remove(*last);
            }
            _ => return Err(format!("{k} cannot be left out")),
        }
    }
    Ok(serde_json::to_string_pretty(&v).unwrap() + "\n")
}

fn version_store(paths: &Paths, tag: &str) -> Store {
    Store::new(paths.version_config(tag), paths.config_history().join(tag))
}

/// Editing, checking and launching a version must all use the same file and history.
pub fn config_for(paths: &Paths, tag: &str) -> Store {
    let own = version_store(paths, tag);
    if own.path.exists() {
        own
    } else {
        Store::new(paths.config(), paths.config_history())
    }
}

/// What a switch needs from the Manager.
pub struct Switcher {
    pub paths: Paths,
    pub sup: Arc<Supervisor>,
    pub hub: Arc<Hub>,
    pub http: reqwest::Client,
    pub wrapper: Vec<String>,
    pub keep: usize,
    pub binding: crate::share::Binding,
    /// The GitHub repository engine releases come from.
    pub repo: String,
    /// How long a started engine has to answer its health check with its model loaded.
    pub health_timeout: Duration,
}

/// How the user answered a config the target cannot read.
#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ConfigChoice {
    /// Stop and ask (the default).
    #[default]
    Ask,
    /// Keep a copy without the unreadable keys for this version; the shared config is left as it is.
    Copy,
}

const VERSION_TIMEOUT: Duration = Duration::from_secs(30);
/// Loading a large model from disk takes minutes on a slow drive.
pub const HEALTH_TIMEOUT: Duration = Duration::from_secs(900);

impl Switcher {
    fn job(&self, tag: &str, step: &str, state: &str, error: Option<&str>) {
        self.hub.send(json!({"type": "job", "id": format!("switch-{tag}"), "kind": "switch", "tag": tag,
                             "step": step, "done": 0, "total": 0, "state": state, "error": error}));
    }

    fn target(&self, tag: &str) -> Result<(Store, Fit), String> {
        let store = config_for(&self.paths, tag);
        let text = match std::fs::read_to_string(&store.path) {
            Ok(text) => Some(text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(format!("{}: {e}", store.path.display())),
        };
        let check = fit(text.as_deref(), &self.paths.engines().join(tag), &store.dir());
        Ok((store, check))
    }

    pub fn fit(&self, tag: &str) -> Result<Fit, String> {
        self.target(tag).map(|(_, check)| check)
    }

    /// Switch to `tag`, installing it from `asset` when it is not installed yet. On a failed start the old version
    /// and config come back and the error says why.
    pub async fn switch(&self, tag: &str, asset: Option<Asset>, choice: ConfigChoice) -> Result<String, String> {
        // Every accepted switch needs a terminal event, including failures before activation.
        let result = self.perform_switch(tag, asset, choice).await;
        if let Err(reason) = &result {
            self.hub.log("manager", reason);
            self.job(tag, "failed", "failed", Some(reason));
        }
        result
    }

    async fn perform_switch(&self, tag: &str, asset: Option<Asset>, choice: ConfigChoice) -> Result<String, String> {
        let dir = self.paths.engines().join(tag);
        if !source::engine_binary(&dir).exists() {
            let asset = asset.ok_or(format!("Basalt {tag} is not installed and has no build for this machine"))?;
            self.job(tag, "download", "running", None);
            install::install(
                self.paths.clone(),
                self.http.clone(),
                self.hub.clone(),
                tag.to_string(),
                asset,
                &self.repo,
            )
            .await?;
        }
        self.job(tag, "check", "running", None);
        let (store, fit) = self.target(tag)?;
        if let Fit::Unreadable { keys, .. } = &fit {
            if choice != ConfigChoice::Copy {
                return Err(format!("Basalt {tag} cannot read these keys of your config: {}", keys.join(", ")));
            }
        }
        let was_running = matches!(self.sup.status().state, State::Running | State::Starting);
        if was_running {
            self.job(tag, "stop", "running", None);
            self.sup.stop().await?;
        }
        self.job(tag, "swap", "running", None);
        let before = versions::swap(&self.paths, tag)?;
        let prepared = match &fit {
            Fit::Reads => Ok(None),
            Fit::Migrate { tool, .. } => self.migrate(&dir, tool, store).await.map(Some),
            Fit::Unreadable { keys, .. } => {
                let copy = version_store(&self.paths, tag);
                store
                    .read()
                    .and_then(|text| without_keys(&text, keys))
                    .and_then(|text| {
                        let base = copy.read_revision()?.1;
                        save_config(copy, text, &dir, &base)
                    })
                    .map(Some)
            }
        };
        let (change, outcome) = match prepared {
            Ok(change) => (change, self.prove(tag, &dir, was_running).await),
            Err(e) => (None, Err(e)),
        };
        match outcome {
            Ok(()) => {
                let gone = versions::prune(&self.paths, self.keep, Some(tag));
                if !gone.is_empty() {
                    self.hub.log("manager", &format!("removed old engine versions: {}", gone.join(", ")));
                }
                self.job(tag, "done", "done", None);
                Ok(tag.to_string())
            }
            Err(why) => {
                let back = self.roll_back(&before, change, was_running).await;
                let msg = format!("Basalt {tag} did not start: {why}. {back}");
                Err(msg)
            }
        }
    }

    /// Run the target's own migration tool on the config, with the target's Python, and write the result through the
    /// same store that supplied the input.
    async fn migrate(&self, dir: &Path, tool: &Path, store: Store) -> Result<ConfigChange, String> {
        // the tool reads the file as it is now; what it makes is written only over that
        let base = store.read_revision()?.1;
        let temp = tempfile::tempdir_in(store.dir()).map_err(|e| e.to_string())?;
        let out = temp.path().join("migrated.json");
        let python = source::python(dir);
        let py = if python.exists() { python } else { PathBuf::from(if cfg!(windows) { "python" } else { "python3" }) };
        self.hub.log("manager", &format!("migrating the config with {}", tool.display()));
        let r = tokio::time::timeout(
            VERSION_TIMEOUT,
            crate::engine::command(&py)
                .arg(tool)
                .arg(&store.path)
                .arg("-o")
                .arg(&out)
                .current_dir(dir)
                .kill_on_drop(true)
                .output(),
        )
        .await
        .map_err(|_| "the config migration did not finish in 30 s".to_string())?
        .map_err(|e| format!("{}: {e}", py.display()))?;
        if !r.status.success() {
            return Err(format!("the config migration failed: {}", String::from_utf8_lossy(&r.stderr).trim()));
        }
        let text = std::fs::read_to_string(&out).map_err(|e| format!("{}: {e}", out.display()))?;
        save_config(store, text, dir, &base)
    }

    /// The new version proves itself: started and healthy with its model when the engine was running, else its binary
    /// answers `--version`.
    async fn prove(&self, tag: &str, dir: &Path, was_running: bool) -> Result<(), String> {
        if !was_running {
            self.job(tag, "health", "running", None);
            return binary_answers(dir).await;
        }
        self.job(tag, "start", "running", None);
        self.start(tag)?;
        self.job(tag, "health", "running", None);
        self.sup.wait_healthy(self.health_timeout).await
    }

    fn start(&self, tag: &str) -> Result<(), String> {
        let store = config_for(&self.paths, tag);
        let text = store.read()?;
        self.sup.start(Launch {
            engine_dir: self.paths.engines().join(tag),
            engine_tag: tag.to_string(),
            config: store.path,
            binding: self.binding.clone(),
            wrapper: self.wrapper.clone(),
            libs: super::cuda::ready(&self.paths)
                .ok_or("the CUDA libraries are not fetched yet: start the engine once")?,
            conversation_dir: crate::storage::launch_conversation_dir(&text, &self.paths.root),
        })
    }

    /// Put back the version and config from before the switch; answers what happened, for the message.
    async fn roll_back(&self, before: &versions::Before, change: Option<ConfigChange>, was_running: bool) -> String {
        if matches!(self.sup.status().state, State::Running | State::Starting) {
            let _ = self.sup.stop().await;
        }
        if let Err(e) = versions::restore(&self.paths, before) {
            return format!("Going back failed too: {e}");
        }
        if let Some(change) = change {
            if let Err(e) = change.undo() {
                return format!("Could not restore {}: {e}", change.store.path.display());
            }
        }
        let Some(old) = before.active.clone() else { return "No version was active before it.".into() };
        if was_running {
            if let Err(e) = self.start(&old) {
                return format!("Back on {old}, but it did not start: {e}");
            }
            if let Err(e) = self.sup.wait_healthy(self.health_timeout).await {
                return format!("Back on {old}, but it is not healthy either: {e}");
            }
        }
        format!("Back on {old}.")
    }
}

struct ConfigChange {
    store: Store,
    previous: String,
    written: String,
}

impl ConfigChange {
    fn undo(&self) -> Result<(), String> {
        // Startup can take minutes. Never remove or replace a later edit.
        let _one_at_a_time = crate::config::writing();
        if self.store.read()? != self.written {
            return Err("the config changed during startup and was left intact".into());
        }
        if self.previous.is_empty() {
            std::fs::remove_file(&self.store.path).map_err(|e| e.to_string())
        } else {
            let original = self.store.version(&self.previous)?;
            basalt_common::util::write_atomic(&self.store.path, original.as_bytes())
        }
    }
}

/// Write `written` over the file whose revision was `base` when it was read.
fn save_config(store: Store, written: String, dir: &Path, base: &str) -> Result<ConfigChange, String> {
    let previous = store.write(&written, source::config_schema(dir).as_ref(), Some(base)).map_err(|e| match e {
        WriteError::Problems(problems) => {
            let details = problems.iter().map(|p| p.message.as_str()).collect::<Vec<_>>().join("; ");
            format!("{}: {details}", store.path.display())
        }
        WriteError::Changed => format!("{}: the config changed while it was being written", store.path.display()),
    })?;
    Ok(ConfigChange { store, previous, written })
}

async fn binary_answers(dir: &Path) -> Result<(), String> {
    let bin = source::engine_binary(dir);
    let r = tokio::time::timeout(
        VERSION_TIMEOUT,
        crate::engine::command(&bin).arg("--version").current_dir(dir).kill_on_drop(true).output(),
    )
    .await
    .map_err(|_| "its binary did not answer --version in 30 s".to_string())?
    .map_err(|e| format!("its binary does not run: {e}"))?;
    if r.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&r.stderr);
        Err(format!("its binary failed: {}", err.lines().last().unwrap_or("no output").trim()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn problem(at: &str, message: &str) -> Problem {
        Problem { at: at.into(), message: message.into() }
    }

    #[test]
    fn names_the_keys_a_version_cannot_read() {
        assert_eq!(
            problem_keys(&problem("/models/0", "Additional properties are not allowed ('kv', 'mtp' were unexpected)")),
            ["models.0.kv", "models.0.mtp"]
        );
        assert_eq!(
            problem_keys(&problem("", "Additional properties are not allowed ('engine' was unexpected)")),
            ["engine"]
        );
        assert_eq!(problem_keys(&problem("/server/port", "\"x\" is not of type \"integer\"")), ["server.port"]);
    }

    #[test]
    fn leaves_out_keys_for_a_version_copy() {
        let t =
            "{\"version\": 2, // mine\n \"engine\": {\"a\": 1}, \"models\": [{\"model\": \"m\", \"kv\": \"nvfp4\"}]}";
        let v: Value =
            serde_json::from_str(&without_keys(t, &["engine".into(), "models.0.kv".into()]).unwrap()).unwrap();
        assert_eq!(v, json!({"version": 2, "models": [{"model": "m"}]}));
        assert!(without_keys(t, &["models.5.kv".into()]).is_err());
        assert_eq!(without_keys("{,}", &[]).unwrap_err(), "Invalid syntax");
    }

    fn schema(dir: &Path, version: u64, keys: &[&str]) {
        let props: serde_json::Map<String, Value> = keys.iter().map(|k| (k.to_string(), json!({}))).collect();
        let mut props = props;
        props.insert("version".into(), json!({"const": version}));
        let p = dir.join("docs").join("configuration");
        std::fs::create_dir_all(&p).unwrap();
        let s = json!({"type": "object", "properties": props, "additionalProperties": false});
        std::fs::write(p.join("basalt_config.schema.json"), s.to_string()).unwrap();
    }

    #[test]
    fn a_config_fits_migrates_or_is_unreadable() {
        let d = tempfile::tempdir().unwrap();
        let (eng, cfg) = (d.path().join("eng"), d.path());
        let text = r#"{"version": 2, "models": [], "engine": {}}"#;
        assert_eq!(fit(Some(text), &eng, cfg), Fit::Reads, "no schema: nothing to check against");
        schema(&eng, 2, &["models", "engine"]);
        assert_eq!(fit(Some(text), &eng, cfg), Fit::Reads);
        assert_eq!(fit(None, &eng, cfg), Fit::Reads);
        schema(&eng, 2, &["models"]);
        assert!(matches!(fit(Some(text), &eng, cfg), Fit::Unreadable { keys, .. } if keys == ["engine"]));
        schema(&eng, 3, &["models", "engine"]);
        assert!(matches!(fit(Some(text), &eng, cfg), Fit::Unreadable { .. }), "no migration tool");
        let tools = eng.join("tools").join("migrations");
        std::fs::create_dir_all(&tools).unwrap();
        std::fs::write(tools.join("config_v2_to_v3.py"), "").unwrap();
        assert!(matches!(fit(Some(text), &eng, cfg), Fit::Migrate { from: 2, to: 3, .. }));
    }

    #[test]
    fn rollback_leaves_edits_made_during_startup_intact() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path().into());
        let copy = version_store(&paths, "v1");
        let base = copy.read_revision().unwrap().1;
        let change = save_config(copy, "{}".into(), dir.path(), &base).unwrap();
        let later = r#"{"models":[]}"#;
        std::fs::write(&change.store.path, later).unwrap();
        assert!(change.undo().is_err());
        assert_eq!(change.store.read().unwrap(), later);
    }

    // These fake engine scripts run on Unix hosts.
    #[cfg(unix)]
    mod live {
        use super::*;
        use crate::engine::versions::tests::fake_install;
        use std::os::unix::fs::PermissionsExt;

        /// A fake engine build: `--version` answers (or fails), and `serve` runs a tiny health server (or exits 1).
        fn fake_engine(paths: &Paths, tag: &str, version_ok: bool, serves: bool) {
            fake_install(paths, tag);
            versions::touch(paths, tag).unwrap();
            let server = r#"import http.server, json, socketserver, sys, time
seen = [0]
class H(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path == "/api/state/stream":
            # held open with a frame a second, as the engine's own stream is
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.end_headers()
            while True:
                self.wfile.write(b"data: {}\n\n")
                self.wfile.flush()
                time.sleep(1)
        # like a real start: the first answers say the model is still loading
        seen[0] += self.path == "/health"
        body = json.dumps({"status": "ok", "loading": seen[0] < 4}).encode() if self.path == "/health" else b"{}"
        self.send_response(200 if self.path == "/health" else 404)
        self.send_header("Content-Type", "application/json")
        self.end_headers()
        self.wfile.write(body)
    def log_message(self, *a):
        pass
class S(http.server.ThreadingHTTPServer):
    # HTTPServer looks its own name up as it binds, which can take longer than the test waits
    server_bind = socketserver.TCPServer.server_bind
S(("127.0.0.1", int(sys.argv[1])), H).serve_forever()
"#;
            std::fs::write(paths.engines().join(tag).join("health.py"), server).unwrap();
            let script = format!(
                "#!/bin/sh\ncase \"$1\" in\n--version) {};;\nserve) {};;\nesac\n",
                if version_ok { format!("echo {tag}") } else { "echo broken >&2; exit 1".into() },
                if serves {
                    "while [ $# -gt 0 ]; do [ \"$1\" = --port ] && PORT=$2; shift; done; exec python3 health.py $PORT"
                } else {
                    "echo 'CUDA error: no kernel image for this card' >&2; exit 1"
                }
            );
            let bin = source::engine_binary(&paths.engines().join(tag));
            std::fs::write(&bin, script).unwrap();
            std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        }

        fn switcher(d: &Path) -> Switcher {
            let paths = Paths::new(d.to_path_buf());
            let libs = crate::engine::cuda::dir(&paths);
            std::fs::create_dir_all(&libs).unwrap();
            std::fs::write(libs.join(".complete"), "").unwrap();
            let http = basalt_common::fetch::client();
            let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
            let hub = Arc::new(Hub::default());
            Switcher {
                sup: Supervisor::new(port, hub.clone()),
                binding: crate::share::Binding {
                    host: "127.0.0.1".into(),
                    port,
                    setting: "engine_port",
                    key_file: Some(paths.engine_key()),
                },
                hub,
                http,
                wrapper: Vec::new(),
                keep: 3,
                repo: "jesdga95/basalt".into(),
                health_timeout: Duration::from_secs(20),
                paths,
            }
        }

        fn active(s: &Switcher) -> (String, Option<String>) {
            (install::active(&s.paths).unwrap().0, versions::previous(&s.paths))
        }

        #[tokio::test]
        async fn early_switch_failure_finishes_the_job() {
            let d = tempfile::tempdir().unwrap();
            let s = switcher(d.path());
            let mut events = s.hub.subscribe();
            let reason = s.switch("missing", None, ConfigChoice::Ask).await.unwrap_err();
            let jobs: Vec<_> = std::iter::from_fn(|| events.try_recv().ok()).filter(|v| v["type"] == "job").collect();
            assert_eq!(jobs.len(), 1);
            assert_eq!(jobs[0]["id"], "switch-missing");
            assert_eq!(jobs[0]["state"], "failed");
            assert_eq!(jobs[0]["error"], reason);
        }

        #[tokio::test]
        async fn switches_between_builds_and_rolls_back_one_that_fails_its_health() {
            let d = tempfile::tempdir().unwrap();
            let s = switcher(d.path());
            std::fs::write(s.paths.config(), r#"{"version": 2, "models": []}"#).unwrap();
            fake_engine(&s.paths, "v1", true, true);
            fake_engine(&s.paths, "v2", true, true);
            fake_engine(&s.paths, "v3", true, false);
            versions::swap(&s.paths, "v1").unwrap();
            s.start("v1").unwrap();
            s.sup.wait_healthy(Duration::from_secs(20)).await.unwrap();

            assert_eq!(s.switch("v2", None, ConfigChoice::Ask).await.unwrap(), "v2");
            assert_eq!(active(&s), ("v2".into(), Some("v1".into())));
            assert_eq!(s.sup.status().engine.as_deref(), Some("v2"));
            assert_eq!(s.sup.status().state, State::Running);

            let err = s.switch("v3", None, ConfigChoice::Ask).await.unwrap_err();
            assert!(err.starts_with("Basalt v3 did not start: the engine exited"), "{err}");
            assert!(err.ends_with("Back on v2."), "{err}");
            assert_eq!(active(&s), ("v2".into(), Some("v1".into())));
            assert_eq!((s.sup.status().engine.as_deref(), s.sup.status().state), (Some("v2"), State::Running));

            // the previous version is one switch away, and pruning kept it
            assert_eq!(s.switch("v1", None, ConfigChoice::Ask).await.unwrap(), "v1");
            assert_eq!(active(&s), ("v1".into(), Some("v2".into())));
            s.sup.stop().await.unwrap();
        }

        #[tokio::test]
        async fn a_stopped_engine_switches_when_the_binary_answers() {
            let d = tempfile::tempdir().unwrap();
            let s = switcher(d.path());
            fake_engine(&s.paths, "v1", true, true);
            fake_engine(&s.paths, "v2", false, true);
            versions::swap(&s.paths, "v1").unwrap();
            let err = s.switch("v2", None, ConfigChoice::Ask).await.unwrap_err();
            assert!(err.contains("its binary failed: broken") && err.ends_with("Back on v1."), "{err}");
            assert_eq!(active(&s).0, "v1");
            assert_eq!(s.sup.status().state, State::Stopped);
        }

        #[tokio::test]
        async fn returning_to_an_engine_preserves_its_edited_config_and_history() {
            let d = tempfile::tempdir().unwrap();
            let s = switcher(d.path());
            fake_engine(&s.paths, "v1", true, true);
            fake_engine(&s.paths, "v2", true, true);
            schema(&s.paths.engines().join("v1"), 2, &["models", "note"]);
            let shared = r#"{"version":2,"models":[],"engine":{}}"#;
            std::fs::write(s.paths.config(), shared).unwrap();
            versions::swap(&s.paths, "v2").unwrap();
            s.switch("v1", None, ConfigChoice::Copy).await.unwrap();

            let (url, owner, _) = crate::api::tests::serve_for_test(d.path()).await;
            let client = basalt_common::fetch::client();
            let edit = r#"{"version":2,"models":[],"note":"edited"}"#;
            let copy = s.paths.version_config("v1");
            let original = std::fs::read_to_string(&copy).unwrap();
            client
                .put(format!("{url}/m/v1/config"))
                .bearer_auth(&owner)
                .json(&json!({"text":edit}))
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap();
            assert_eq!(std::fs::read_to_string(&copy).unwrap(), edit);
            s.switch("v2", None, ConfigChoice::Ask).await.unwrap();
            assert_eq!(std::fs::read_to_string(s.paths.config()).unwrap(), shared);
            // Even a previously confirmed copy request must respect the saved version.
            s.switch("v1", None, ConfigChoice::Copy).await.unwrap();
            assert_eq!(std::fs::read_to_string(&copy).unwrap(), edit);
            let history = Store::new(copy, s.paths.config_history().join("v1"));
            assert_eq!(history.history().len(), 1);
            assert_eq!(history.version(&history.history()[0].id).unwrap(), original);
            assert!(Store::new(s.paths.config(), s.paths.config_history()).history().is_empty());
            s.switch("v2", None, ConfigChoice::Ask).await.unwrap();
            s.switch("v1", None, ConfigChoice::Ask).await.unwrap();
            assert_eq!(std::fs::read_to_string(s.paths.version_config("v1")).unwrap(), edit);
        }

        #[tokio::test]
        async fn failed_switch_preserves_an_existing_copy_and_removes_only_a_new_one() {
            let d = tempfile::tempdir().unwrap();
            let s = switcher(d.path());
            fake_engine(&s.paths, "v1", true, true);
            fake_engine(&s.paths, "v2", false, true);
            versions::swap(&s.paths, "v1").unwrap();
            schema(&s.paths.engines().join("v2"), 2, &["models"]);
            let shared = r#"{"version":2,"models":[],"engine":{}}"#;
            let edited = r#"{"version":2,"models":[],"note":"mine"}"#;
            std::fs::write(s.paths.config(), shared).unwrap();
            let copy = s.paths.version_config("v2");
            assert!(s.switch("v2", None, ConfigChoice::Copy).await.unwrap_err().contains("broken"));
            assert!(!copy.exists());
            std::fs::write(&copy, edited).unwrap();
            assert!(s.switch("v2", None, ConfigChoice::Copy).await.unwrap_err().contains("broken"));
            assert_eq!(std::fs::read_to_string(copy).unwrap(), edited);
            assert_eq!(std::fs::read_to_string(s.paths.config()).unwrap(), shared);
            assert_eq!(active(&s).0, "v1");
        }

        #[tokio::test]
        async fn migrates_with_a_backup_or_keeps_a_copy_for_a_version_that_cannot_read_the_config() {
            let d = tempfile::tempdir().unwrap();
            let s = switcher(d.path());
            let original = "{\"version\": 2, \"models\": [], \"engine\": {}}\n";
            std::fs::write(s.paths.config(), original).unwrap();
            fake_engine(&s.paths, "v1", true, true);
            fake_engine(&s.paths, "v3", true, true);
            fake_engine(&s.paths, "v0", true, true);
            versions::swap(&s.paths, "v1").unwrap();
            let v3 = s.paths.engines().join("v3");
            schema(&v3, 3, &["models", "engine"]);
            let tools = v3.join("tools").join("migrations");
            std::fs::create_dir_all(&tools).unwrap();
            std::fs::write(
                tools.join("config_v2_to_v3.py"),
                "import json, sys\nc = json.load(open(sys.argv[1]))\nc['version'] = 3\njson.dump(c, open(sys.argv[3], 'w'))\n",
            )
            .unwrap();
            s.switch("v3", None, ConfigChoice::Ask).await.unwrap();
            let now: Value = serde_json::from_str(&std::fs::read_to_string(s.paths.config()).unwrap()).unwrap();
            assert_eq!(now["version"], 3);
            let shared = config_for(&s.paths, "v3");
            let kept = shared.history();
            assert_eq!(shared.version(&kept[0].id).unwrap(), original, "the v2 file is kept");

            // A version with its own older copy migrates that file and keeps separate history.
            s.switch("v1", None, ConfigChoice::Ask).await.unwrap();
            let own = version_store(&s.paths, "v3");
            let edited = r#"{"version":2,"models":[],"engine":{"edited":true}}"#;
            std::fs::write(&own.path, edited).unwrap();
            s.switch("v3", None, ConfigChoice::Ask).await.unwrap();
            let migrated: Value = serde_json::from_str(&own.read().unwrap()).unwrap();
            assert_eq!(migrated["version"], 3);
            assert_eq!(migrated["engine"]["edited"], true);
            assert_eq!(own.version(&own.history()[0].id).unwrap(), edited);
            assert_eq!(shared.history().len(), 1);
            assert_eq!(serde_json::from_str::<Value>(&shared.read().unwrap()).unwrap(), now);

            // an older build that knows no "engine" key: asked first, then a copy for it alone
            schema(&s.paths.engines().join("v0"), 3, &["models"]);
            let before = std::fs::read_to_string(s.paths.config()).unwrap();
            let err = s.switch("v0", None, ConfigChoice::Ask).await.unwrap_err();
            assert!(err.contains("cannot read these keys of your config: engine"), "{err}");
            assert_eq!(active(&s).0, "v3");
            s.switch("v0", None, ConfigChoice::Copy).await.unwrap();
            assert_eq!(std::fs::read_to_string(s.paths.config()).unwrap(), before, "the shared config is untouched");
            assert_eq!(config_for(&s.paths, "v0").path, s.paths.version_config("v0"));
            assert!(!std::fs::read_to_string(s.paths.version_config("v0")).unwrap().contains("engine"));
        }
    }
}

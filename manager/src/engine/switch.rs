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
use crate::config::{self, Problem, Store};
use crate::events::Hub;
use crate::server::{Launch, State, Supervisor};
use crate::settings::Paths;
use basalt_common::util::write_atomic;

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
    let mut v: Value = serde_json::from_str(&config::strip_comments(text)).map_err(|e| e.to_string())?;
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

/// The config file a version runs: its own copy when one was kept for it, else the shared file.
pub fn config_for(paths: &Paths, tag: &str) -> PathBuf {
    let own = paths.version_config(tag);
    if own.exists() {
        own
    } else {
        paths.config()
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
    fn store(&self) -> Store {
        Store::new(self.paths.config(), self.paths.config_history())
    }

    fn job(&self, tag: &str, step: &str, state: &str, error: Option<&str>) {
        self.hub.send(json!({"type": "job", "id": format!("switch-{tag}"), "kind": "switch", "tag": tag,
                             "step": step, "done": 0, "total": 0, "state": state, "error": error}));
    }

    /// The fit of the current config to an installed `tag`, before anything changes.
    pub fn fit(&self, tag: &str) -> Fit {
        let text = std::fs::read_to_string(self.paths.config()).ok();
        fit(text.as_deref(), &self.paths.engines().join(tag), &self.store().dir())
    }

    /// Switch to `tag`, installing it from `asset` when it is not installed yet. On a failed start the old version
    /// and config come back and the error says why.
    pub async fn switch(&self, tag: &str, asset: Option<Asset>, choice: ConfigChoice) -> Result<String, String> {
        let dir = self.paths.engines().join(tag);
        if !source::engine_binary(&dir).exists() {
            let asset = asset.ok_or(format!("Basalt {tag} is not installed and has no build for this machine"))?;
            self.job(tag, "download", "running", None);
            install::install(self.paths.clone(), self.http.clone(), self.hub.clone(), tag.to_string(), asset).await?;
        }
        self.job(tag, "check", "running", None);
        let fit = self.fit(tag);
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
        let mut kept_config = None;
        let mut made_copy = false;
        let prepared = match &fit {
            Fit::Reads => Ok(()),
            Fit::Migrate { tool, .. } => self.migrate(&dir, tool).await.map(|id| kept_config = Some(id)),
            Fit::Unreadable { keys, .. } => {
                let text = self.store().read()?;
                without_keys(&text, keys)
                    .and_then(|t| write_atomic(&self.paths.version_config(tag), t.as_bytes()))
                    .map(|_| made_copy = true)
            }
        };
        let outcome = match prepared {
            Ok(()) => self.prove(tag, &dir, was_running).await,
            Err(e) => Err(e),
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
                let back = self.roll_back(tag, &before, kept_config.as_deref(), made_copy, was_running).await;
                let msg = format!("Basalt {tag} did not start: {why}. {back}");
                self.hub.log("manager", &msg);
                self.job(tag, "rolled back", "failed", Some(&msg));
                Err(msg)
            }
        }
    }

    /// Run the target's own migration tool on the config, with the target's Python, and write the result through the
    /// config store, which keeps the current file. Answers the kept version's id.
    async fn migrate(&self, dir: &Path, tool: &Path) -> Result<String, String> {
        let out = self.paths.config().with_extension("migrated.json");
        let python = source::python(dir);
        let py = if python.exists() { python } else { PathBuf::from(if cfg!(windows) { "python" } else { "python3" }) };
        self.hub.log("manager", &format!("migrating the config with {}", tool.display()));
        let r = tokio::time::timeout(
            VERSION_TIMEOUT,
            tokio::process::Command::new(&py)
                .arg(tool)
                .arg(self.paths.config())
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
        let _ = std::fs::remove_file(&out);
        self.store().write(&text, source::config_schema(dir).as_ref()).map_err(|p| {
            format!(
                "the migrated config has problems: {}",
                p.iter().map(|x| x.message.clone()).collect::<Vec<_>>().join("; ")
            )
        })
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
        self.sup.start(Launch {
            engine_dir: self.paths.engines().join(tag),
            engine_tag: tag.to_string(),
            config: config_for(&self.paths, tag),
            binding: self.binding.clone(),
            wrapper: self.wrapper.clone(),
            libs: super::cuda::ready(&self.paths)
                .ok_or("the CUDA libraries are not fetched yet: start the engine once")?,
            conversation_dir: crate::storage::launch_conversation_dir(
                &std::fs::read_to_string(config_for(&self.paths, tag)).unwrap_or_default(),
                &self.paths.root,
            ),
        })
    }

    /// Put back the version and config from before the switch; answers what happened, for the message.
    async fn roll_back(
        &self,
        tag: &str,
        before: &versions::Before,
        kept_config: Option<&str>,
        made_copy: bool,
        was_running: bool,
    ) -> String {
        if matches!(self.sup.status().state, State::Running | State::Starting) {
            let _ = self.sup.stop().await;
        }
        if let Err(e) = versions::restore(&self.paths, before) {
            return format!("Going back failed too: {e}");
        }
        if let Some(id) = kept_config.filter(|id| !id.is_empty()) {
            let _ = self.store().rollback(id, None);
        }
        if made_copy {
            let _ = std::fs::remove_file(self.paths.version_config(tag));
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

async fn binary_answers(dir: &Path) -> Result<(), String> {
    let bin = source::engine_binary(dir);
    let r = tokio::time::timeout(
        VERSION_TIMEOUT,
        tokio::process::Command::new(&bin).arg("--version").current_dir(dir).kill_on_drop(true).output(),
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

    // the engine runs on Linux and Windows boxes only; these scripts are Linux's
    #[cfg(target_os = "linux")]
    mod live {
        use super::*;
        use crate::engine::versions::tests::fake_install;
        use std::os::unix::fs::PermissionsExt;

        /// A fake engine build: `--version` answers (or fails), and `serve` runs a tiny health server (or exits 1).
        fn fake_engine(paths: &Paths, tag: &str, version_ok: bool, serves: bool) {
            fake_install(paths, tag);
            versions::touch(paths, tag).unwrap();
            let server = r#"import http.server, json, sys, time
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
http.server.ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), H).serve_forever()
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
                health_timeout: Duration::from_secs(20),
                paths,
            }
        }

        fn active(s: &Switcher) -> (String, Option<String>) {
            (install::active(&s.paths).unwrap().0, versions::previous(&s.paths))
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
            let kept = s.store().history();
            assert_eq!(s.store().version(&kept[0].id).unwrap(), original, "the v2 file is kept");

            // an older build that knows no "engine" key: asked first, then a copy for it alone
            schema(&s.paths.engines().join("v0"), 3, &["models"]);
            let before = std::fs::read_to_string(s.paths.config()).unwrap();
            let err = s.switch("v0", None, ConfigChoice::Ask).await.unwrap_err();
            assert!(err.contains("cannot read these keys of your config: engine"), "{err}");
            assert_eq!(active(&s).0, "v3");
            s.switch("v0", None, ConfigChoice::Copy).await.unwrap();
            assert_eq!(std::fs::read_to_string(s.paths.config()).unwrap(), before, "the shared config is untouched");
            assert_eq!(config_for(&s.paths, "v0"), s.paths.version_config("v0"));
            assert!(!std::fs::read_to_string(s.paths.version_config("v0")).unwrap().contains("engine"));
        }
    }
}

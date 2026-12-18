//! The Manager's own settings (`manager.json` in its data folder) and the paths it derives from them.
use std::path::PathBuf;

use basalt_common::util::write_atomic;
use serde::{Deserialize, Serialize};

pub const DEFAULT_PORT: u16 = 7443;
pub const DEFAULT_ENGINE_PORT: u16 = 18080;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ModelDir {
    pub path: PathBuf,
    /// Downloads go to the writable folder and only its packs can be deleted.
    #[serde(default)]
    pub writable: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// The name the app shows for this machine.
    pub name: String,
    pub port: u16,
    /// Also listen on this machine's private addresses (LAN, tailnet), not only loopback.
    pub lan: bool,
    /// Folders holding `.basalt` packs; exactly one should be writable.
    pub model_dirs: Vec<ModelDir>,
    /// The port `basalt serve` listens on, always on 127.0.0.1.
    pub engine_port: u16,
    /// Serve the engine's API on this machine's network (0.0.0.0 on `share_port`) instead of loopback only.
    pub share_api: bool,
    pub share_port: u16,
    /// Shared engine needs the API key. Off only takes effect while `share_api` is on.
    pub share_key: bool,
    /// A command the engine is started under, such as `systemd-run --user --scope --`.
    pub engine_wrapper: Vec<String>,
    /// The GitHub repository engine releases come from.
    pub engine_repo: String,
    /// Engine versions kept besides the current one (the previous one and the running one are always kept).
    pub engine_keep: usize,
}

pub const DEFAULT_SHARE_PORT: u16 = 8080;
pub const DEFAULT_ENGINE_KEEP: usize = 3;

impl Default for Settings {
    fn default() -> Self {
        Settings {
            name: hostname(),
            port: DEFAULT_PORT,
            lan: false,
            model_dirs: Vec::new(),
            engine_port: DEFAULT_ENGINE_PORT,
            share_api: false,
            share_port: DEFAULT_SHARE_PORT,
            share_key: true,
            engine_wrapper: Vec::new(),
            engine_repo: "jesdga95/basalt".into(),
            engine_keep: DEFAULT_ENGINE_KEEP,
        }
    }
}

pub fn hostname() -> String {
    sysinfo::System::host_name().ok().unwrap_or_else(|| "this machine".into())
}

/// The data folder and everything the Manager keeps in it.
#[derive(Clone, Debug)]
pub struct Paths {
    pub root: PathBuf,
}

impl Paths {
    /// The data folder, made absolute once here: every path derived from it (the models folder, the config, a model's
    /// path written into the config) is then absolute, and nothing joins the folder to a relative path a second time.
    pub fn new(root: PathBuf) -> Self {
        let root = std::path::absolute(&root).unwrap_or(root);
        Paths { root }
    }
    pub fn settings(&self) -> PathBuf {
        self.root.join("manager.json")
    }
    pub fn cert(&self) -> PathBuf {
        self.root.join("tls").join("cert.der")
    }
    pub fn cert_key(&self) -> PathBuf {
        self.root.join("tls").join("key.der")
    }
    pub fn devices(&self) -> PathBuf {
        self.root.join("devices.json")
    }
    pub fn owner_token(&self) -> PathBuf {
        self.root.join("owner.token")
    }
    pub fn engines(&self) -> PathBuf {
        self.root.join("engines")
    }
    pub fn active_engine(&self) -> PathBuf {
        self.root.join("engines").join("active")
    }
    pub fn config(&self) -> PathBuf {
        self.root.join("basalt_config.json")
    }
    /// The engine version that was active before the current one.
    pub fn previous_engine(&self) -> PathBuf {
        self.engines().join("previous")
    }
    /// Engine versions, most recently installed or used first.
    pub fn recent_engines(&self) -> PathBuf {
        self.engines().join("recent.json")
    }
    /// The config a version runs instead of the shared one, kept beside it so model paths stay valid.
    pub fn version_config(&self, tag: &str) -> PathBuf {
        let c = self.config();
        c.with_file_name(format!("basalt_config.{tag}.json"))
    }
    pub fn config_history(&self) -> PathBuf {
        self.root.join("config-history")
    }
    pub fn engine_key(&self) -> PathBuf {
        self.root.join("engine.key")
    }
    pub fn default_models(&self) -> PathBuf {
        self.root.join("models")
    }
    pub fn cuda(&self) -> PathBuf {
        self.root.join("cuda")
    }
    pub fn tools(&self) -> PathBuf {
        self.root.join("tools")
    }
    /// The packs the Manager downloaded, by path: what "remove models" may delete in a folder the person picked.
    pub fn downloaded(&self) -> PathBuf {
        self.root.join("downloads.json")
    }
    /// The packs' headers, metadata and small sections the fit preview plans from, one sparse file per pack hash.
    pub fn fit_cache(&self) -> PathBuf {
        self.root.join("cache").join("fit")
    }
}

/// The default data folder, by the OS's pattern (as the agent's): $XDG_DATA_HOME/basalt-manager or
/// ~/.local/share/basalt-manager on Linux, ~/Library/Application Support/Basalt/Manager on macOS,
/// %LOCALAPPDATA%\Basalt\Manager on Windows.
pub fn default_root() -> PathBuf {
    let os = if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    };
    root_for(os, |k| std::env::var_os(k))
}

/// `default_root` for `os`, reading the environment through `var`.
fn root_for(os: &str, var: impl Fn(&str) -> Option<std::ffi::OsString>) -> PathBuf {
    let home = || var("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    match os {
        "windows" => {
            var("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(".")).join("Basalt").join("Manager")
        }
        "macos" => home().join("Library").join("Application Support").join("Basalt").join("Manager"),
        _ => var("XDG_DATA_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home().join(".local").join("share"))
            .join("basalt-manager"),
    }
}

/// Read without changing the data folder, even on the first start.
pub fn read(paths: &Paths) -> Result<Option<Settings>, String> {
    let p = paths.settings();
    match std::fs::read_to_string(&p) {
        Ok(text) => serde_json::from_str::<Settings>(&text).map(Some).map_err(|e| format!("{}: {e}", p.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", p.display())),
    }
}

pub fn load(paths: &Paths) -> Result<Settings, String> {
    initialize(paths, read(paths)?)
}

pub fn initialize(paths: &Paths, saved: Option<Settings>) -> Result<Settings, String> {
    let mut s = match saved {
        Some(s) => s,
        None => {
            let s = Settings::default();
            save(paths, &s)?;
            s
        }
    };
    if s.model_dirs.is_empty() {
        // the default folder is the Manager's own: it is there whether or not a model was downloaded
        let default = paths.default_models();
        std::fs::create_dir_all(&default).map_err(|e| format!("{}: {e}", default.display()))?;
        s.model_dirs.push(ModelDir { path: default, writable: true });
    }
    Ok(s)
}

pub fn save(paths: &Paths, s: &Settings) -> Result<(), String> {
    std::fs::create_dir_all(&paths.root).map_err(|e| format!("{}: {e}", paths.root.display()))?;
    let text = serde_json::to_string_pretty(s).map_err(|e| e.to_string())?;
    write_atomic(&paths.settings(), text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_data_folder_follows_each_os() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |k: &str| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| (*v).into())
        };
        assert_eq!(
            root_for("linux", env(&[("HOME", "/home/j")])),
            PathBuf::from("/home/j/.local/share/basalt-manager")
        );
        assert_eq!(
            root_for("linux", env(&[("HOME", "/home/j"), ("XDG_DATA_HOME", "/data")])),
            PathBuf::from("/data/basalt-manager")
        );
        assert_eq!(
            root_for("macos", env(&[("HOME", "/Users/j"), ("XDG_DATA_HOME", "/data")])),
            PathBuf::from("/Users/j/Library/Application Support/Basalt/Manager")
        );
        assert_eq!(
            root_for("windows", env(&[("LOCALAPPDATA", "C:/Users/j/AppData/Local")])),
            PathBuf::from("C:/Users/j/AppData/Local/Basalt/Manager")
        );
    }

    #[test]
    fn defaults_are_written_and_reloaded() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path().to_path_buf());
        let s = load(&paths).unwrap();
        assert_eq!(s.port, DEFAULT_PORT);
        assert!(!s.lan);
        assert_eq!(s.model_dirs, vec![ModelDir { path: paths.default_models(), writable: true }]);
        assert!(paths.settings().exists());
        assert!(paths.default_models().is_dir(), "the default models folder exists without a download");
    }

    #[test]
    fn a_chosen_folder_that_went_missing_is_not_recreated() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path().to_path_buf());
        let gone = dir.path().join("elsewhere").join("models");
        let chosen =
            Settings { model_dirs: vec![ModelDir { path: gone.clone(), writable: true }], ..Settings::default() };
        save(&paths, &chosen).unwrap();
        assert_eq!(load(&paths).unwrap().model_dirs[0].path, gone);
        assert!(!gone.exists());
        assert!(!paths.default_models().exists());
    }

    #[test]
    fn a_relative_data_dir_is_made_absolute_once() {
        let paths = Paths::new(PathBuf::from("./data"));
        assert!(paths.root.is_absolute());
        assert!(!paths.root.components().any(|c| c == std::path::Component::CurDir));
        // the model path written into the config, and the way the config check resolves it, name the same file
        let model = paths.default_models().join("Qwen4-35B-A3B-NVFP4.basalt");
        assert!(model.is_absolute());
        assert_eq!(paths.root.join(&model), model);
        let text = format!(r#"{{"models": [{{"alias": "qwen4", "model": {:?}}}]}}"#, model.display().to_string());
        let problems = crate::config::check(&text, None, &paths.root);
        assert_eq!(problems.len(), 1);
        assert_eq!(problems[0].message, format!("{} does not exist", model.display()));
    }

    #[test]
    fn the_share_keys_default_off_and_unknown_neighbours_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path().to_path_buf());
        let s = load(&paths).unwrap();
        assert!(!s.share_api && s.share_key);
        assert_eq!(s.share_port, DEFAULT_SHARE_PORT);
        std::fs::write(paths.settings(), r#"{"share_api": true, "share_port": 18391, "share_key": false}"#).unwrap();
        let s = load(&paths).unwrap();
        assert!(s.share_api && !s.share_key);
        assert_eq!(s.share_port, 18391);
        std::fs::write(paths.settings(), r#"{"share_prot": 1}"#).unwrap();
        assert!(load(&paths).unwrap_err().contains("unknown field"));
    }

    #[test]
    fn unknown_keys_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path().to_path_buf());
        std::fs::write(paths.settings(), r#"{"prot": 1}"#).unwrap();
        assert!(load(&paths).unwrap_err().contains("unknown field"));
    }
}

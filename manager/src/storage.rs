//! Storage and caches under /m/v1/storage: the drives that hold the models, the Manager's data and the engine's
//! conversation files; the size of those files and a way to clear them; and the hardware's live figures (GPU memory,
//! use and temperature, RAM, CPU).
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Serialize;
use serde_json::{json, Value};

use crate::api::App;
use crate::server::State as Run;

type S = State<Arc<App>>;

pub struct Refused(StatusCode, String);

impl IntoResponse for Refused {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error": self.1}))).into_response()
    }
}

pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/m/v1/storage", get(storage)).route("/m/v1/storage/clear", post(clear))
}

#[derive(Debug, Serialize, PartialEq)]
pub struct LiveGpu {
    pub index: u32,
    pub name: String,
    pub vram_mib: u64,
    pub used_mib: u64,
    pub util_pct: Option<u32>,
    pub temp_c: Option<u32>,
}

/// Rows of `nvidia-smi --query-gpu=index,name,memory.total,memory.used,utilization.gpu,temperature.gpu`.
pub fn parse_live(csv: &str) -> Vec<LiveGpu> {
    csv.lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split(',').map(str::trim).collect();
            (f.len() >= 6).then_some(())?;
            Some(LiveGpu {
                index: f[0].parse().ok()?,
                name: f[1].trim_start_matches("NVIDIA ").trim_start_matches("GeForce ").to_string(),
                vram_mib: f[2].parse().unwrap_or(0),
                used_mib: f[3].parse().unwrap_or(0),
                util_pct: f[4].parse().ok(),
                temp_c: f[5].parse().ok(),
            })
        })
        .collect()
}

/// The folder the engine the Manager runs keeps its conversation files in: inside the Manager's data folder.
pub fn managed_conversation_dir(data: &Path) -> PathBuf {
    data.join("cache").join("conversations")
}

/// The `conversation-cache-dir` values a config names, in its `engine` block and its model entries, as written.
fn named_dirs(config: &str) -> Vec<String> {
    let v: Value = serde_json::from_str(&crate::config::strip_comments(config)).unwrap_or(Value::Null);
    std::iter::once(&v["engine"])
        .chain(v["models"].as_array().into_iter().flatten())
        .filter_map(|b| b.get("conversation-cache-dir").and_then(Value::as_str).map(String::from))
        .collect()
}

/// The `--conversation-cache-dir` the Manager gives the engine it starts: the Manager's own folder, unless the
/// config names one (the user chose it, and the command line would win over a model's own).
pub fn launch_conversation_dir(config: &str, data: &Path) -> Option<PathBuf> {
    named_dirs(config).is_empty().then(|| managed_conversation_dir(data))
}

/// Every folder the Manager counts and clears: its own conversation folder and any `conversation-cache-dir` the
/// config names (relative to the config's folder). The user's own `~/.cache/basalt` is never looked at: a Basalt run
/// outside the Manager keeps its files there.
pub fn conversation_dirs(config: &str, config_dir: &Path, data: &Path) -> Vec<PathBuf> {
    let mut out = vec![managed_conversation_dir(data)];
    for d in named_dirs(config) {
        let p = config_dir.join(d);
        if !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

/// Bytes and files under `dir`, counted without following links.
pub fn size_of(dir: &Path) -> (u64, u64) {
    let mut total = (0, 0);
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_dir() {
            let (b, n) = size_of(&e.path());
            total = (total.0 + b, total.1 + n);
        } else if ft.is_file() {
            total = (total.0 + e.metadata().map(|m| m.len()).unwrap_or(0), total.1 + 1);
        }
    }
    total
}

fn conversation_dirs_of(app: &App) -> Vec<PathBuf> {
    let config = app.paths.config();
    let text = std::fs::read_to_string(&config).unwrap_or_default();
    conversation_dirs(&text, config.parent().unwrap_or(Path::new(".")), &app.paths.root)
}

async fn storage(State(app): S) -> Json<Value> {
    let dirs = app.settings.read().unwrap().model_dirs.clone();
    let conv = conversation_dirs_of(&app);
    let data = app.paths.config().parent().map(Path::to_path_buf).unwrap_or_default();
    let v = tokio::task::spawn_blocking(move || {
        use sysinfo::System;
        let machine = crate::hw::probe();
        let mut sys = System::new().expect("system info");
        sys.refresh_cpu_usage();
        std::thread::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL.max(std::time::Duration::from_millis(200)));
        sys.refresh_cpu_usage();
        let query = "--query-gpu=index,name,memory.total,memory.used,utilization.gpu,temperature.gpu";
        let gpus = std::process::Command::new("nvidia-smi")
            .args([query, "--format=csv,noheader,nounits"])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| parse_live(&String::from_utf8_lossy(&o.stdout)))
            .unwrap_or_default();
        // each drive once, with what it holds
        let mut drives: Vec<(String, u64, u64, Vec<String>)> = Vec::new();
        let mut hold = |path: &Path, what: String| {
            let p = path.display().to_string();
            let Some(d) = machine.disks.iter().filter(|d| p.starts_with(&d.mount)).max_by_key(|d| d.mount.len()) else {
                return;
            };
            match drives.iter_mut().find(|x| x.0 == d.mount) {
                Some(x) if !x.3.contains(&what) => x.3.push(what),
                Some(_) => {}
                None => drives.push((d.mount.clone(), d.total_mib, d.free_mib, vec![what])),
            }
        };
        for d in &dirs {
            hold(&d.path, format!("models in {}", d.path.display()));
        }
        hold(&data, "the Manager's data".into());
        for c in &conv {
            hold(c, "conversation files".into());
        }
        let conversations: Vec<Value> = conv
            .iter()
            .map(|c| {
                let (bytes, files) = size_of(c);
                json!({"path": c, "bytes": bytes, "files": files})
            })
            .collect();
        json!({
            "drives": drives.into_iter().map(|(mount, total, free, holds)| json!({"mount": mount, "total_mib": total, "free_mib": free, "holds": holds})).collect::<Vec<_>>(),
            "conversations": conversations,
            "hardware": {"gpus": gpus, "ram_mib": machine.ram_mib, "ram_free_mib": machine.ram_free_mib,
                         "cpu": machine.cpu, "cores": machine.cores, "cpu_pct": sys.global_cpu_usage().round()},
        })
    })
    .await
    .unwrap_or(Value::Null);
    Json(v)
}

/// Empty each folder (the folders stay); answers the bytes and files removed.
fn empty(dirs: &[PathBuf]) -> Result<(u64, u64), String> {
    let mut freed = (0, 0);
    for d in dirs {
        let (b, n) = size_of(d);
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let p = e.path();
            let gone = if e.file_type().is_ok_and(|t| t.is_dir()) {
                std::fs::remove_dir_all(&p)
            } else {
                std::fs::remove_file(&p)
            };
            gone.map_err(|e| format!("{}: {e}", p.display()))?;
        }
        freed = (freed.0 + b, freed.1 + n);
    }
    Ok(freed)
}

/// Delete the conversation files. The engine holds them while it runs, so it must be stopped first; its RAM tier
/// empties when it stops.
async fn clear(State(app): S) -> Result<Json<Value>, Refused> {
    if !matches!(app.sup.status().state, Run::Stopped | Run::Failed) {
        return Err(Refused(
            StatusCode::CONFLICT,
            "stop the engine first: it holds the conversation files while it runs".into(),
        ));
    }
    let freed = empty(&conversation_dirs_of(&app)).map_err(|e| Refused(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(json!({"freed_bytes": freed.0, "files": freed.1})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_gpu_rows_parse_with_missing_figures() {
        let rows = parse_live(
            "0, NVIDIA GeForce RTX 5090, 32607, 1200, 37, 41\n1, NVIDIA GeForce RTX 5060 Ti, 16311, 3, [N/A], [N/A]\n",
        );
        assert_eq!(
            rows[0],
            LiveGpu {
                index: 0,
                name: "RTX 5090".into(),
                vram_mib: 32607,
                used_mib: 1200,
                util_pct: Some(37),
                temp_c: Some(41)
            }
        );
        assert_eq!((rows[1].util_pct, rows[1].temp_c), (None, None));
    }

    #[test]
    fn conversation_folders_are_the_managers_and_the_configs_never_the_home_cache() {
        let home = tempfile::tempdir().unwrap();
        let theirs = home.path().join(".cache/basalt/abcd/conversations");
        std::fs::create_dir_all(&theirs).unwrap();
        let data = Path::new("/data");
        let cfg = r#"{"engine": {"conversation-cache-dir": "conv"}, // ours
            "models": [{"model": "m.basalt", "conversation-cache-dir": "/abs/c"}]}"#;
        let dirs = conversation_dirs(cfg, Path::new("/cfg"), data);
        assert_eq!(dirs, [data.join("cache/conversations"), PathBuf::from("/cfg/conv"), PathBuf::from("/abs/c")]);
        assert!(!dirs.iter().any(|d| d.starts_with(home.path())));
        assert_eq!(conversation_dirs("{}", Path::new("/cfg"), data), [data.join("cache/conversations")]);
    }

    #[test]
    fn the_engine_gets_the_managers_folder_unless_the_config_names_one() {
        let data = Path::new("/data");
        assert_eq!(launch_conversation_dir(r#"{"models": []}"#, data), Some(data.join("cache/conversations")));
        assert_eq!(launch_conversation_dir(r#"{"engine": {"conversation-cache-dir": "mine"}}"#, data), None);
        assert_eq!(launch_conversation_dir(r#"{"models": [{"conversation-cache-dir": "x"}]}"#, data), None);
    }

    #[test]
    fn clearing_empties_only_the_managers_folders() {
        let home = tempfile::tempdir().unwrap();
        let theirs = home.path().join(".cache/basalt/x/conversations");
        std::fs::create_dir_all(&theirs).unwrap();
        std::fs::write(theirs.join("keep.bin"), [0u8; 7]).unwrap();
        let data = home.path().join("data");
        let ours = managed_conversation_dir(&data);
        std::fs::create_dir_all(ours.join("gpu-0")).unwrap();
        std::fs::write(ours.join("a.bin"), [0u8; 10]).unwrap();
        std::fs::write(ours.join("gpu-0/b.bin"), [0u8; 5]).unwrap();
        let dirs = conversation_dirs("{}", &data, &data);
        assert_eq!(size_of(&dirs[0]), (15, 2));
        assert_eq!(empty(&dirs).unwrap(), (15, 2));
        assert_eq!(size_of(&ours), (0, 0));
        assert!(theirs.join("keep.bin").exists());
    }
}

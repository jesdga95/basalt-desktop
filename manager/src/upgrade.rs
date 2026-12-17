//! The staged Manager runs this transaction outside the service it replaces. It can finish even if SSH disconnects.
use crate::{api, autostart, server, settings::Paths};
use axum::{extract::State, http::StatusCode, Json};
use serde_json::{json, Value};
use std::{
    fs,
    path::Path,
    process::Command,
    sync::{atomic::Ordering, Arc},
    time::{Duration, Instant},
};

/// A writer excludes API mutations while deciding if the machine can be restarted. If the installer
/// disappears before stopping this process, the reservation expires by itself.
#[derive(Default)]
pub struct Maintenance {
    pub until: tokio::sync::RwLock<Option<Instant>>,
    pub installing: std::sync::atomic::AtomicUsize,
}

pub async fn reserve(State(app): State<Arc<api::App>>) -> Result<Json<Value>, api::ApiError> {
    let busy = || api::ApiError(StatusCode::CONFLICT, "Manager in use. Update deferred.".into());
    let mut slot = app.maintenance.until.try_write().map_err(|_| busy())?;
    let engine = app.sup.status();
    if slot.is_some_and(|t| t > Instant::now())
        || engine.pid.is_some()
        || !matches!(engine.state, server::State::Stopped | server::State::Failed)
        || app.switching.load(Ordering::SeqCst)
        || app.maintenance.installing.load(Ordering::SeqCst) != 0
        || app.setup.get()["state"] == "running"
        || !app.downloads.running().is_empty()
        || app.removal.started()
    {
        return Err(busy());
    }
    *slot = Some(Instant::now() + Duration::from_secs(60));
    Ok(Json(json!({"version": env!("CARGO_PKG_VERSION")})))
}

fn service(start: bool) -> Result<(), String> {
    let action = if start { "start" } else { "stop" };
    let ok = if cfg!(windows) {
        let verb = if start { "Start" } else { "Stop" };
        let script = format!("$ErrorActionPreference='Stop'; {verb}-ScheduledTask -TaskName 'Basalt Manager'");
        Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .status()
            .is_ok_and(|s| s.success())
    } else {
        autostart::systemctl(&[action, "basalt-manager.service"])
    };
    ok.then_some(()).ok_or_else(|| format!("Could not {action} the Manager service."))
}

struct Local {
    http: reqwest::Client,
    url: String,
}

impl Local {
    fn new(paths: &Paths) -> Result<Self, String> {
        let port = crate::load_settings(paths, None)?.port;
        let cert = fs::read(paths.cert()).map_err(|e| e.to_string())?;
        let http = reqwest::Client::builder()
            .tls_certs_only([reqwest::Certificate::from_der(&cert).map_err(|e| e.to_string())?])
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(3))
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Self { http, url: format!("https://localhost:{port}/m/v1") })
    }
    async fn call(&self, paths: &Paths, route: &str, post: bool) -> Result<Value, String> {
        let owner = fs::read_to_string(paths.owner_token()).map_err(|e| e.to_string())?;
        let url = format!("{}/{}", self.url, route);
        let request = if post { self.http.post(url) } else { self.http.get(url) };
        request
            .bearer_auth(owner.trim())
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|e| e.to_string())?
            .json()
            .await
            .map_err(|e| e.to_string())
    }
    async fn start(&self, paths: &Paths, expected: &str) -> Result<(), String> {
        service(true)?;
        let until = Instant::now() + Duration::from_secs(20);
        while Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(250)).await;
            if let Ok(reply) = self.call(paths, "hello", false).await {
                if reply["product"] == "basalt-manager"
                    && reply["protocol"] == api::PROTOCOL
                    && reply["version"] == expected
                    && self.call(paths, "server", false).await.is_ok()
                {
                    return Ok(());
                }
            }
        }
        Err(format!("Manager {expected} did not become healthy."))
    }
}

/// Keep the original executable available for rollback even during replacement.
fn replace(from: &Path, to: &Path) -> Result<(), String> {
    let mut temp = tempfile::NamedTempFile::new_in(to.parent().unwrap()).map_err(|e| e.to_string())?;
    let mut source = fs::File::open(from).map_err(|e| e.to_string())?;
    std::io::copy(&mut source, &mut temp).map_err(|e| e.to_string())?;
    temp.as_file()
        .set_permissions(source.metadata().map_err(|e| e.to_string())?.permissions())
        .map_err(|e| e.to_string())?;
    temp.as_file().sync_all().map_err(|e| e.to_string())?;
    temp.persist(to).map_err(|e| e.to_string())?;
    Ok(())
}

async fn replace_stopped(source: &Path, target: &Path) -> Result<(), String> {
    // Windows can take a moment to release the running image after Stop-ScheduledTask.
    let until = Instant::now() + Duration::from_secs(8);
    while let Err(reason) = replace(source, target) {
        if !cfg!(windows) || Instant::now() >= until {
            return Err(reason);
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    Ok(())
}

pub async fn run(paths: Paths, from: String) -> Result<(), String> {
    let version = env!("CARGO_PKG_VERSION");
    let parse = |v: &str| semver::Version::parse(v).map_err(|e| e.to_string());
    if parse(&from)? >= parse(version)? {
        return Err("Refusing to downgrade the Manager.".into());
    }
    let target = match autostart::find(&paths.root) {
        Some(autostart::Autostart::Task) => paths.root.join("basalt-manager.exe"),
        Some(autostart::Autostart::Unit(_)) => paths.root.join("bin/basalt-manager"),
        None => return Err("The Manager is not installed as a Basalt service.".into()),
    };
    let lock = fs::File::create(paths.root.join("upgrade.lock")).map_err(|e| e.to_string())?;
    lock.try_lock().map_err(|_| "Another Manager upgrade is running.".to_string())?;
    let candidate = std::env::current_exe().map_err(|e| e.to_string())?;
    let backup = target.with_extension("previous");
    let local = Local::new(&paths)?;
    let hello = local.call(&paths, "hello", false).await?;
    if hello["version"] != from || hello["protocol"] != api::PROTOCOL || hello["product"] != "basalt-manager" {
        return Err("The running Manager has changed.".into());
    }
    replace(&target, &backup)?;
    if local.call(&paths, "upgrade/reserve", true).await?["version"] != from {
        return Err("The running Manager has changed.".into());
    }
    service(false)?;
    let attempt = async {
        replace_stopped(&candidate, &target).await?;
        local.start(&paths, version).await
    }
    .await;
    if let Err(e) = attempt {
        let _ = service(false);
        replace_stopped(&backup, &target).await?;
        local.start(&paths, &from).await?;
        return Err(format!("{e} Restored Manager {from}."));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replacement_keeps_a_runnable_backup() {
        let d = tempfile::tempdir().unwrap();
        let old = d.path().join("installed");
        let saved = d.path().join("previous");
        let new = d.path().join("staged");
        fs::write(&old, b"old").unwrap();
        fs::write(&new, b"new").unwrap();
        replace(&old, &saved).unwrap();
        replace(&new, &old).unwrap();
        assert_eq!(fs::read(&old).unwrap(), b"new");
        replace(&saved, &old).unwrap();
        assert_eq!(fs::read(&old).unwrap(), b"old");
    }

    #[tokio::test]
    async fn only_owner_can_reserve_and_reservation_prevents_new_work() {
        let d = tempfile::tempdir().unwrap();
        let (url, owner, device) = api::tests::serve_for_test(d.path()).await;
        let client = basalt_common::fetch::client();
        let post = |path: &str, token: &str| client.post(format!("{url}/m/v1/{path}")).bearer_auth(token).send();
        let route = "upgrade/reserve";
        assert_eq!(post(route, &device).await.unwrap().status(), 401);
        assert_eq!(post(route, &owner).await.unwrap().status(), 200);
        assert_eq!(post(route, &owner).await.unwrap().status(), 409);
        assert_eq!(post("server/start", &device).await.unwrap().status(), 409);
    }
}

#![cfg(unix)]
//! Manager updates over SSH against a fake Manager behind fixture `ssh` and `scp` commands. The fake answers `hello`
//! as an old build until the fixture upgrade marks it replaced, and logs every request it gets.
mod support;
use basalt_desktop::{
    host::Session,
    state::{Page, State, text},
};
use serde_json::{Value as V, json};
use std::{
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    time::{Duration, Instant},
};
use support::Memory;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const VERSION: &str = env!("CARGO_PKG_VERSION");

const SSH: &str = r#"#!/bin/sh
case "$*" in
*" -N "*) BASALT_TEST_FORWARD="$*" exec "$SELF" --exact manager_update_tunnel --ignored --quiet;;
*systemd-run*)
    echo upgrade >> "$FIXTURE/requests"
    sleep 1
    if [ -n "$BASALT_TEST_FAIL" ]; then
        echo 'basalt-manager: error: Manager 9.9.9 did not become healthy. Restored Manager 0.0.1.' >&2
        exit 1
    fi
    touch "$FIXTURE/upgraded";;
*uname*) echo 'Linux x86_64';;
*"--version"*) echo 'basalt-manager 0.0.1';;
*pwd*) echo '/fixture/bin';;
*"pair --direct"*)
    printf '{"name":"fixture","port":%s,"token":"fixture-secret","fingerprint":"%s"}\n' \
        "$(cat "$FIXTURE/port")" "$(cat "$FIXTURE/fingerprint")";;
*ActiveState*) echo probe >> "$FIXTURE/requests"; echo stopped;;
*"systemctl --user cat basalt-manager.service"*"systemctl --user start basalt-manager.service"*)
    echo start >> "$FIXTURE/requests"
    touch "$FIXTURE/restarted";;
*systemctl*|*loginctl*) exit 0;;
*) exit 9;;
esac
"#;
const SCP: &str = r#"#!/bin/sh
case "$4" in fixture:/fixture/bin/upgrade-*) ;; *) exit 10;; esac
/bin/cp "$3" "$FIXTURE/upload"
"#;

/// Run the app against the fake Manager in `mode`, returning the fixture folder with its request log.
fn run(mode: &str, protocol: u32, fail: bool) -> tempfile::TempDir {
    run_as(mode, protocol, "0.0.1", fail)
}

/// The same, with the fake Manager answering as `version` until it is replaced.
fn run_as(mode: &str, protocol: u32, version: &str, fail: bool) -> tempfile::TempDir {
    let fixture = tempfile::tempdir().unwrap();
    let dir = fixture.path();
    for (name, script) in [("ssh", SSH), ("scp", SCP)] {
        let file = dir.join(name);
        fs::write(&file, script).unwrap();
        fs::set_permissions(file, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let mut child = Command::new(std::env::current_exe().unwrap());
    child
        .env("PATH", format!("{}:/usr/bin:/bin", dir.display()))
        .env("FIXTURE", dir)
        .env("SELF", std::env::current_exe().unwrap())
        .env("BASALT_TEST_MODE", mode)
        .env("BASALT_TEST_PROTOCOL", protocol.to_string())
        .env("BASALT_TEST_VERSION", version)
        .args(["--exact", "manager_update_child", "--ignored", "--nocapture"]);
    if fail {
        child.env("BASALT_TEST_FAIL", "1");
    }
    assert!(child.status().unwrap().success(), "{mode}");
    fixture
}

fn requests(dir: &Path) -> Vec<String> {
    fs::read_to_string(dir.join("requests")).unwrap_or_default().lines().map(str::to_owned).collect()
}

/// Only the routes every protocol keeps may reach a Manager before its update.
fn stable(line: &str) -> bool {
    matches!(line, "GET /m/v1/hello" | "GET /m/v1/server")
}

#[test]
fn a_clean_stop_waits_for_the_user_to_select_the_server_again() {
    let dir = run_as("inactive", basalt_common::MANAGER_PROTOCOL, VERSION, false);
    let log = requests(dir.path());
    assert_eq!(log.iter().filter(|l| *l == "probe").count(), 1, "{log:?}");
    assert_eq!(log.iter().filter(|l| *l == "start").count(), 1, "{log:?}");
}

#[test]
fn an_older_protocol_gets_no_request_until_its_update_finished() {
    let old = basalt_common::MANAGER_PROTOCOL - 1;
    let dir = run("first", old, false);
    let log = requests(dir.path());
    let upgrade = log.iter().position(|l| l == "upgrade").expect("one upgrade");
    assert_eq!(log.iter().filter(|l| *l == "upgrade").count(), 1, "{log:?}");
    assert!(log[..upgrade].iter().all(|l| stable(l)), "{log:?}");
    assert!(log[upgrade..].iter().any(|l| l == "GET /m/v1/state"), "{log:?}");
}

#[test]
fn an_older_protocol_whose_update_failed_stays_blocked_and_is_tried_once() {
    let old = basalt_common::MANAGER_PROTOCOL - 1;
    let dir = run("first-failed", old, true);
    let log = requests(dir.path());
    assert_eq!(log.iter().filter(|l| *l == "upgrade").count(), 1, "{log:?}");
    assert!(log.iter().all(|l| stable(l) || l == "upgrade"), "{log:?}");
}

#[test]
fn a_failed_status_read_is_not_retried_by_startup_or_the_stream() {
    let dir = run("status-failed", basalt_common::MANAGER_PROTOCOL - 1, false);
    let log = requests(dir.path());
    assert_eq!(log.iter().filter(|l| *l == "GET /m/v1/server").count(), 1, "{log:?}");
    assert!(log.iter().all(|l| stable(l)), "{log:?}");
}

#[test]
fn startup_resumes_after_a_confirmed_stop_and_upgrade() {
    let dir = run("stop", basalt_common::MANAGER_PROTOCOL - 1, false);
    let log = requests(dir.path());
    let stop = log.iter().position(|l| l == "POST /m/v1/server/stop").unwrap();
    let upgrade = log.iter().position(|l| l == "upgrade").unwrap();
    assert!(stop < upgrade && log[..stop].iter().all(|l| stable(l)), "{log:?}");
    assert!(log[stop + 1..upgrade].iter().all(|l| stable(l)), "{log:?}");
    assert_eq!(log.iter().filter(|l| *l == "POST /m/v1/server/stop").count(), 1);
    for path in ["engine", "server", "config", "setup", "stream"] {
        assert!(log[upgrade..].contains(&format!("GET /m/v1/{path}")), "{log:?}");
    }
}

#[test]
fn the_same_protocol_updates_beside_the_connection() {
    let dir = run("beside", basalt_common::MANAGER_PROTOCOL, false);
    let log = requests(dir.path());
    let upgrade = log.iter().position(|l| l == "upgrade").expect("one upgrade");
    assert!(log[..upgrade].iter().any(|l| l == "GET /m/v1/state"), "{log:?}");
}

#[test]
fn a_dev_build_0_1_0_manager_is_replaced_over_ssh_whatever_its_protocol() {
    for (mode, protocol) in
        [("beside", basalt_common::MANAGER_PROTOCOL), ("first", basalt_common::MANAGER_PROTOCOL - 1)]
    {
        let dir = run_as(mode, protocol, "0.1.0", false);
        let log = requests(dir.path());
        assert_eq!(log.iter().filter(|l| *l == "upgrade").count(), 1, "{mode}: {log:?}");
    }
}

#[test]
fn a_manager_that_cannot_read_its_config_is_opened_once_and_keeps_its_page() {
    let dir = run_as("bad-config", basalt_common::MANAGER_PROTOCOL, VERSION, false);
    let log = requests(dir.path());
    for path in ["config", "stream"] {
        assert_eq!(log.iter().filter(|l| **l == format!("GET /m/v1/{path}")).count(), 1, "{log:?}");
    }
}

#[test]
fn a_failed_update_keeps_the_working_manager_and_is_tried_once() {
    let dir = run("beside-failed", basalt_common::MANAGER_PROTOCOL, true);
    let log = requests(dir.path());
    assert_eq!(log.iter().filter(|l| *l == "upgrade").count(), 1, "{log:?}");
    assert!(log.iter().filter(|l| *l == "GET /m/v1/state").count() >= 4, "{log:?}");
}

/// What the fixture `ssh -N -L` does: forward the local port to the fake Manager.
#[tokio::test]
#[ignore = "Runs as the fixture SSH tunnel only"]
async fn manager_update_tunnel() {
    let Ok(args) = std::env::var("BASALT_TEST_FORWARD") else { return };
    let spec = args.split_whitespace().skip_while(|a| *a != "-L").nth(1).unwrap().to_owned();
    let parts: Vec<&str> = spec.split(':').collect();
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", parts[1].parse::<u16>().unwrap())).await.unwrap();
    let to = format!("127.0.0.1:{}", parts[3]);
    loop {
        let (mut a, _) = listener.accept().await.unwrap();
        let dir = PathBuf::from(std::env::var_os("FIXTURE").unwrap());
        if dir.join("inactive").exists() && !dir.join("restarted").exists() {
            continue;
        }
        let to = to.clone();
        tokio::spawn(async move {
            if let Ok(mut b) = tokio::net::TcpStream::connect(to).await {
                let _ = tokio::io::copy_bidirectional(&mut a, &mut b).await;
            }
        });
    }
}

/// A Manager that answers as `protocol` and `version` until the fixture upgrade ran, then as this build.
async fn fake_manager(dir: PathBuf, protocol: u64, version: String) -> (u16, String) {
    let rcgen::CertifiedKey { cert, signing_key } =
        rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
    let der = cert.der().clone();
    let fingerprint = hex::encode(<sha2::Sha256 as sha2::Digest>::digest(der.as_ref()));
    let key = rustls::pki_types::PrivateKeyDer::Pkcs8(signing_key.serialize_der().into());
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![der], key)
        .unwrap();
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let (sock, _) = listener.accept().await.unwrap();
            let (acceptor, dir, version) = (acceptor.clone(), dir.clone(), version.clone());
            tokio::spawn(async move {
                let Ok(mut tls) = acceptor.accept(sock).await else { return };
                let mut head = Vec::new();
                let mut byte = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") {
                    if tls.read(&mut byte).await.unwrap_or(0) == 0 {
                        return;
                    }
                    head.push(byte[0]);
                }
                let head = String::from_utf8_lossy(&head).into_owned();
                let mut words = head.split_whitespace();
                let line = format!("{} {}", words.next().unwrap_or(""), words.next().unwrap_or(""));
                let body = answer(&dir, &line, protocol, &version);
                if line == "GET /m/v1/stream" {
                    if dir.join("bad-config").exists() {
                        // the stream opens after the page has shown the error
                        tokio::time::sleep(Duration::from_millis(500)).await;
                    }
                    let key = head
                        .lines()
                        .find_map(|l| l.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case("Sec-WebSocket-Key")))
                        .unwrap()
                        .1
                        .trim();
                    let accept = tokio_tungstenite::tungstenite::handshake::derive_accept_key(key.as_bytes());
                    let reply = format!(
                        "HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
                    );
                    tls.write_all(reply.as_bytes()).await.unwrap();
                    if std::env::var("BASALT_TEST_MODE").as_deref() == Ok("inactive") {
                        fs::write(dir.join("inactive"), "").unwrap();
                        return;
                    }
                    let _ = tls.read(&mut byte).await;
                    return;
                }
                let status = if line == "GET /m/v1/server" && dir.join("status-failed").exists()
                    || line == "GET /m/v1/config" && dir.join("bad-config").exists()
                {
                    "500 Error"
                } else {
                    "200 OK"
                };
                let reply =
                    format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()) + &body;
                let _ = tls.write_all(reply.as_bytes()).await;
                let _ = tls.shutdown().await;
            });
        }
    });
    (port, fingerprint)
}

/// Log one request and answer it as the fake Manager.
fn answer(dir: &Path, line: &str, protocol: u64, old: &str) -> String {
    let upgraded = dir.join("upgraded").exists();
    let mut log = fs::OpenOptions::new().create(true).append(true).open(dir.join("requests")).unwrap();
    log.write_all(format!("{line}\n").as_bytes()).unwrap();
    match line {
        "GET /m/v1/hello" => {
            let ours = u64::from(basalt_common::MANAGER_PROTOCOL);
            let (protocol, version) = if upgraded { (ours, VERSION) } else { (protocol, old) };
            json!({"product":"basalt-manager","protocol":protocol,"version":version,"os":"linux","arch":"x64"})
        }
        "GET /m/v1/server" if dir.join("running").exists() => json!({"state":"running","pid":42}),
        "GET /m/v1/server" => json!({"state":"stopped","pid":null}),
        "GET /m/v1/engine" => json!({"active":"1"}),
        // a config saved as UTF-16
        "GET /m/v1/config" if dir.join("bad-config").exists() => {
            json!({"error":"/fixture/basalt_config.json: stream did not contain valid UTF-8"})
        }
        "POST /m/v1/server/stop" => {
            fs::remove_file(dir.join("running")).unwrap();
            json!({"state":"stopped","pid":null})
        }
        _ => json!({"ok":true}),
    }
    .to_string()
}

struct App {
    session: Session,
    next: i64,
    updates: Vec<V>,
}
impl App {
    fn call(&mut self, channel: &str, args: V) -> V {
        self.next += 1;
        let id = self.next;
        self.session.requests.send_blocking(json!({"id":id,"channel":channel,"args":args})).unwrap();
        loop {
            let event = self.session.events.recv_blocking().unwrap();
            if event["event"] == "manager:update" {
                self.updates.push(event["data"].clone());
            }
            if event["id"] == id {
                return event["reply"].clone();
            }
        }
    }
    /// Read events until a `manager:update` in `state` arrived, or fail after `limit`.
    fn wait_update(&mut self, state: &str, limit: Duration) {
        let until = Instant::now() + limit;
        while !self.updates.iter().any(|u| u["state"] == state) {
            assert!(Instant::now() < until, "no {state} update: {:?}", self.updates);
            match self.session.events.try_recv() {
                Ok(event) if event["event"] == "manager:update" => self.updates.push(event["data"].clone()),
                Ok(_) => {}
                Err(_) => std::thread::sleep(Duration::from_millis(50)),
            }
        }
    }
    fn state(&mut self) -> V {
        self.call("manager:request", json!(["GET", "/m/v1/state"]))
    }
}

#[test]
#[ignore = "Runs in the isolated Manager update tests with fixture commands only"]
fn manager_update_child() {
    let Some(path) = std::env::var_os("FIXTURE") else { return };
    let dir = PathBuf::from(path);
    let mode = std::env::var("BASALT_TEST_MODE").unwrap();
    let protocol: u64 = std::env::var("BASALT_TEST_PROTOCOL").unwrap().parse().unwrap();
    let version = std::env::var("BASALT_TEST_VERSION").unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let (port, fingerprint) = rt.block_on(fake_manager(dir.clone(), protocol, version));
    fs::write(dir.join("port"), port.to_string()).unwrap();
    fs::write(dir.join("fingerprint"), &fingerprint).unwrap();
    let session = Session::start(dir.clone(), Box::<Memory>::default()).unwrap();
    let mut app = App { session, next: 0, updates: vec![] };
    let paired = app.call("pair:ssh", json!(["fixture", [], 1]));
    assert_eq!(paired["ok"], true, "{paired}");
    let id = paired["value"]["id"].clone();
    match mode.as_str() {
        "inactive" => {
            let mut state = State::default();
            state.machine = paired["value"].clone();
            state.page = Page::Chat;
            app.call("stream:subscribe", json!([]));
            let until = Instant::now() + Duration::from_secs(10);
            while !state.manager_stopped {
                assert!(Instant::now() < until, "{} {:?}", state.error, requests(&dir));
                while let Ok(event) = app.session.events.try_recv() {
                    state.receive(event);
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            assert!(state.error.contains("stopped"));
            assert!(text(&app.state()["error"]).contains("stopped"));
            assert!(!dir.join("restarted").exists());
            state.select(state.machine.clone());
            assert!(!state.manager_stopped);
            assert!(state.outbox.iter().any(|r| r["channel"] == "machines:select" && r["args"][0] == id));
            assert_eq!(app.call("machines:select", json!([id]))["ok"], true);
            assert_eq!(app.state()["ok"], true);
        }
        "status-failed" => {
            fs::write(dir.join("status-failed"), "").unwrap();
            app.call("stream:subscribe", json!([]));
            for _ in 0..3 {
                let r = app.call("manager:startup", json!(["/m/v1/engine"]));
                assert!(text(&r["error"]).contains("HTTP 500"), "{r}");
            }
            app.wait_update("failed", Duration::from_secs(5));
            std::thread::sleep(Duration::from_secs(1));
        }
        "bad-config" => {
            fs::write(dir.join("bad-config"), "").unwrap();
            let mut state = State::default();
            state.machines = json!([paired["value"], {"id":"other"}]);
            state.select(paired["value"].clone());
            let mut pages = vec![];
            let mut opened = 0;
            let until = Instant::now() + Duration::from_secs(4);
            while Instant::now() < until {
                for request in std::mem::take(&mut state.outbox) {
                    opened += usize::from(request["channel"] == "machines:select");
                    // The list of machines stays as set: the second one only has to exist.
                    if !text(&request["channel"]).starts_with("agent:") && request["channel"] != "machines:list" {
                        app.session.requests.send_blocking(request).unwrap();
                    }
                }
                while let Ok(event) = app.session.events.try_recv() {
                    state.receive(event);
                    if pages.last() != Some(&state.page) {
                        pages.push(state.page);
                    }
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(state.connected && state.error.contains("valid UTF-8"), "{}", state.error);
            assert_eq!(opened, 1, "{pages:?}");
            assert_eq!(pages.last(), Some(&Page::Checking));
            assert!(!pages.contains(&Page::Machines), "{pages:?}");
        }
        "stop" => {
            fs::write(dir.join("running"), "").unwrap();
            let mut state = State::default();
            state.select(paired["value"].clone());
            let until = Instant::now() + Duration::from_secs(20);
            let mut confirmed = false;
            while state.page != Page::Models || !state.connected {
                assert!(Instant::now() < until, "{:?} {} {:?}", state.page, state.error, requests(&dir));
                for request in std::mem::take(&mut state.outbox) {
                    if !text(&request["channel"]).starts_with("agent:") {
                        app.session.requests.send_blocking(request).unwrap();
                    }
                }
                while let Ok(event) = app.session.events.try_recv() {
                    state.receive(event);
                }
                if state.manager_updating() == Some("blocked") && !confirmed {
                    assert_eq!(state.page, Page::Checking);
                    state.ask_stop_for_update();
                    assert_eq!(state.modal.as_deref(), Some("update-stop"));
                    assert!(state.outbox.iter().all(|p| p["channel"] != "manager:stop-for-update"));
                    state.stop_for_update();
                    assert!(state.modal.is_none());
                    assert!(state.outbox.iter().any(|p| p["channel"] == "manager:stop-for-update"));
                    confirmed = true;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            assert!(confirmed && state.error.is_empty(), "{}", state.error);
        }
        "first" => {
            // Until the update finished, the old Manager gets nothing but the update's own routes.
            let r = app.state();
            assert_eq!(r["error"], "Updating the Manager.", "{r}");
            let until = Instant::now() + Duration::from_secs(30);
            while app.state()["ok"] != true {
                assert!(Instant::now() < until, "{:?}", app.updates);
                std::thread::sleep(Duration::from_millis(200));
            }
            app.wait_update("done", Duration::from_secs(10));
            assert!(app.updates.iter().any(|u| u["state"] == "updating"));
        }
        "first-failed" => {
            let r = app.state();
            assert_eq!(r["error"], "Updating the Manager.", "{r}");
            app.wait_update("failed", Duration::from_secs(30));
            for _ in 0..3 {
                // Reconnecting, as after a dropped stream or picking the machine again, does not try again.
                assert_eq!(app.call("machines:select", json!([id]))["ok"], true);
                let r = app.state();
                let error = text(&r["error"]);
                assert!(error.starts_with("Manager not updated. Manager 9.9.9 did not become healthy."), "{r}");
                assert!(error.ends_with("Add the machine again to retry."), "{r}");
                std::thread::sleep(Duration::from_millis(300));
            }
            // Nothing else was queued behind the refusal.
            std::thread::sleep(Duration::from_secs(2));
            assert_eq!(app.updates.iter().filter(|u| u["state"] == "updating").count(), 1, "{:?}", app.updates);
        }
        "beside" => {
            assert_eq!(app.state()["ok"], true);
            app.wait_update("done", Duration::from_secs(30));
        }
        "beside-failed" => {
            assert_eq!(app.state()["ok"], true);
            app.wait_update("failed", Duration::from_secs(30));
            for _ in 0..3 {
                assert_eq!(app.call("machines:select", json!([id]))["ok"], true);
                assert_eq!(app.state()["ok"], true);
                std::thread::sleep(Duration::from_millis(300));
            }
            std::thread::sleep(Duration::from_secs(2));
            assert_eq!(app.updates.iter().filter(|u| u["state"] == "updating").count(), 1, "{:?}", app.updates);
        }
        _ => unreachable!(),
    }
    drop(app);
    drop(rt);
}

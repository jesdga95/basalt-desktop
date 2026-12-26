//! Closing the last window drops the session, and its runtime ends, before the app's quit handler runs.
mod support;
use basalt_desktop::host::{Session, Vault};
use serde_json::json;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use support::Memory;

#[test]
fn quitting_after_the_window_closed_never_asks_the_manager_twice() {
    let dir = tempfile::tempdir().unwrap();
    // A paired local Manager this session never started: another instance's.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let asked = Arc::new(AtomicUsize::new(0));
    let counter = asked.clone();
    std::thread::spawn(move || {
        for _ in listener.incoming() {
            counter.fetch_add(1, Ordering::SeqCst);
        }
    });
    let machine =
        json!({"id":"m1","kind":"local","name":"here","host":"127.0.0.1","port":port,"fingerprint":"0".repeat(64)});
    std::fs::write(dir.path().join("paired-machines.json"), json!({"machines":[machine],"current":"m1"}).to_string())
        .unwrap();
    let vault = Memory::default();
    vault.put("m1", "token").unwrap();
    let session = Session::start(dir.path().into(), Box::new(vault)).unwrap();
    let quit = session.quit();
    drop(session);
    // The session stopped it while its runtime still ran; the handler afterwards
    // neither fails nor asks again. (The stub never completes a handshake, so
    // whether the first ask lands is not what this guards.)
    let after_close = asked.load(Ordering::SeqCst);
    quit.stop_local();
    quit.stop_local();
    assert_eq!(asked.load(Ordering::SeqCst), after_close);
}

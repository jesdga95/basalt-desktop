//! A failed service start must leave local pairing intact.
use std::net::TcpListener;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

#[tokio::test]
async fn occupied_port_does_not_initialize_a_new_data_folder() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("manager");
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    for action in ["check-port", "serve"] {
        let out = Command::new(env!("CARGO_BIN_EXE_basalt-manager"))
            .arg("--data-dir")
            .arg(&root)
            .arg("--port")
            .arg(socket.local_addr().unwrap().port().to_string())
            .arg(action)
            .output()
            .await
            .unwrap();
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("already in use"));
        assert!(!root.exists());
    }
}

#[tokio::test]
async fn second_manager_cannot_break_pairing() {
    let dir = tempfile::tempdir().unwrap();
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    std::fs::write(dir.path().join("manager.json"), format!(r#"{{"port":{port}}}"#)).unwrap();
    let manager = || {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_basalt-manager"));
        cmd.arg("--data-dir").arg(dir.path()).kill_on_drop(true);
        cmd
    };
    let mut first = manager().arg("serve").stderr(Stdio::piped()).spawn().unwrap();
    let mut log = BufReader::new(first.stderr.take().unwrap()).lines();
    tokio::time::timeout(Duration::from_secs(10), async {
        while !log.next_line().await.unwrap().unwrap().contains("listening on") {}
    })
    .await
    .unwrap();
    let token = || std::fs::read(dir.path().join("owner.token")).unwrap();
    let owner = token();
    for action in ["check-port", "serve"] {
        let out = manager().arg(action).output().await.unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(3), "{err}");
        assert!(err.contains("A Basalt Manager is already running here") && !err.contains("listening on"), "{err}");
        assert!(owner == token());
    }
    let pair = manager().args(["pair", "--direct"]).output().await.unwrap();
    assert!(pair.status.success(), "{}", String::from_utf8_lossy(&pair.stderr));
    first.kill().await.unwrap();
}

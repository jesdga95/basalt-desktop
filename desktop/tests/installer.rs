#![cfg(unix)]
mod support;
use basalt_desktop::{host::Session, state::text};
use serde_json::{Value as V, json};
use std::{fs, os::unix::fs::PermissionsExt, process::Command};
use support::Memory;

#[test]
fn isolated_ssh_install_uses_the_embedded_linux_manager() {
    let dir = tempfile::tempdir().unwrap();
    for (name, script) in [
        (
            "ssh",
            r#"#!/bin/sh
case "$*" in
*adsa*) echo probe >> "$FIXTURE/probes"; echo "ssh: Could not resolve hostname adsa: nodename nor servname provided, or not known" >&2; exit 255;;
*"--version"*) if [ -n "$BASALT_TEST_INSTALLED" ]; then echo 'basalt-manager 0.0.1'; fi;;
*uname*) echo 'Linux x86_64';;
*mkdir*) echo '/fixture/bin';;
*sha256sum*) if [ -x /usr/bin/sha256sum ]; then /usr/bin/sha256sum "$FIXTURE/upload"; else /usr/bin/shasum -a 256 "$FIXTURE/upload"; fi;;
*"pair --direct"*) echo "$*" >> "$FIXTURE/pairs"; echo '{"name":"fixture","port":7443,"token":"fixture-secret","fingerprint":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}';;
*check-port*) if [ -n "$BASALT_TEST_BUSY" ]; then echo BASALT_RUNNING_HERE; fi;;
*chmod*|*systemctl*|*loginctl*) exit 0;;
*) exit 9;;
esac
"#,
        ),
        (
            "scp",
            r#"#!/bin/sh
case "$4" in fixture:/fixture/bin/install-*.new) ;; *) exit 10;; esac
/bin/cp "$3" "$FIXTURE/upload"
if [ -n "$BASALT_TEST_BAD_UPLOAD" ]; then echo damaged >>"$FIXTURE/upload"; fi
"#,
        ),
    ] {
        let file = dir.path().join(name);
        fs::write(&file, script).unwrap();
        fs::set_permissions(file, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let mut run = Command::new(std::env::current_exe().unwrap());
    run.env("PATH", dir.path()).env("FIXTURE", dir.path()).args([
        "--exact",
        "installer_child",
        "--ignored",
        "--nocapture",
    ]);
    assert!(run.status().unwrap().success());
    let asset = basalt_desktop::bundle::find("manager", "linux-x64").unwrap();
    let expected = asset.extract(dir.path()).unwrap();
    assert_eq!(fs::read(expected).unwrap(), fs::read(dir.path().join("upload")).unwrap());
    let saved = fs::read_to_string(dir.path().join("paired-machines.json")).unwrap();
    assert!(!saved.contains("fixture-secret"));
    assert!(run.env("BASALT_TEST_DNS", "1").status().unwrap().success());
    assert_eq!(fs::read_to_string(dir.path().join("probes")).unwrap(), "probe\n");
    run.env_remove("BASALT_TEST_DNS");
    assert!(run.env("BASALT_TEST_BAD_UPLOAD", "1").status().unwrap().success());
    assert_eq!(saved, fs::read_to_string(dir.path().join("paired-machines.json")).unwrap());
    run.env_remove("BASALT_TEST_BAD_UPLOAD");
    // A Manager already runs here (the app's local one): nothing is installed, the upload itself pairs with it
    assert!(run.env("BASALT_TEST_BUSY", "1").status().unwrap().success());
    let pairs = fs::read_to_string(dir.path().join("pairs")).unwrap();
    let last = pairs.lines().last().unwrap();
    assert!(last.contains("/install-") && !last.contains("/basalt-manager pair"), "{pairs}");
    run.env_remove("BASALT_TEST_BUSY");
    // A complete install is kept: nothing is uploaded, the service is started and the machine pairs.
    fs::remove_file(dir.path().join("upload")).unwrap();
    assert!(run.env("BASALT_TEST_INSTALLED", "1").status().unwrap().success());
    assert!(!dir.path().join("upload").exists());
}

#[test]
#[ignore = "Runs in the isolated installer test with fixture commands only"]
fn installer_child() {
    let Some(path) = std::env::var_os("FIXTURE") else { return };
    assert_eq!(Some(&path), std::env::var_os("PATH").as_ref());
    let host = Session::start(path.into(), Box::<Memory>::default()).unwrap();
    let dns = std::env::var_os("BASALT_TEST_DNS").is_some();
    let target = if dns { "demo@adsa" } else { "fixture" };
    host.requests.send_blocking(json!({"id":1,"channel":"pair:ssh","args":[target,[],7]})).unwrap();
    let mut complete = vec![];
    let mut outputs: Vec<String> = vec![];
    loop {
        let event = host.events.recv_blocking().unwrap();
        assert!(!event.to_string().contains("fixture-secret"));
        if event["id"] == 1 {
            if dns {
                assert!(complete.is_empty());
                assert_eq!(event["reply"]["error"], "Couldn’t find “adsa”. Check the hostname or try its IP address.");
                return;
            }
            if std::env::var_os("BASALT_TEST_BUSY").is_some() {
                assert_eq!(event["reply"]["ok"], true, "{event}");
                assert_eq!(complete.len(), 9);
                assert!(outputs[4].contains("already running"), "{outputs:?}");
                assert!(outputs[5..8].iter().all(|o| o.contains("already running")), "{outputs:?}");
                return;
            }
            if std::env::var_os("BASALT_TEST_BAD_UPLOAD").is_some() {
                assert_eq!(event["reply"]["ok"], false);
                assert!(text(&event["reply"]["error"]).contains("checksum"));
                assert_eq!(complete.last().unwrap(), "Upload the Manager");
                return;
            }
            assert_eq!(event["reply"]["ok"], true, "{event}");
            assert_eq!(event["reply"]["value"]["kind"], "ssh");
            break;
        }
        assert_eq!(event["data"]["progressId"], 7);
        if event["data"]["done"] == true {
            complete.push(text(&event["data"]["step"]).to_owned());
            outputs.push(text(&event["data"]["output"]).to_owned());
        }
    }
    assert_eq!(complete.len(), 9);
    assert_eq!(complete[1], "Find the bundled Manager");
    assert_eq!(complete[4], "Check the upload");
    assert_eq!(complete[8], "Pair");
    let kept = std::env::var_os("BASALT_TEST_INSTALLED").is_some();
    assert_eq!(outputs[5] == "Already installed (0.0.1)", kept, "{outputs:?}");
    assert_eq!(outputs[4] == "checksum matches", !kept, "{outputs:?}");
    host.requests.send_blocking(json!({"id":2,"channel":"machines:current","args":[]})).unwrap();
    let reply: V = host.events.recv_blocking().unwrap();
    assert_eq!(reply["reply"]["value"]["host"], "fixture");
}

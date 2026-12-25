//! Starting Basalt while it is open brings the open window forward and ends the new process before it opens one.
use basalt_desktop::host::{Claim, claim};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[test]
fn a_second_basalt_asks_the_open_one_for_its_window_and_exits() {
    let profile = tempfile::tempdir().unwrap();
    let Claim::Mine { guard: _open, raises } = claim(profile.path()) else { panic!("the folder was not free") };
    let (asked, was_asked) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        while let Ok(raise) = raises.recv_blocking() {
            asked.send(()).unwrap();
            raise.done();
        }
    });
    let mut second = Command::new(env!("CARGO_BIN_EXE_basalt-desktop"))
        .env("BASALT_NATIVE_PROFILE", profile.path())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let started = Instant::now();
    let status = loop {
        if let Some(status) = second.try_wait().unwrap() {
            break status;
        }
        if started.elapsed() > Duration::from_secs(20) {
            second.kill().unwrap();
            panic!("the second Basalt did not end");
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(status.success());
    assert!(was_asked.try_recv().is_ok(), "the open window was never asked");
}

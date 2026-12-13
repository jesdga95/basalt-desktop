//! Commands in a folder, after approval: the user's shell, a time limit, and the output kept to a size the model reads.
use std::path::Path;
use std::time::{Duration, Instant};

use serde::Serialize;

const OUTPUT_MAX: usize = 32 << 10;
pub const TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Serialize, Debug)]
pub struct Ran {
    pub command: String,
    /// The exit code; None when the command was stopped at the time limit or by a signal.
    pub exit: Option<i32>,
    pub output: String,
    pub seconds: f64,
    pub timed_out: bool,
}

/// The head and tail of `s` when it is longer than `max` bytes, with a line saying how much was left out.
pub fn clip(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut head = max / 4;
    while !s.is_char_boundary(head) {
        head -= 1;
    }
    let mut tail = s.len() - (max - head);
    while !s.is_char_boundary(tail) {
        tail += 1;
    }
    format!("{}\n[... {} bytes left out ...]\n{}", &s[..head], tail - head, &s[tail..])
}

/// Run `command` in `dir` with the user's shell. Output, stdout and stderr as they come, goes to `out` piece by piece
/// while the command runs, so a screen can follow it; the result keeps it whole (clipped).
pub async fn run(dir: &Path, command: &str, timeout: Duration, out: &(dyn Fn(&str) + Sync)) -> Result<Ran, String> {
    use std::process::Stdio;
    use tokio::io::AsyncReadExt;
    let mut cmd = if cfg!(windows) {
        let mut c = tokio::process::Command::new("cmd");
        c.args(["/C", command]);
        c
    } else {
        let mut c = tokio::process::Command::new("sh");
        c.args(["-c", command]);
        c
    };
    cmd.current_dir(dir).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    let start = Instant::now();
    let mut child = cmd.spawn().map_err(|e| format!("{command}: {e}"))?;
    let (mut so, mut se) = (child.stdout.take().expect("piped"), child.stderr.take().expect("piped"));
    let mut text = String::new();
    let (mut a, mut b) = ([0u8; 8192], [0u8; 8192]);
    let (mut so_open, mut se_open) = (true, true);
    let deadline = tokio::time::sleep(timeout);
    tokio::pin!(deadline);
    let mut timed_out = false;
    while so_open || se_open {
        let piece = tokio::select! {
            r = so.read(&mut a), if so_open => match r { Ok(0) | Err(_) => { so_open = false; continue } Ok(n) => String::from_utf8_lossy(&a[..n]).into_owned() },
            r = se.read(&mut b), if se_open => match r { Ok(0) | Err(_) => { se_open = false; continue } Ok(n) => String::from_utf8_lossy(&b[..n]).into_owned() },
            _ = &mut deadline => { timed_out = true; break }
        };
        out(&piece);
        text.push_str(&piece);
    }
    let exit = if timed_out {
        let _ = child.kill().await;
        text.push_str(&format!("\nstopped after {} s", timeout.as_secs()));
        None
    } else {
        tokio::select! {
            s = child.wait() => s.map_err(|e| format!("{command}: {e}"))?.code(),
            _ = &mut deadline => { let _ = child.kill().await; timed_out = true; None }
        }
    };
    Ok(Ran {
        command: command.to_string(),
        exit,
        output: clip(&text, OUTPUT_MAX),
        seconds: start.elapsed().as_secs_f64(),
        timed_out,
    })
}

/// A short line for a finished command: the test count when its output reports one ("12 passed"), else its exit.
pub fn summary(output: &str, exit: Option<i64>, timed_out: bool) -> String {
    let passed = last_count(output, "passed");
    let failed = last_count(output, "failed").filter(|n| *n > 0);
    match (passed, failed, exit) {
        (_, Some(f), _) => format!("{f} failed"),
        (Some(p), None, Some(0)) => format!("{p} passed"),
        (_, _, Some(c)) => format!("exit {c}"),
        _ if timed_out => "stopped at the time limit".into(),
        _ => "ended by a signal".into(),
    }
}

/// The number before the last `word` in `text` ("12 passed;" in cargo, "Tests: 3 passed" in jest, "5 passed" in pytest).
fn last_count(text: &str, word: &str) -> Option<u64> {
    let at = text.rmatch_indices(word).find_map(|(i, _)| {
        let before = text[..i].trim_end();
        let digits: String = before.chars().rev().take_while(char::is_ascii_digit).collect();
        (!digits.is_empty() && before.len() < i).then(|| digits.chars().rev().collect::<String>())
    })?;
    at.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_output_keeps_head_and_tail() {
        let s = "a".repeat(100) + &"b".repeat(100);
        let c = clip(&s, 40);
        assert!(c.starts_with("aaaaaaaaaa\n[... 160 bytes left out ...]\n"));
        assert!(c.ends_with(&"b".repeat(30)));
        assert_eq!(clip("short", 40), "short");
    }

    #[tokio::test]
    async fn runs_in_the_folder_with_a_time_limit() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("here.txt"), "x").unwrap();
        let list = if cfg!(windows) { "dir /b" } else { "ls" };
        let seen = std::sync::Mutex::new(String::new());
        let r = run(d.path(), list, TIMEOUT, &|p| seen.lock().unwrap().push_str(p)).await.unwrap();
        assert_eq!(r.exit, Some(0));
        assert!(r.output.contains("here.txt"));
        assert!(seen.lock().unwrap().contains("here.txt"));
        let slow = if cfg!(windows) { "ping -n 5 127.0.0.1" } else { "sleep 5" };
        let r = run(d.path(), slow, Duration::from_millis(200), &|_| {}).await.unwrap();
        assert!(r.timed_out && r.exit.is_none());
    }

    #[test]
    fn a_test_run_is_summed_up_by_its_counts() {
        assert_eq!(summary("test result: ok. 12 passed; 0 failed; finished", Some(0), false), "12 passed");
        assert_eq!(summary("Tests:       2 failed, 7 passed, 9 total", Some(1), false), "2 failed");
        assert_eq!(summary("all good", Some(0), false), "exit 0");
        assert_eq!(summary("nothing passed here", Some(3), false), "exit 3");
        assert_eq!(summary("", None, true), "stopped at the time limit");
    }
}

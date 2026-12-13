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

pub async fn run(dir: &Path, command: &str, timeout: Duration) -> Result<Ran, String> {
    let mut cmd = if cfg!(windows) {
        let mut c = tokio::process::Command::new("cmd");
        c.args(["/C", command]);
        c
    } else {
        let mut c = tokio::process::Command::new("sh");
        c.args(["-c", command]);
        c
    };
    cmd.current_dir(dir).stdin(std::process::Stdio::null()).kill_on_drop(true);
    let start = Instant::now();
    let child = cmd.output();
    let (exit, output, timed_out) = match tokio::time::timeout(timeout, child).await {
        Ok(r) => {
            let o = r.map_err(|e| format!("{command}: {e}"))?;
            let mut text = String::from_utf8_lossy(&o.stdout).into_owned();
            text.push_str(&String::from_utf8_lossy(&o.stderr));
            (o.status.code(), text, false)
        }
        Err(_) => (None, format!("stopped after {} s", timeout.as_secs()), true),
    };
    Ok(Ran {
        command: command.to_string(),
        exit,
        output: clip(&output, OUTPUT_MAX),
        seconds: start.elapsed().as_secs_f64(),
        timed_out,
    })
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
        let r = run(d.path(), list, TIMEOUT).await.unwrap();
        assert_eq!(r.exit, Some(0));
        assert!(r.output.contains("here.txt"));
        let slow = if cfg!(windows) { "ping -n 5 127.0.0.1" } else { "sleep 5" };
        let r = run(d.path(), slow, Duration::from_millis(200)).await.unwrap();
        assert!(r.timed_out && r.exit.is_none());
    }
}

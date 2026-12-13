//! The folder's git: branch and changes, a diff, a commit made with the user's own git identity, and a push with
//! the user's own keys.
use std::path::Path;
use std::time::Duration;

use serde::Serialize;

async fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    // the folder decides the repository, even when the Manager itself runs from inside a git hook
    let out = tokio::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .env_remove("GIT_DIR")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_WORK_TREE")
        // never wait on a password prompt: there is no one at a terminal to answer it
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|e| format!("git: {e} (is git installed?)"))?;
    if !out.status.success() {
        return Err(format!("git {}: {}", args[0], String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

#[derive(Serialize, Debug, PartialEq, Default)]
pub struct Status {
    pub branch: String,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    /// Whether the repository has a remote to push to.
    pub remote: bool,
    pub changes: Vec<Change>,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Change {
    pub path: String,
    /// Two letters as `git status --porcelain` gives them: index, then work tree ("??" untracked).
    pub code: String,
    pub added: Option<u32>,
    pub removed: Option<u32>,
}

/// `git status --porcelain=v1 -b` and `git diff --numstat HEAD` output, read together.
pub fn parse_status(porcelain: &str, numstat: &str) -> Status {
    let mut s = Status::default();
    for line in porcelain.lines() {
        if let Some(head) = line.strip_prefix("## ") {
            let (names, counts) = head.split_once(" [").map_or((head, ""), |(a, b)| (a, b.trim_end_matches(']')));
            let (branch, upstream) = names.split_once("...").map_or((names, None), |(a, b)| (a, Some(b.to_string())));
            s.branch = branch.trim_start_matches("No commits yet on ").to_string();
            s.upstream = upstream;
            for part in counts.split(", ") {
                if let Some(n) = part.strip_prefix("ahead ") {
                    s.ahead = n.parse().unwrap_or(0);
                } else if let Some(n) = part.strip_prefix("behind ") {
                    s.behind = n.parse().unwrap_or(0);
                }
            }
        } else if line.len() > 3 {
            let path = line[3..].rsplit(" -> ").next().unwrap_or("").trim_matches('"').to_string();
            s.changes.push(Change { path, code: line[..2].to_string(), added: None, removed: None });
        }
    }
    for line in numstat.lines() {
        let mut f = line.splitn(3, '\t');
        let (a, r, p) = (f.next(), f.next(), f.next());
        if let (Some(a), Some(r), Some(p)) = (a, r, p) {
            if let Some(c) = s.changes.iter_mut().find(|c| c.path == p) {
                c.added = a.parse().ok();
                c.removed = r.parse().ok();
            }
        }
    }
    s
}

pub async fn status(dir: &Path) -> Result<Status, String> {
    let porcelain = git(dir, &["status", "--porcelain=v1", "-b", "--untracked-files=all"]).await?;
    // a repository without commits has no HEAD to compare with
    let numstat = git(dir, &["diff", "--numstat", "HEAD"]).await.unwrap_or_default();
    let mut s = parse_status(&porcelain, &numstat);
    s.remote = !git(dir, &["remote"]).await?.trim().is_empty();
    Ok(s)
}

/// The change to one path (or everything) against HEAD; an untracked file shows whole.
pub async fn diff(dir: &Path, path: Option<&str>) -> Result<String, String> {
    let mut args = vec!["diff", "HEAD", "--"];
    if let Some(p) = path {
        args.push(p);
        let tracked = git(dir, &["ls-files", "--error-unmatch", "--", p]).await.is_ok();
        if !tracked {
            let text = std::fs::read_to_string(super::fs::resolve(dir, p)?).map_err(|e| format!("{p}: {e}"))?;
            let d = similar::TextDiff::from_lines("", &text);
            return Ok(d.unified_diff().header("/dev/null", &format!("b/{p}")).to_string());
        }
    }
    git(dir, &args).await
}

/// Stage everything (or `paths`) and commit with `message`; answers the new commit's short hash.
pub async fn commit(dir: &Path, message: &str, paths: &[String]) -> Result<String, String> {
    if message.trim().is_empty() {
        return Err("write a commit message".into());
    }
    if paths.is_empty() {
        git(dir, &["add", "-A"]).await?;
    } else {
        let mut args = vec!["add", "--"];
        args.extend(paths.iter().map(String::as_str));
        git(dir, &args).await?;
    }
    git(dir, &["commit", "-m", message]).await?;
    Ok(git(dir, &["rev-parse", "--short", "HEAD"]).await?.trim().to_string())
}

const PUSH_TIMEOUT: Duration = Duration::from_secs(120);

/// Push the current branch to its upstream (or set `origin` as the upstream when there is none); answers git's report.
pub async fn push(dir: &Path) -> Result<String, String> {
    let s = status(dir).await?;
    let args: Vec<&str> = if s.upstream.is_some() {
        vec!["push", "--porcelain"]
    } else {
        vec!["push", "--porcelain", "-u", "origin", &s.branch]
    };
    match tokio::time::timeout(PUSH_TIMEOUT, git(dir, &args)).await {
        Ok(r) => r.map(|out| out.trim().to_string()),
        Err(_) => Err(format!("git push gave no answer in {} s", PUSH_TIMEOUT.as_secs())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_branch_counts_and_changes() {
        let s = parse_status(
            "## main...origin/main [ahead 3, behind 1]\n M src/charts/bench.ts\n?? notes.md\nR  old.ts -> new.ts\n",
            "3\t1\tsrc/charts/bench.ts\n",
        );
        assert_eq!((s.branch.as_str(), s.upstream.as_deref(), s.ahead, s.behind), ("main", Some("origin/main"), 3, 1));
        assert_eq!(s.changes.len(), 3);
        assert_eq!((s.changes[0].code.as_str(), s.changes[0].added, s.changes[0].removed), (" M", Some(3), Some(1)));
        assert_eq!((s.changes[1].path.as_str(), s.changes[1].code.as_str()), ("notes.md", "??"));
        assert_eq!(s.changes[2].path, "new.ts");
        assert_eq!(parse_status("## No commits yet on main\n", "").branch, "main");
    }

    #[tokio::test]
    async fn status_diff_and_commit_in_a_real_repository() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        git(p, &["init", "-q", "-b", "main"]).await.unwrap();
        git(p, &["config", "user.name", "Test"]).await.unwrap();
        git(p, &["config", "user.email", "test@example.com"]).await.unwrap();
        std::fs::write(p.join("a.txt"), "one\n").unwrap();
        let hash = commit(p, "first", &[]).await.unwrap();
        assert!(!hash.is_empty());
        std::fs::write(p.join("a.txt"), "one\ntwo\n").unwrap();
        std::fs::write(p.join("b.txt"), "new\n").unwrap();
        let s = status(p).await.unwrap();
        assert_eq!((s.branch.as_str(), s.remote), ("main", false));
        assert_eq!(s.changes.iter().map(|c| c.code.as_str()).collect::<Vec<_>>(), [" M", "??"]);
        assert!(diff(p, Some("a.txt")).await.unwrap().contains("+two"));
        assert!(diff(p, Some("b.txt")).await.unwrap().contains("+new"));
        assert!(commit(p, " ", &[]).await.is_err());
        commit(p, "second", &["a.txt".into()]).await.unwrap();
        assert_eq!(status(p).await.unwrap().changes.len(), 1);
    }

    #[tokio::test]
    async fn push_sets_the_upstream_once_then_pushes_to_it() {
        let d = tempfile::tempdir().unwrap();
        let (p, remote) = (d.path().join("work"), d.path().join("remote.git"));
        std::fs::create_dir(&p).unwrap();
        git(d.path(), &["init", "-q", "--bare", remote.to_str().unwrap()]).await.unwrap();
        git(&p, &["init", "-q", "-b", "main"]).await.unwrap();
        git(&p, &["config", "user.name", "Test"]).await.unwrap();
        git(&p, &["config", "user.email", "test@example.com"]).await.unwrap();
        git(&p, &["remote", "add", "origin", remote.to_str().unwrap()]).await.unwrap();
        std::fs::write(p.join("a.txt"), "one\n").unwrap();
        commit(&p, "first", &[]).await.unwrap();
        push(&p).await.unwrap();
        let s = status(&p).await.unwrap();
        assert_eq!((s.upstream.as_deref(), s.remote), (Some("origin/main"), true));
        std::fs::write(p.join("a.txt"), "two\n").unwrap();
        commit(&p, "second", &[]).await.unwrap();
        assert_eq!(status(&p).await.unwrap().ahead, 1);
        push(&p).await.unwrap();
        assert_eq!(status(&p).await.unwrap().ahead, 0);
    }
}

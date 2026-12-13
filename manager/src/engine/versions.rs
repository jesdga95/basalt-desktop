//! Which engine versions are kept and which one came before: `engines/active` names the current version,
//! `engines/previous` the one before it, and `engines/recent.json` every version, most recently installed or used
//! first. Pruning keeps the current version, the previous one, the running one and the next most recent up to the
//! Manager's `engine_keep`.
use std::path::Path;

use super::install;
use crate::settings::Paths;
use basalt_common::util::write_atomic;

fn read_tag(p: &Path) -> Option<String> {
    let t = std::fs::read_to_string(p).ok()?.trim().to_string();
    (!t.is_empty()).then_some(t)
}

pub fn recent(paths: &Paths) -> Vec<String> {
    std::fs::read(paths.recent_engines()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// Put `tag` first in the recent list.
pub fn touch(paths: &Paths, tag: &str) -> Result<(), String> {
    let mut r = recent(paths);
    r.retain(|t| t != tag);
    r.insert(0, tag.to_string());
    write_atomic(&paths.recent_engines(), serde_json::to_string(&r).unwrap().as_bytes())
}

/// The version that was active before the current one, while it is still installed.
pub fn previous(paths: &Paths) -> Option<String> {
    let t = read_tag(&paths.previous_engine())?;
    install::installed(paths).iter().any(|i| i.tag == t).then_some(t)
}

/// What `swap` replaced, so a failed switch can put it all back.
#[derive(Debug, Clone, PartialEq)]
pub struct Before {
    pub active: Option<String>,
    pub previous: Option<String>,
}

/// Make `tag` the active version; the old active one becomes the previous one. Each file is replaced atomically.
pub fn swap(paths: &Paths, tag: &str) -> Result<Before, String> {
    let before =
        Before { active: install::active(paths).map(|(t, _)| t), previous: read_tag(&paths.previous_engine()) };
    if before.active.as_deref() == Some(tag) {
        return Ok(before);
    }
    if let Some(a) = &before.active {
        write_atomic(&paths.previous_engine(), a.as_bytes())?;
    }
    install::activate(paths, tag)?;
    touch(paths, tag)?;
    Ok(before)
}

/// Undo a `swap`: the old active and previous versions come back as they were.
pub fn restore(paths: &Paths, b: &Before) -> Result<(), String> {
    match &b.active {
        Some(a) => install::activate(paths, a)?,
        None => {
            let _ = std::fs::remove_file(paths.active_engine());
        }
    }
    match &b.previous {
        Some(p) => write_atomic(&paths.previous_engine(), p.as_bytes()),
        None => {
            let _ = std::fs::remove_file(paths.previous_engine());
            Ok(())
        }
    }
}

/// The installed versions to delete: all but the active, the previous and the running one, and the `keep` most recent
/// others.
pub fn prune_plan(
    installed: &[String],
    recent: &[String],
    active: Option<&str>,
    previous: Option<&str>,
    running: Option<&str>,
    keep: usize,
) -> Vec<String> {
    let pinned = |t: &str| Some(t) == active || Some(t) == previous || Some(t) == running;
    // the recent list first; versions it does not know (put there by hand) come after it, newest tag first
    let order = recent.iter().filter(|t| installed.contains(t)).chain(installed.iter().filter(|t| !recent.contains(t)));
    let kept: Vec<&str> = order.filter(|t| Some(t.as_str()) != active).take(keep).map(String::as_str).collect();
    installed.iter().filter(|t| !pinned(t) && !kept.contains(&t.as_str())).cloned().collect()
}

/// Delete what `prune_plan` names, with each version's own config copy. Answers the deleted versions.
pub fn prune(paths: &Paths, keep: usize, running: Option<&str>) -> Vec<String> {
    let installed: Vec<String> = install::installed(paths).into_iter().map(|i| i.tag).collect();
    let active = install::active(paths).map(|(t, _)| t);
    let previous = previous(paths);
    let gone = prune_plan(&installed, &recent(paths), active.as_deref(), previous.as_deref(), running, keep);
    for t in &gone {
        let _ = std::fs::remove_dir_all(paths.engines().join(t));
        let _ = std::fs::remove_file(paths.version_config(t));
    }
    if !gone.is_empty() {
        let mut r = recent(paths);
        r.retain(|t| !gone.contains(t));
        let _ = write_atomic(&paths.recent_engines(), serde_json::to_string(&r).unwrap().as_bytes());
    }
    gone
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// An installed engine folder with a binary that is only a placeholder.
    pub fn fake_install(paths: &Paths, tag: &str) {
        let bin = super::super::source::engine_binary(&paths.engines().join(tag));
        std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
        std::fs::write(&bin, "#!/bin/sh\n").unwrap();
    }

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn prune_keeps_current_previous_running_and_the_most_recent() {
        let installed = s(&["v5", "v4", "v3", "v2", "v1"]);
        let recent = s(&["v5", "v4", "v3", "v2", "v1"]);
        assert_eq!(prune_plan(&installed, &recent, Some("v5"), Some("v4"), Some("v5"), 3), s(&["v1"]));
        assert_eq!(prune_plan(&installed, &recent, Some("v5"), Some("v4"), Some("v5"), 1), s(&["v3", "v2", "v1"]));
        // keep 0 still keeps the previous version and the one running
        assert_eq!(prune_plan(&installed, &recent, Some("v5"), Some("v1"), Some("v2"), 0), s(&["v4", "v3"]));
        // a version not in the recent list (put there by hand) counts as the least recent
        assert!(prune_plan(&s(&["v9", "v5"]), &s(&["v5"]), Some("v5"), None, None, 3).is_empty());
        assert_eq!(prune_plan(&s(&["v9", "v8", "v5"]), &s(&["v8", "v5"]), Some("v5"), None, None, 1), s(&["v9"]));
    }

    #[test]
    fn swap_and_restore_move_active_and_previous() {
        let d = tempfile::tempdir().unwrap();
        let paths = Paths::new(d.path().to_path_buf());
        for t in ["v1", "v2", "v3"] {
            fake_install(&paths, t);
        }
        assert_eq!(swap(&paths, "v1").unwrap(), Before { active: None, previous: None });
        swap(&paths, "v2").unwrap();
        assert_eq!(previous(&paths).as_deref(), Some("v1"));
        let b = swap(&paths, "v3").unwrap();
        assert_eq!((install::active(&paths).unwrap().0.as_str(), previous(&paths).as_deref()), ("v3", Some("v2")));
        assert_eq!(recent(&paths), s(&["v3", "v2", "v1"]));
        restore(&paths, &b).unwrap();
        assert_eq!((install::active(&paths).unwrap().0.as_str(), previous(&paths).as_deref()), ("v2", Some("v1")));
        assert!(swap(&paths, "v9").is_err());
        assert_eq!(install::active(&paths).unwrap().0, "v2");
    }

    #[test]
    fn prune_deletes_old_versions_and_their_config_copies() {
        let d = tempfile::tempdir().unwrap();
        let paths = Paths::new(d.path().to_path_buf());
        for t in ["v1", "v2", "v3", "v4"] {
            fake_install(&paths, t);
            swap(&paths, t).unwrap();
        }
        std::fs::write(paths.version_config("v1"), "{}").unwrap();
        assert_eq!(
            prune(&paths, 1, Some("v4")),
            s(&["v2", "v1"]).into_iter().filter(|t| t != "v3").collect::<Vec<_>>()
        );
        assert!(!paths.engines().join("v1").exists() && !paths.version_config("v1").exists());
        assert_eq!(recent(&paths), s(&["v4", "v3"]));
    }
}

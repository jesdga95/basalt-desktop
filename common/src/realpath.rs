//! `real_path`: `std::fs::canonicalize` that also works on Windows volumes which cannot answer for a final path.
use std::io;
use std::path::{Component, Path, PathBuf};

/// Windows errors `GetFinalPathNameByHandleW` (behind `canonicalize`) gives for volumes that cannot name a final
/// path, such as a WinFsp mount or a network drive, while ordinary file access on them works: 1005
/// ERROR_UNRECOGNIZED_VOLUME, 50 ERROR_NOT_SUPPORTED, 1 ERROR_INVALID_FUNCTION.
const VOLUME_ERRORS: [i32; 3] = [1005, 50, 1];

/// The canonical path of `path`, which must exist.
///
/// Where Windows cannot canonicalize a volume (see `VOLUME_ERRORS`) the answer is the absolute path with `.` and
/// `..` removed lexically. Lexical removal of `..` is only right when no component is a link, so every component
/// is checked with `symlink_metadata` and a link is refused: the result then names the same file a canonical path
/// would, and a containment check by `starts_with` on two such results stays sound. Any other error is returned
/// unchanged.
pub fn real_path(path: &Path) -> io::Result<PathBuf> {
    real_path_with(path, |p| std::fs::canonicalize(p), cfg!(windows))
}

/// `real_path` with the canonicalizer and the platform switch passed in, so the fallback is testable everywhere.
pub fn real_path_with(path: &Path, canon: impl Fn(&Path) -> io::Result<PathBuf>, windows: bool) -> io::Result<PathBuf> {
    match canon(path) {
        Err(e) if windows && e.raw_os_error().is_some_and(|c| VOLUME_ERRORS.contains(&c)) => lexical(path, e),
        other => other,
    }
}

fn lexical(path: &Path, cause: io::Error) -> io::Result<PathBuf> {
    let abs = std::path::absolute(path).map_err(|_| io::Error::new(cause.kind(), cause))?;
    let norm = normalize(&abs);
    // metadata works on these volumes; a missing path is reported as such
    std::fs::metadata(&norm)?;
    let mut walk = PathBuf::new();
    for c in norm.components() {
        walk.push(c);
        if matches!(c, Component::Prefix(_) | Component::RootDir) {
            continue;
        }
        if std::fs::symlink_metadata(&walk)?.file_type().is_symlink() {
            return Err(io::Error::other(format!("{} is a link, which this volume cannot resolve", walk.display())));
        }
    }
    Ok(norm)
}

/// `path` without `.` and `..` components; a `..` at the root stays at the root.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                }
            }
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unrecognized(_: &Path) -> io::Result<PathBuf> {
        Err(io::Error::from_raw_os_error(1005))
    }

    #[test]
    fn normalize_drops_dots_and_stops_at_the_root() {
        let p = Path::new("/a/./b/../c/../../d");
        assert_eq!(normalize(p), PathBuf::from("/d"));
        assert_eq!(normalize(Path::new("/../..")), PathBuf::from("/"));
        assert_eq!(normalize(Path::new("/a/b/")), PathBuf::from("/a/b"));
    }

    #[test]
    fn the_fallback_names_an_existing_path_without_dots() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("a/b")).unwrap();
        let odd = d.path().join("a/./b/../b");
        let got = real_path_with(&odd, unrecognized, true).unwrap();
        assert_eq!(got, d.path().join("a/b"));
    }

    #[test]
    fn the_fallback_reports_a_missing_path() {
        let d = tempfile::tempdir().unwrap();
        let e = real_path_with(&d.path().join("nope"), unrecognized, true).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn other_errors_and_other_platforms_pass_through() {
        let d = tempfile::tempdir().unwrap();
        let denied = |_: &Path| Err(io::Error::from(io::ErrorKind::PermissionDenied));
        assert_eq!(real_path_with(d.path(), denied, true).unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(real_path_with(d.path(), unrecognized, false).unwrap_err().raw_os_error(), Some(1005));
    }

    #[test]
    fn a_working_canonicalize_is_used_as_is() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(real_path(d.path()).unwrap(), std::fs::canonicalize(d.path()).unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn the_fallback_refuses_a_link_anywhere_on_the_path() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("real/sub")).unwrap();
        std::os::unix::fs::symlink(d.path().join("real"), d.path().join("link")).unwrap();
        let e = real_path_with(&d.path().join("link/sub"), unrecognized, true).unwrap_err();
        assert!(e.to_string().contains("is a link"), "{e}");
        assert!(real_path_with(&d.path().join("real/sub"), unrecognized, true).is_ok());
    }
}

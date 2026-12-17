//! `real_path`: `std::fs::canonicalize` that also works on Windows volumes which cannot answer for a final path, and
//! answers Windows paths in their ordinary form (`C:\x`, `\\server\share\x`) instead of the verbatim `\\?\` form.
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
///
/// On Windows the answer is `plain` (no `\\?\` prefix) whenever that names the same path.
pub fn real_path(path: &Path) -> io::Result<PathBuf> {
    real_path_with(path, |p| std::fs::canonicalize(p), cfg!(windows))
}

/// `real_path` with the canonicalizer and the platform switch passed in, so the fallback is testable everywhere.
pub fn real_path_with(path: &Path, canon: impl Fn(&Path) -> io::Result<PathBuf>, windows: bool) -> io::Result<PathBuf> {
    let real = match canon(path) {
        Err(e) if windows && e.raw_os_error().is_some_and(|c| VOLUME_ERRORS.contains(&c)) => lexical(path, e),
        other => other,
    }?;
    Ok(if windows { plain(real) } else { real })
}

/// Longest plain path that is safe for a folder: `MAX_PATH` less room for the 8.3 name and the terminating NUL
/// that Windows needs to create a directory. UTF-16 units, as Windows counts.
const PLAIN_MAX: usize = 248;

/// `p` without the verbatim prefix when the plain form means the same path: `\\?\C:\x` becomes `C:\x` and
/// `\\?\UNC\server\share\x` becomes `\\server\share\x`. Otherwise `p` is returned unchanged. Pure string
/// logic, so it behaves the same on every OS (a path without the prefix is never touched).
pub fn plain(p: PathBuf) -> PathBuf {
    match p.to_str().and_then(plain_str) {
        Some(s) => PathBuf::from(s),
        None => p,
    }
}

/// The plain form of a verbatim path string, or `None` when it is not verbatim or the plain form would not name
/// the same path. The same rules as the `dunce` crate: verbatim paths skip Win32 normalization, so the prefix stays
/// when a component has a trailing dot or space, is `.` or `..`, is empty, is a reserved device name (`CON`,
/// `NUL.txt`, `COM1`...), holds a character Win32 refuses (`<>:"|?*`, `/`, controls), or the path is too long
/// for the plain form (long paths may not be enabled). `dunce` itself only compiles its rules on Windows, so they
/// would be untestable on the Linux hook.
pub fn plain_str(s: &str) -> Option<String> {
    let (plain, rest) = if let Some(unc) = s.strip_prefix(r"\\?\UNC\") {
        (format!(r"\\{unc}"), unc)
    } else {
        let rest = s.strip_prefix(r"\\?\")?;
        let b = rest.as_bytes();
        // a drive letter and a backslash, nothing else (not a volume GUID or a device)
        if !(b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\') {
            return None;
        }
        (rest.to_string(), &rest[3..])
    };
    // `rest` is the part after the drive or `\\`: components are separated by `\`; one trailing `\` is the root
    let rest = rest.strip_suffix('\\').unwrap_or(rest);
    if !rest.is_empty() && !rest.split('\\').all(plain_component) {
        return None;
    }
    if plain.encode_utf16().count() > PLAIN_MAX {
        return None;
    }
    Some(plain)
}

fn plain_component(c: &str) -> bool {
    if c.is_empty() || c == "." || c == ".." || c.ends_with(['.', ' ']) {
        return false;
    }
    if c.chars().any(|ch| ch.is_control() || "<>:\"|?*/".contains(ch)) {
        return false;
    }
    // a device name is reserved with or without an extension: `NUL`, `nul.txt`, `COM1.x`
    let stem = c.split('.').next().unwrap_or(c).trim_end_matches(' ').to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit());
    !reserved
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
        let d = tempfile::tempdir_in(real_path(&std::env::temp_dir()).unwrap()).unwrap();
        std::fs::create_dir_all(d.path().join("a/b")).unwrap();
        let odd = d.path().join("a/./b/../b");
        let got = real_path_with(&odd, unrecognized, true).unwrap();
        assert_eq!(got, d.path().join("a/b"));
    }

    #[test]
    fn the_fallback_reports_a_missing_path() {
        let d = tempfile::tempdir_in(real_path(&std::env::temp_dir()).unwrap()).unwrap();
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
    fn verbatim_drive_and_unc_paths_become_plain() {
        let p = |s: &str| plain_str(s);
        assert_eq!(p(r"\\?\C:\Users\alex\Documents").as_deref(), Some(r"C:\Users\alex\Documents"));
        assert_eq!(p(r"\\?\C:\").as_deref(), Some(r"C:\"));
        assert_eq!(p(r"\\?\z:\a b\c").as_deref(), Some(r"z:\a b\c"));
        assert_eq!(p(r"\\?\UNC\server\share\x").as_deref(), Some(r"\\server\share\x"));
        assert_eq!(p(r"\\?\UNC\server\share").as_deref(), Some(r"\\server\share"));
        // not verbatim, or not a form with a plain twin
        assert_eq!(p(r"C:\Users"), None);
        assert_eq!(p("/home/user"), None);
        assert_eq!(p(r"\\?\Volume{1234}\x"), None);
        assert_eq!(p(r"\\?\C:"), None);
        assert_eq!(p(r"\\.\C:\x"), None);
    }

    #[test]
    fn verbatim_stays_where_the_plain_form_would_mean_another_path() {
        for s in [
            r"\\?\C:\a\b.",
            r"\\?\C:\a \b",
            r"\\?\C:\a\..\b",
            r"\\?\C:\a\.\b",
            r"\\?\C:\a\\b",
            r"\\?\C:\a\NUL",
            r"\\?\C:\a\con.txt",
            r"\\?\C:\a\Com1",
            r"\\?\C:\a\lpt9.x.y",
            r"\\?\C:\a\f:stream",
            r"\\?\C:\a\b?",
            r"\\?\C:\a/b",
            r"\\?\UNC\server\share\x.",
        ] {
            assert_eq!(plain_str(s), None, "{s}");
        }
        // lookalikes that are fine
        assert!(plain_str(r"\\?\C:\a\console").is_some());
        assert!(plain_str(r"\\?\C:\a\COM10").is_some());
        assert!(plain_str(r"\\?\C:\a\com").is_some());
        assert!(plain_str(r"\\?\C:\a\.git").is_some());
        let long = format!(r"\\?\C:\{}", ["abcdefghij"; 30].join(r"\"));
        assert_eq!(plain_str(&long), None);
        let ok = format!(r"\\?\C:\{}", ["abcdefghij"; 5].join(r"\"));
        assert!(plain_str(&ok).is_some());
    }

    #[test]
    fn real_path_answers_plain_on_windows_only() {
        let d = tempfile::tempdir().unwrap();
        let verbatim = |_: &Path| Ok(PathBuf::from(r"\\?\C:\Users\alex\Documents"));
        assert_eq!(real_path_with(d.path(), verbatim, true).unwrap(), PathBuf::from(r"C:\Users\alex\Documents"));
        assert_eq!(real_path_with(d.path(), verbatim, false).unwrap(), PathBuf::from(r"\\?\C:\Users\alex\Documents"));
        let odd = |_: &Path| Ok(PathBuf::from(r"\\?\C:\a\nul"));
        assert_eq!(real_path_with(d.path(), odd, true).unwrap(), PathBuf::from(r"\\?\C:\a\nul"));
    }

    #[test]
    fn a_working_canonicalize_is_used_as_is() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(real_path(d.path()).unwrap(), plain(std::fs::canonicalize(d.path()).unwrap()));
    }

    #[cfg(unix)]
    #[test]
    fn the_fallback_refuses_a_link_anywhere_on_the_path() {
        let d = tempfile::tempdir_in(real_path(&std::env::temp_dir()).unwrap()).unwrap();
        std::fs::create_dir_all(d.path().join("real/sub")).unwrap();
        std::os::unix::fs::symlink(d.path().join("real"), d.path().join("link")).unwrap();
        let e = real_path_with(&d.path().join("link/sub"), unrecognized, true).unwrap_err();
        assert!(e.to_string().contains("is a link"), "{e}");
        assert!(real_path_with(&d.path().join("real/sub"), unrecognized, true).is_ok());
    }
}

//! The Linux menu entry: `applications/com.basaltllm.desktop.desktop` and the app icon in
//! `icons/hicolor/<size>/apps/` under the user's data folder (`$XDG_DATA_HOME`, else `~/.local/share`), so Basalt
//! shows up in the app grid and search with its name and icon. The id matches the window's app id.
//!
//! The entry is Basalt's: it is written when missing, when the binary moved (its `Exec` differs) or when it came from
//! another version (its `X-Basalt-Version` differs or is missing), and left alone otherwise, so edits stay until one of
//! those changes. A user who wants an entry of their own copies it under another name. Icons are rewritten whenever
//! their bytes differ. Nothing goes outside the user's data folder, and Remove Basalt deletes the entry and the icons.
use anyhow::{Context, Result};
use std::{
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::OnceLock,
};

pub const ID: &str = "com.basaltllm.desktop";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const ICONS: [(u32, &[u8]); 4] = [
    (48, include_bytes!("../assets/app-icon/icons/48x48.png")),
    (128, include_bytes!("../assets/app-icon/icons/128x128.png")),
    (256, include_bytes!("../assets/app-icon/icons/256x256.png")),
    (512, include_bytes!("../assets/app-icon/icons/512x512.png")),
];

/// The data folder this run keeps the entry in, set when the startup check runs. Remove Basalt clears only that one.
static DATA: OnceLock<PathBuf> = OnceLock::new();

fn entry_path(data: &Path) -> PathBuf {
    data.join("applications").join(format!("{ID}.desktop"))
}
fn icon_path(data: &Path, size: u32) -> PathBuf {
    data.join(format!("icons/hicolor/{size}x{size}/apps/{ID}.png"))
}

/// A string value as the Desktop Entry spec escapes it.
fn value(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c => out.push(c),
        }
    }
    out
}

/// The program as one quoted `Exec` argument: `"`, `` ` ``, `$` and `\` take a backslash inside the quotes, `%` is
/// doubled, then the whole goes through the string escaping.
fn exec(program: &str) -> String {
    let mut quoted = String::from("\"");
    for c in program.chars() {
        match c {
            '"' | '`' | '$' | '\\' => {
                quoted.push('\\');
                quoted.push(c)
            }
            '%' => quoted.push_str("%%"),
            c => quoted.push(c),
        }
    }
    quoted.push('"');
    value(&quoted)
}

/// The entry for the program at `exe`, or None when its path is not UTF-8 (an entry is UTF-8 text).
pub fn entry(exe: &Path) -> Option<String> {
    let program = exe.to_str()?;
    Some(format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Version=1.0\n\
         Name=Basalt\n\
         Comment=Run and chat with local models\n\
         Exec={}\n\
         TryExec={}\n\
         Icon={ID}\n\
         StartupWMClass={ID}\n\
         Terminal=false\n\
         Categories=Development;Utility;\n\
         Keywords=LLM;AI;Chat;Agent;\n\
         X-Basalt-Version={VERSION}\n",
        exec(program),
        value(program),
    ))
}

/// The value of `key` in the `[Desktop Entry]` group.
fn key<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let mut group = false;
    for line in text.lines() {
        let line = line.trim_end();
        if line.starts_with('[') {
            group = line == "[Desktop Entry]";
        } else if group
            && let Some((k, v)) = line.split_once('=')
            && k.trim_end() == key
        {
            return Some(v.trim_start());
        }
    }
    None
}

/// Whether the entry on disk should be replaced by `fresh`: it runs another binary or came from another version.
pub fn stale(current: &str, fresh: &str) -> bool {
    ["Exec", "X-Basalt-Version"].iter().any(|k| key(current, k).is_none() || key(current, k) != key(fresh, k))
}

/// Replace `path` with `bytes` in one step, readable by everyone like the files a desktop install writes.
fn put(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path.parent().context("Invalid launcher path.")?;
    fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(bytes)?;
    tmp.as_file().set_permissions(fs::Permissions::from_mode(0o644))?;
    tmp.persist(path)?;
    Ok(())
}

/// What `install` changed.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Installed {
    pub entry: bool,
    pub icons: usize,
}

/// Write the entry for `exe` and the icons under `data` where they are missing or out of date.
pub fn install(data: &Path, exe: &Path) -> Result<Installed> {
    let fresh = entry(exe).context("The program path is not UTF-8.")?;
    let path = entry_path(data);
    let current = fs::read_to_string(&path).ok();
    let mut done = Installed::default();
    if current.is_none_or(|c| stale(&c, &fresh)) {
        put(&path, fresh.as_bytes())?;
        done.entry = true;
    }
    for (size, png) in ICONS {
        let path = icon_path(data, size);
        if fs::read(&path).ok().as_deref() != Some(png) {
            put(&path, png)?;
            done.icons += 1;
        }
    }
    Ok(done)
}

/// Delete the entry and the icons under `data`. Missing files are fine; the folders stay, other apps share them.
pub fn remove(data: &Path) -> Result<()> {
    let paths = std::iter::once(entry_path(data)).chain(ICONS.iter().map(|(size, _)| icon_path(data, *size)));
    for path in paths {
        match fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                return Err(e).with_context(|| format!("Could not delete {}.", path.display()));
            }
            _ => {}
        }
    }
    Ok(())
}

/// Refresh the user's hicolor icon cache, only where one already exists and the stock tool is there. Without a cache
/// file the desktop reads the folders directly, so none is created.
fn refresh_icon_cache(data: &Path) {
    let theme = data.join("icons/hicolor");
    if theme.join("icon-theme.cache").exists() {
        let _ = std::process::Command::new("gtk-update-icon-cache")
            .args(["-q", "-t", "-f"])
            .arg(&theme)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
}

/// At startup: check the entry and icons in the background. Skipped with `BASALT_NATIVE_PROFILE` set (tests, fixtures
/// and side-by-side builds use their own profile and leave the user's menu alone).
pub fn check_at_startup() {
    if std::env::var_os("BASALT_NATIVE_PROFILE").is_some() {
        return;
    }
    // The executable inside an AppImage is mounted at a different path on every launch.
    let (Some(data), Some(exe)) = (dirs::data_dir(), crate::host::Updates::executable().ok()) else {
        return;
    };
    let _ = DATA.set(data.clone());
    let _ = std::thread::Builder::new().name("launcher".into()).spawn(move || match install(&data, &exe) {
        Ok(done) => {
            if done.icons > 0 {
                refresh_icon_cache(&data);
            }
        }
        Err(e) => eprintln!("Menu entry: {e:#}"),
    });
}

/// Remove Basalt: delete the entry and icons this run checked at startup. A run that skipped the check (its own
/// profile) leaves them.
pub fn remove_at_uninstall() -> Result<()> {
    let Some(data) = DATA.get() else {
        return Ok(());
    };
    remove(data)?;
    refresh_icon_cache(data);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_quotes_the_path_by_the_spec() {
        let e = entry(Path::new("/home/me/Apps/Basalt/basalt-desktop")).unwrap();
        assert!(e.contains("\nExec=\"/home/me/Apps/Basalt/basalt-desktop\"\n"));
        assert!(e.contains("\nTryExec=/home/me/Apps/Basalt/basalt-desktop\n"));
        assert!(e.contains("\nIcon=com.basaltllm.desktop\nStartupWMClass=com.basaltllm.desktop\n"));
        assert!(e.contains(&format!("\nX-Basalt-Version={VERSION}\n")));
        // a space needs only the quotes; " ` $ take one backslash, \ two levels, % doubles, a newline is \n
        let odd = Path::new("/home/me/My \"Apps\"/$HOME`x`/50%/a\\b/new\nline/basalt");
        let e = entry(odd).unwrap();
        assert_eq!(key(&e, "Exec").unwrap(), r#""/home/me/My \\"Apps\\"/\\$HOME\\`x\\`/50%%/a\\\\b/new\nline/basalt""#);
        assert_eq!(key(&e, "TryExec").unwrap(), r#"/home/me/My "Apps"/$HOME`x`/50%/a\\b/new\nline/basalt"#);
    }

    #[test]
    fn non_utf8_paths_get_no_entry() {
        use std::os::unix::ffi::OsStrExt;
        assert!(entry(Path::new(std::ffi::OsStr::from_bytes(b"/tmp/\xff/basalt"))).is_none());
    }

    #[test]
    fn stale_when_moved_or_another_version_only() {
        let fresh = entry(Path::new("/opt/b/basalt-desktop")).unwrap();
        assert!(!stale(&fresh, &fresh));
        // edits to other keys stay
        let edited = fresh.replace("Name=Basalt", "Name=My Basalt").replace("Categories=Development;Utility;", "");
        assert!(!stale(&edited, &fresh));
        assert!(stale(&entry(Path::new("/home/me/basalt-desktop")).unwrap(), &fresh));
        assert!(stale(&fresh.replace(&format!("X-Basalt-Version={VERSION}"), "X-Basalt-Version=0.0.1"), &fresh));
        // an entry without the key (written by hand or by an older build)
        let old = "[Desktop Entry]\nType=Application\nName=Basalt\nExec=/opt/b/basalt-desktop\n";
        assert!(stale(old, &fresh));
        // keys outside [Desktop Entry] do not count
        let action = format!("[Desktop Action x]\nExec=other\n\n{fresh}");
        assert!(!stale(&action, &fresh));
    }

    #[test]
    fn install_writes_once_and_follows_a_move() {
        let t = tempfile::tempdir().unwrap();
        let data = t.path();
        let exe = Path::new("/opt/b/basalt-desktop");
        assert_eq!(install(data, exe).unwrap(), Installed { entry: true, icons: 4 });
        let path = data.join("applications/com.basaltllm.desktop.desktop");
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o644);
        for size in [48, 128, 256, 512] {
            let icon = data.join(format!("icons/hicolor/{size}x{size}/apps/com.basaltllm.desktop.png"));
            assert!(fs::read(icon).unwrap().starts_with(b"\x89PNG"));
        }
        assert_eq!(install(data, exe).unwrap(), Installed::default());
        // a hand edit that keeps Exec and the version stays
        let edited = fs::read_to_string(&path).unwrap().replace("Name=Basalt", "Name=Mine");
        fs::write(&path, &edited).unwrap();
        assert_eq!(install(data, exe).unwrap(), Installed::default());
        assert_eq!(fs::read_to_string(&path).unwrap(), edited);
        // the binary moved
        let moved = Path::new("/home/me/Applications/Basalt/basalt-desktop");
        assert_eq!(install(data, moved).unwrap(), Installed { entry: true, icons: 0 });
        assert_eq!(
            key(&fs::read_to_string(&path).unwrap(), "Exec"),
            Some("\"/home/me/Applications/Basalt/basalt-desktop\"")
        );
        // a damaged icon is rewritten
        fs::write(data.join("icons/hicolor/48x48/apps/com.basaltllm.desktop.png"), b"x").unwrap();
        assert_eq!(install(data, moved).unwrap(), Installed { entry: false, icons: 1 });
    }

    #[test]
    fn remove_takes_only_basalts_files() {
        let t = tempfile::tempdir().unwrap();
        let data = t.path();
        install(data, Path::new("/opt/b/basalt-desktop")).unwrap();
        let other = data.join("applications/org.example.App.desktop");
        let other_icon = data.join("icons/hicolor/48x48/apps/org.example.App.png");
        fs::write(&other, "[Desktop Entry]\n").unwrap();
        fs::write(&other_icon, b"png").unwrap();
        remove(data).unwrap();
        assert!(!data.join("applications/com.basaltllm.desktop.desktop").exists());
        for size in [48, 128, 256, 512] {
            assert!(!data.join(format!("icons/hicolor/{size}x{size}/apps/com.basaltllm.desktop.png")).exists());
        }
        assert!(other.exists() && other_icon.exists());
        // twice is fine
        remove(data).unwrap();
    }
}

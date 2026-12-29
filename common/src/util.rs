//! Small things both binaries need: files written whole or private, random tokens.
use std::io::Write;
use std::path::Path;

/// A running Basalt server. Validate at both sides of the Desktop to Agent boundary.
pub fn api_origin(address: &str) -> Result<reqwest::Url, String> {
    let address = address.trim();
    let raw = if address.contains("://") { address.to_owned() } else { format!("http://{address}") };
    let invalid = "Enter a host and port, for example 127.0.0.1:8080 or https://server.example.";
    let mut url = reqwest::Url::parse(&raw).map_err(|_| invalid)?;
    let host = url.host_str().ok_or(invalid)?;
    if raw.contains(['@', '\\'])
        || raw.chars().any(char::is_whitespace)
        || !matches!(url.path(), "/" | "/v1" | "/v1/")
        || url.query().is_some()
        || url.fragment().is_some()
        || url.port_or_known_default().is_none_or(|p| p == 0)
        || !matches!(url.scheme(), "http" | "https")
    {
        return Err(invalid.into());
    }
    if url.scheme() == "http" && !matches!(host, "localhost" | "127.0.0.1" | "[::1]") {
        return Err("Use HTTPS for a server on another computer.".into());
    }
    url.set_path("/");
    Ok(url)
}

#[test]
fn api_addresses_are_origins_without_credentials() {
    for (input, expected) in [
        ("127.0.0.1:8080", "http://127.0.0.1:8080/"),
        ("[::1]:5000/v1", "http://[::1]:5000/"),
        ("http://localhost:8000/v1/", "http://localhost:8000/"),
        ("https://example.org", "https://example.org/"),
    ] {
        assert_eq!(api_origin(input).unwrap().as_str(), expected);
    }
    for bad in [
        "",
        "http://192.168.1.2:8000",
        "localhost:0",
        "localhost:65536",
        "https://user:key@example.org",
        "https://example.org?key=abc",
        "https://example.org/#fragment",
        "https://example.org/m/v1",
        "ftp://localhost",
    ] {
        assert!(api_origin(bad).is_err(), "{bad}");
    }
}

/// Write a file through a temporary one, so a reader never sees half of it.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    when_held(|| write_once(path, bytes))
}

/// [`write_atomic`] with one try, for [`when_held`].
pub fn write_once(path: &Path, bytes: &[u8]) -> Result<(), Unwritten> {
    replace(path, bytes, |_| Ok(()))
}

/// Write a secret readable only by this user: mode 0600 on Unix, and on Windows an access list with this user alone.
/// The file is restricted while it is still empty.
pub fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    when_held(|| {
        replace(path, bytes, |tmp| {
            restrict(tmp).map_err(|e| format!("{}: could not restrict access: {e}", path.display()))
        })
    })
}

/// Read a secret of [`write_private`]. On Windows, a secret this user owns but may not read has an access list made for
/// another account: it gets this user's, so the certificate, the paired devices and the engine key are kept.
pub fn read_private(path: &Path) -> std::io::Result<Vec<u8>> {
    match std::fs::read(path) {
        // Only the file's owner may change its list, so another user's file stays unreadable.
        #[cfg(windows)]
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            restrict(path).map_err(|why| unrepaired(e, &why))?;
            std::fs::read(path)
        }
        read => read,
    }
}

/// The error for a secret whose access list could not be changed, `why` saying what stopped it. A file made while Basalt
/// ran as administrator belongs to the administrators, so only a start as administrator can give it back.
#[cfg(any(windows, test))]
fn unrepaired(read: std::io::Error, why: &std::io::Error) -> std::io::Error {
    if why.kind() != std::io::ErrorKind::PermissionDenied {
        return read;
    }
    std::io::Error::new(
        read.kind(),
        "Windows does not let you read this file. Start Basalt Desktop once as administrator to repair it.",
    )
}

/// [`read_private`] for a secret that is text.
pub fn read_private_text(path: &Path) -> std::io::Result<String> {
    String::from_utf8(read_private(path)?).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

/// Write `path` through a temporary file beside it, which `prepare` gets before the bytes go in.
fn replace(path: &Path, bytes: &[u8], prepare: impl FnOnce(&Path) -> Result<(), String>) -> Result<(), Unwritten> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let dir = path.parent().unwrap_or(Path::new("."));
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    prepare(tmp.path())?;
    tmp.write_all(bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    tmp.persist(path).map(|_| ()).map_err(|e| Unwritten {
        // access denied and sharing violation
        held: cfg!(windows) && matches!(e.error.raw_os_error(), Some(5 | 32)),
        error: format!("{}: {e}", path.display()),
    })
}

/// Why a file was not written. `held`: another program may have had it open.
#[derive(Debug)]
pub struct Unwritten {
    pub held: bool,
    pub error: String,
}

impl From<String> for Unwritten {
    fn from(error: String) -> Self {
        Unwritten { held: false, error }
    }
}

/// Windows does not replace a file that another program has open, as a virus scanner or a backup does for a moment
/// after each write. `write` is tried again then, for up to a second. It takes its locks itself, so nothing waits for
/// them between two tries.
pub fn when_held(mut write: impl FnMut() -> Result<(), Unwritten>) -> Result<(), String> {
    for pause in [5, 15, 40, 90, 150, 250, 450] {
        match write() {
            Err(e) if e.held => wait(std::time::Duration::from_millis(pause)),
            done => return done.map_err(|e| e.error),
        }
    }
    write().map_err(|e| e.error)
}

/// Sleep without keeping the runtime's other tasks, such as the replies of other chats, from running.
fn wait(time: std::time::Duration) {
    use tokio::runtime::{Handle, RuntimeFlavor::MultiThread};
    if Handle::try_current().is_ok_and(|h| h.runtime_flavor() == MultiThread) {
        tokio::task::block_in_place(|| std::thread::sleep(time));
    } else {
        std::thread::sleep(time);
    }
}

#[cfg(unix)]
fn restrict(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
}

#[cfg(windows)]
use crate::acl::restrict;

/// How the Manager's answer begins when GitHub takes no more requests from this network for a while. The app keeps its
/// own checks quiet then.
pub const GITHUB_LIMIT: &str = "GitHub is limiting requests from your network.";

/// 32 random bytes as hex.
pub fn random_token() -> String {
    let b: [u8; 32] = rand::random();
    hex_encode(&b)
}

fn hex_encode(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[test]
fn atomic_writes_preserve_existing_temporary_files() {
    let dir = tempfile::tempdir().unwrap();
    let sibling = dir.path().join("draft.tmp");
    std::fs::write(&sibling, "keep").unwrap();
    let file = dir.path().join("draft.md");
    write_atomic(&file, b"first").unwrap();
    write_atomic(&file, b"second").unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), b"second");
    assert_eq!(std::fs::read(&sibling).unwrap(), b"keep");
}

#[test]
fn a_secret_that_cannot_be_repaired_says_what_to_do() {
    use std::io::{Error, ErrorKind};
    let denied = || Error::from(ErrorKind::PermissionDenied);
    let told = unrepaired(denied(), &denied());
    assert_eq!(told.kind(), ErrorKind::PermissionDenied);
    assert!(told.to_string().ends_with("Start Basalt Desktop once as administrator to repair it."), "{told}");
    assert_eq!(unrepaired(denied(), &Error::other("x")).to_string(), denied().to_string());
}

#[cfg(unix)]
#[test]
fn a_private_file_is_only_this_users() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("owner.token");
    std::fs::write(&file, "old").unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
    write_private(&file, b"secret").unwrap();
    assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(read_private_text(&file).unwrap(), "secret");
}

#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;
    use std::process::Command;

    /// The access list as PowerShell reads it back: whether it is cut off from the folder's, then a line per entry.
    fn list(path: &Path) -> String {
        let script = "$a = [IO.File]::GetAccessControl($env:FILE, 'Access')
            $a.AreAccessRulesProtected
            $a.GetAccessRules($true, $true, [Security.Principal.SecurityIdentifier]) |
                % { \"$($_.IdentityReference) $($_.AccessControlType) $($_.FileSystemRights)\" }";
        let out = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", script])
            .env("FILE", path)
            .output()
            .unwrap();
        String::from_utf8(out.stdout).unwrap().replace('\r', "")
    }

    /// This user's SID, as `whoami` prints it.
    fn my_sid() -> String {
        let out = Command::new("whoami").args(["/user", "/fo", "csv", "/nh"]).output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let sid = text.trim().trim_matches('"').rsplit('"').next().unwrap();
        assert!(sid.starts_with("S-1-5-"), "{text}");
        sid.to_string()
    }

    /// This user alone.
    fn only_me() -> String {
        format!("True\n{} Allow FullControl\n", my_sid())
    }

    /// `icacls` resolves the name in USERNAME; when that is also the computer's name it finds the computer. The test
    /// runs itself with such a USERNAME.
    #[test]
    fn a_user_named_like_the_computer_can_read_the_secret() {
        const FILE: &str = "BASALT_TEST_PRIVATE_FILE";
        if let Some(file) = std::env::var_os(FILE) {
            write_private(Path::new(&file), b"secret").unwrap();
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("owner.token");
        // once as a new file, once over the old one
        for _ in 0..2 {
            let out = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "util::windows_tests::a_user_named_like_the_computer_can_read_the_secret"])
                .env(FILE, &file)
                .env("USERNAME", std::env::var_os("COMPUTERNAME").unwrap())
                .output()
                .unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
            assert_eq!(std::fs::read(&file).unwrap(), b"secret");
            assert_eq!(list(&file), only_me());
        }
    }

    #[test]
    fn a_secret_with_another_accounts_list_is_given_back_to_its_owner() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("key.der");
        // The list must not depend on what the temp folder passes on: a folder without inheritable entries gives a new
        // file the token's default list as explicit entries, which `/inheritance:r` leaves. So start from the product's
        // own list (one explicit entry, this user) and swap that entry for LocalService, an account, not a group that
        // the user of a build machine may belong to.
        write_private(&file, b"secret").unwrap();
        let mine = format!("*{}", my_sid());
        let out = Command::new("icacls")
            .arg(&file)
            .args(["/inheritance:r", "/grant:r", "*S-1-5-19:F", "/remove", &mine])
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
        assert_eq!(list(&file), "True\nS-1-5-19 Allow FullControl\n");
        assert_eq!(std::fs::read(&file).unwrap_err().kind(), std::io::ErrorKind::PermissionDenied);
        assert_eq!(read_private(&file).unwrap(), b"secret");
        assert_eq!(list(&file), only_me());
        // a secret that is readable keeps the list it has
        assert!(Command::new("icacls").arg(&file).args(["/grant", "*S-1-5-18:R"]).output().unwrap().status.success());
        let shared = list(&file);
        assert_eq!(read_private(&file).unwrap(), b"secret");
        assert_eq!(list(&file), shared);
        let gone = read_private(&dir.path().join("none")).unwrap_err();
        assert_eq!(gone.kind(), std::io::ErrorKind::NotFound);
    }
}

#[cfg(all(test, windows))]
mod replace_tests {
    use super::write_atomic;
    use std::{os::windows::fs::OpenOptionsExt, time::Duration};

    /// Open a file as a virus scanner does: others may read it and may not replace it.
    fn hold(path: &std::path::Path) -> std::fs::File {
        const FILE_SHARE_READ: u32 = 1;
        std::fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).open(path).unwrap()
    }

    #[test]
    fn a_file_another_program_holds_for_a_moment_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("chat.json");
        write_atomic(&path, b"old").unwrap();
        let held = hold(&path);
        let reader = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            drop(held);
        });
        write_atomic(&path, b"new").unwrap();
        reader.join().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
    }

    #[test]
    fn a_file_that_stays_held_is_an_error_and_keeps_its_text() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("chat.json");
        write_atomic(&path, b"old").unwrap();
        let held = hold(&path);
        let error = write_atomic(&path, b"new").unwrap_err();
        assert!(error.contains("chat.json"), "{error}");
        drop(held);
        assert_eq!(std::fs::read(&path).unwrap(), b"old");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1, "no temporary file stays");
    }
}

//! Small things both binaries need: files written whole or private, random tokens.
use std::path::Path;

/// Write a file through a temporary one, so a reader never sees half of it.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
}

/// Write a secret readable only by this user: mode 0600 on Unix, and on Windows an ACL that drops inherited rights
/// and grants this user alone.
pub fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    write_atomic(path, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).map_err(|e| e.to_string())?;
    }
    #[cfg(windows)]
    {
        let user = std::env::var("USERNAME").map_err(|_| "USERNAME is not set".to_string())?;
        use std::os::windows::process::CommandExt;
        let out = std::process::Command::new("icacls")
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .arg(path)
            .args(["/inheritance:r", "/grant:r"])
            .arg(format!("{user}:F"))
            .output()
            .map_err(|e| format!("icacls: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "{}: could not restrict access: {}",
                path.display(),
                String::from_utf8_lossy(&out.stdout)
            ));
        }
    }
    Ok(())
}

/// 32 random bytes as hex.
pub fn random_token() -> String {
    let b: [u8; 32] = rand::random();
    hex_encode(&b)
}

fn hex_encode(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

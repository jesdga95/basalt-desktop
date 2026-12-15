use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

pub const LOCAL: &str = env!("BASALT_TARGET");
pub struct Asset {
    pub target: &'static str,
    pub kind: &'static str,
    pub sha: &'static str,
    bytes: &'static [u8],
}
pub static ASSETS: &[Asset] = include!(concat!(env!("OUT_DIR"), "/bundle.rs"));
pub fn find(kind: &str, target: &str) -> Result<&'static Asset> {
    ASSETS.iter().find(|a| a.kind == kind && a.target == target).with_context(|| {
        format!("This build does not support {target}. Install a Basalt build that includes its {kind}.")
    })
}
impl Asset {
    pub fn extract(&self, profile: &Path) -> Result<PathBuf> {
        let dir = profile.join("bin").join(self.target).join(self.sha);
        fs::create_dir_all(&dir)?;
        let ext = if self.target.starts_with("windows") { ".exe" } else { "" };
        let path = dir.join(format!("basalt-{}{ext}", self.kind));
        if let Ok(meta) = fs::symlink_metadata(&path)
            && meta.is_file()
            && meta.len() == self.bytes.len() as u64
            && hex::encode(Sha256::digest(fs::read(&path)?)) == self.sha
        {
            executable(&path)?;
            return Ok(path);
        }
        ensure!(
            hex::encode(Sha256::digest(self.bytes)) == self.sha,
            "Damaged embedded {} for {}",
            self.kind,
            self.target
        );
        let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
        tmp.write_all(self.bytes)?;
        tmp.as_file().sync_all()?;
        executable(tmp.path())?;
        tmp.persist(&path)?;
        Ok(path)
    }
}
fn executable(_path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let path = _path;
        if path.metadata()?.permissions().mode() & 0o777 != 0o700 {
            fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_manager_is_embedded_and_restores_damaged_cache() {
        let dir = tempfile::tempdir().unwrap();
        for target in ["linux-x64", "macos-arm64", "macos-x64"] {
            find("manager", target).unwrap();
        }
        for asset in ASSETS {
            let p = asset.extract(dir.path()).unwrap();
            assert_eq!(hex::encode(Sha256::digest(fs::read(&p).unwrap())), asset.sha);
            fs::write(&p, b"corrupt").unwrap();
            assert_eq!(fs::read(asset.extract(dir.path()).unwrap()).unwrap(), asset.bytes);
        }
        assert!(find("manager", "unknown").is_err());
    }
}

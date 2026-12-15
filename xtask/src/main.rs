use anyhow::{Context, Result, bail, ensure};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

const BUNDLE: &str = "desktop/bundle";
const DESKTOP: &str = "basalt-desktop";
const EXE: &str = env::consts::EXE_SUFFIX;
type Manifest = BTreeMap<String, String>;

fn run(cmd: &mut Command) -> Result<()> {
    let program = cmd.get_program().to_string_lossy().into_owned();
    let status = cmd.status().with_context(|| format!("Starting {program}"))?;
    ensure!(status.success(), "{program} failed with {status}");
    Ok(())
}

fn cargo(subcommand: &str) -> Command {
    let mut cmd = Command::new(env!("CARGO"));
    cmd.args([subcommand, "--locked"]);
    cmd
}

fn host() -> Result<String> {
    let arch = match env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        other => bail!("Unsupported architecture {other}"),
    };
    Ok(format!("{}-{arch}", env::consts::OS))
}

fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn read_manifest(root: &Path) -> Result<Manifest> {
    Ok(serde_json::from_slice(
        &fs::read(root.join("manifest.json")).context("Stage the helper binaries as described in docs/building.md")?,
    )?)
}

fn write_manifest(root: &Path, sums: &Manifest) -> Result<()> {
    ensure!(!sums.is_empty(), "No helpers in {}", root.display());
    let path = root.join("manifest.json");
    let text = serde_json::to_string_pretty(sums)? + "\n";
    if fs::read_to_string(&path).ok().as_ref() != Some(&text) {
        fs::write(path, text)?;
    }
    Ok(())
}

fn manifest(root: &Path) -> Result<()> {
    let mut sums = Manifest::new();
    for entry in fs::read_dir(root)? {
        let dir = entry?;
        if !dir.file_type()?.is_dir() {
            continue;
        }
        let target = dir.file_name().into_string().map_err(|_| anyhow::anyhow!("Invalid target name"))?;
        let suffix = if target.starts_with("windows-") { ".exe" } else { "" };
        for kind in ["agent", "manager"] {
            let key = format!("{target}/basalt-{kind}{suffix}");
            if root.join(&key).is_file() {
                let hash = digest(&fs::read(root.join(&key))?);
                sums.insert(key, hash);
            }
        }
    }
    write_manifest(root, &sums)
}

// Refresh only the host entries. Never bless changes to staged cross builds.
fn stage(target: &Path, root: &Path) -> Result<()> {
    let mut sums = read_manifest(root)?;
    run(cargo("build").args(["--release", "-p", "basalt-agent", "-p", "basalt-manager"]))?;
    let platform = host()?;
    fs::create_dir_all(root.join(&platform))?;
    for kind in ["agent", "manager"] {
        let name = format!("basalt-{kind}{EXE}");
        let source = target.join("release").join(&name);
        let key = format!("{platform}/{name}");
        let dest = root.join(&key);
        let hash = digest(&fs::read(&source)?);
        if !dest.is_file() || sums.get(&key) != Some(&hash) {
            let tmp = dest.with_extension("new");
            fs::copy(&source, &tmp)?;
            fs::rename(tmp, dest)?;
            sums.insert(key, hash);
        }
    }
    write_manifest(root, &sums)
}

mod integration;
mod package;

struct ChildGuard(std::process::Child);
impl Drop for ChildGuard {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            let _ = self.0.kill();
        }
        let _ = self.0.wait();
    }
}

fn main() -> Result<()> {
    env::set_current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap())?;
    let exe = env::current_exe()?;
    let target = exe.parent().unwrap().parent().unwrap();
    let root = Path::new(BUNDLE);
    let args: Vec<_> = env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["manifest"] => manifest(root),
        ["stage"] => stage(target, root),
        [action @ ("build" | "run")] => {
            stage(target, root)?;
            let exe = package::build(target, false)?;
            if *action == "run" {
                run(&mut Command::new(exe))?;
            }
            Ok(())
        }
        ["dist"] | ["dist", "--all"] => {
            let all = args.len() == 2;
            if !all {
                stage(target, root)?;
            }
            package::build(target, true)?;
            package::verify(target, root, all, false)
        }
        ["verify"] | ["verify", "--launch"] => package::verify(target, root, false, args.len() == 2),
        ["integration"] => integration::test(target),
        _ => {
            bail!("Usage: cargo xtask manifest | stage | build | run | dist [--all] | verify [--launch] | integration")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn manifest_covers_helpers_only() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let dir = root.join("windows-x64");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("other"), "ignored").unwrap();
        assert!(manifest(root).is_err());
        fs::write(dir.join("basalt-manager.exe"), "fixture").unwrap();
        manifest(root).unwrap();
        let sums = read_manifest(root).unwrap();
        assert_eq!(sums.len(), 1);
        assert_eq!(sums["windows-x64/basalt-manager.exe"], digest(b"fixture"));
    }
}

//! Release signing for Basalt Desktop: an Ed25519 minisign key pair, the release manifest built from a folder of
//! artifacts, and its detached signature. The app and the Manager pin the public key and verify both.
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use clap::{Parser, Subcommand};
use minisign::{KeyPair, PublicKey, SecretKey};
use sha2::{Digest, Sha256};

#[derive(Parser)]
#[command(name = "basalt-sign", version, about = "Sign Basalt Desktop releases")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Write a new unencrypted Ed25519 key pair: OUT.key (secret, keep offline) and OUT.pub.
    Keygen { out: PathBuf },
    /// Build release.json from every file in DIR: name, size, sha256 and the download URL under BASE_URL.
    Manifest {
        dir: PathBuf,
        #[arg(long)]
        version: String,
        #[arg(long)]
        base_url: String,
        #[arg(long, default_value = "release.json")]
        out: PathBuf,
    },
    /// Write FILE.minisig, a detached signature of FILE, with the secret key in KEY (or $BASALT_DESKTOP_SIGN_KEY).
    Sign {
        file: PathBuf,
        #[arg(long)]
        key: Option<PathBuf>,
    },
    /// Check FILE.minisig against the public key in PUB.
    Verify {
        file: PathBuf,
        #[arg(long)]
        public: PathBuf,
    },
}

fn main() {
    if let Err(e) = run(Cli::parse()) {
        eprintln!("basalt-sign: error: {e}");
        std::process::exit(1);
    }
}

fn run(cli: Cli) -> Result<(), String> {
    match cli.cmd {
        Cmd::Keygen { out } => keygen(&out),
        Cmd::Manifest { dir, version, base_url, out } => {
            let text = manifest(&dir, &version, &base_url)?;
            fs::write(&out, text).map_err(|e| format!("{}: {e}", out.display()))
        }
        Cmd::Sign { file, key } => sign(&file, key),
        Cmd::Verify { file, public } => verify(&file, &public),
    }
}

fn keygen(out: &Path) -> Result<(), String> {
    let kp = KeyPair::generate_unencrypted_keypair(minisign::KeyAlgorithm::Ed25519).map_err(|e| e.to_string())?;
    let sk = kp.sk.to_box(Some("Basalt Desktop release key")).map_err(|e| e.to_string())?;
    let pk = kp.pk.to_box().map_err(|e| e.to_string())?;
    let sk_path = out.with_extension("key");
    let pk_path = out.with_extension("pub");
    write_private(&sk_path, sk.to_string().as_bytes())?;
    fs::write(&pk_path, pk.to_string()).map_err(|e| format!("{}: {e}", pk_path.display()))?;
    println!("{}\n{}", sk_path.display(), pk_path.display());
    Ok(())
}

#[cfg(unix)]
fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    f.write_all(bytes).map_err(|e| e.to_string())
}

#[cfg(not(unix))]
fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if path.exists() {
        return Err(format!("{} exists", path.display()));
    }
    fs::write(path, bytes).map_err(|e| format!("{}: {e}", path.display()))
}

/// The manifest's artifact kind and platform, from the file name convention of the release workflow.
fn describe(name: &str) -> (&'static str, &'static str, &'static str) {
    let kind = if name.starts_with("basalt-manager") { "manager" } else { "desktop" };
    let os = if name.contains("windows") || name.ends_with(".exe") || name.ends_with(".msi") {
        "windows"
    } else if name.contains("mac") || name.ends_with(".dmg") {
        "macos"
    } else {
        "linux"
    };
    let arch = if name.contains("arm64") || name.contains("aarch64") { "arm64" } else { "x64" };
    (kind, os, arch)
}

fn manifest(dir: &Path, version: &str, base_url: &str) -> Result<String, String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n != "release.json" && !n.ends_with(".minisig"))
        .collect();
    names.sort();
    let mut artifacts = Vec::new();
    for name in names {
        let path = dir.join(&name);
        let (sha, size) = sha256_file(&path)?;
        let (kind, os, arch) = describe(&name);
        artifacts.push(serde_json::json!({
            "name": name, "kind": kind, "os": os, "arch": arch, "size": size, "sha256": sha,
            "url": format!("{}/{}", base_url.trim_end_matches('/'), name),
        }));
    }
    let doc = serde_json::json!({ "product": "basalt-desktop", "version": version, "artifacts": artifacts });
    serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())
}

fn sha256_file(path: &Path) -> Result<(String, u64), String> {
    let mut f = fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut size = 0u64;
    loop {
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        size += n as u64;
        h.update(&buf[..n]);
    }
    Ok((hex::encode(h.finalize()), size))
}

fn sign(file: &Path, key: Option<PathBuf>) -> Result<(), String> {
    let text = match key {
        Some(p) => fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?,
        None => std::env::var("BASALT_DESKTOP_SIGN_KEY")
            .map_err(|_| "give --key or set BASALT_DESKTOP_SIGN_KEY".to_string())?,
    };
    let sk_box = minisign::SecretKeyBox::from_string(&text).map_err(|e| e.to_string())?;
    let sk = SecretKey::from_unencrypted_box(sk_box).map_err(|e| e.to_string())?;
    let data = fs::File::open(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let sig = minisign::sign(None, &sk, data, Some(&format!("file:{name}")), None).map_err(|e| e.to_string())?;
    let out = PathBuf::from(format!("{}.minisig", file.display()));
    fs::write(&out, sig.to_string()).map_err(|e| format!("{}: {e}", out.display()))?;
    println!("{}", out.display());
    Ok(())
}

fn verify(file: &Path, public: &Path) -> Result<(), String> {
    let pk = PublicKey::from_file(public).map_err(|e| format!("{}: {e}", public.display()))?;
    let sig_path = PathBuf::from(format!("{}.minisig", file.display()));
    let sig = minisign::SignatureBox::from_file(&sig_path).map_err(|e| format!("{}: {e}", sig_path.display()))?;
    let data = fs::File::open(file).map_err(|e| format!("{}: {e}", file.display()))?;
    minisign::verify(&pk, &sig, data, true, false, false).map_err(|e| e.to_string())?;
    println!("ok");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describes_release_artifacts() {
        assert_eq!(describe("basalt-manager-linux-x64"), ("manager", "linux", "x64"));
        assert_eq!(describe("basalt-manager-windows-x64.exe"), ("manager", "windows", "x64"));
        assert_eq!(describe("Basalt-Desktop-0.1.0-mac-arm64.dmg"), ("desktop", "macos", "arm64"));
        assert_eq!(describe("Basalt-Desktop-0.1.0-x64.AppImage"), ("desktop", "linux", "x64"));
    }

    #[test]
    fn manifest_hashes_every_file() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("basalt-manager-linux-x64"), b"abc").unwrap();
        fs::write(dir.path().join("release.json.minisig"), b"skip").unwrap();
        let text = manifest(dir.path(), "0.1.0", "https://example.invalid/d/").unwrap();
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        let a = &v["artifacts"][0];
        assert_eq!(v["artifacts"].as_array().unwrap().len(), 1);
        assert_eq!(a["sha256"], "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(a["url"], "https://example.invalid/d/basalt-manager-linux-x64");
        assert_eq!(a["size"], 3);
    }
}

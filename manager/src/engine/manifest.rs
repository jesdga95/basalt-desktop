//! Trust the signed release.json, never a checksum supplied by the download server alone.
use super::source::Asset;
use basalt_common::fetch;
use minisign::{PublicKey, SignatureBox};
use reqwest::Client;
use serde::Deserialize;
use std::{io::Cursor, path::Path, sync::atomic::AtomicBool, time::Duration};

const PUBLIC_KEY: &str = "RWRhA2IaIZdjqpYwsI09d0kn79OedZqql6BE0BIpxuM49IRvLdET+a65";

/// Only a known pre-0.8.0 release is allowed to skip signature verification.
pub fn legacy(tag: &str) -> bool {
    semver::Version::parse(tag.strip_prefix('v').unwrap_or(tag)).is_ok_and(|v| v.major == 0 && v.minor < 8)
}

#[derive(Deserialize)]
struct Manifest {
    schema: u64,
    version: String,
    tag: String,
    min_driver: u32,
    assets: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    name: String,
    platform: String,
    size: u64,
    sha256: String,
}

pub struct Archive {
    size: u64,
    sha256: String,
    pub verified: bool,
}

async fn metadata(http: &Client, url: reqwest::Url, limit: usize) -> Result<Vec<u8>, String> {
    let mut response = http
        .get(url)
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| format!("Cannot fetch the signed engine manifest: {e}"))?;
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
        if data.len() + chunk.len() > limit {
            return Err("Engine release metadata is too large.".into());
        }
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}

fn verify(
    key: &PublicKey,
    bytes: &[u8],
    sig: &[u8],
    tag: &str,
    asset: &Asset,
    driver: Option<&str>,
) -> Result<Archive, String> {
    let invalid = |e: &dyn std::fmt::Display| format!("Cannot verify the signature of {tag}: {e}");
    let signature =
        SignatureBox::from_string(std::str::from_utf8(sig).map_err(|e| invalid(&e))?).map_err(|e| invalid(&e))?;
    minisign::verify(key, &signature, Cursor::new(bytes), true, false, false).map_err(|e| invalid(&e))?;
    let manifest: Manifest =
        serde_json::from_slice(bytes).map_err(|e| format!("Invalid release manifest for {tag}: {e}"))?;
    if manifest.schema != 1 {
        return Err(format!("Unknown engine manifest schema {}. Update Basalt Manager.", manifest.schema));
    }
    if manifest.tag != tag || manifest.version != tag.strip_prefix('v').unwrap_or(tag) {
        return Err(format!("The signed manifest does not match the requested version {tag}."));
    }
    let mut entries = manifest.assets.into_iter().filter(|a| a.name == asset.name);
    let entry = entries.next().ok_or_else(|| format!("The signed manifest does not include {}.", asset.name))?;
    if entries.next().is_some()
        || entry.platform != format!("{}-{}", asset.os, asset.arch)
        || entry.size == 0
        || entry.sha256.len() != 64
        || !entry.sha256.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(format!("Invalid entry for {} in the signed manifest.", asset.name));
    }
    let required = manifest.min_driver;
    let major = driver.and_then(|d| d.split('.').next()?.parse::<u32>().ok());
    match major {
        None => {
            return Err(format!(
                "{tag} needs NVIDIA driver R{required} or newer. Could not read this server's driver version."
            ))
        }
        Some(n) if n < required => {
            return Err(format!(
            "{tag} needs NVIDIA driver R{required} or newer. This server has {}. Update the driver before installing.",
            driver.unwrap()
        ))
        }
        _ => {}
    }
    Ok(Archive { size: entry.size, sha256: entry.sha256, verified: true })
}

pub async fn prepare(http: &Client, tag: &str, asset: &Asset, dir: &Path, repo: &str) -> Result<Archive, String> {
    // Ada engine forks (Basalt-RTX40) publish unsigned releases: like pre-0.8.0
    // releases they install on the GitHub digest alone, without a signed manifest.
    let unsigned = legacy(tag) || super::source::ada_repo(repo);
    let driver = if unsigned { None } else { crate::api::probe().await.driver };
    let key = PublicKey::from_base64(PUBLIC_KEY).map_err(|e| e.to_string())?;
    resolve(http, tag, asset, dir, driver.as_deref(), &key, unsigned).await
}

async fn resolve(
    http: &Client,
    tag: &str,
    asset: &Asset,
    dir: &Path,
    driver: Option<&str>,
    key: &PublicKey,
    unsigned: bool,
) -> Result<Archive, String> {
    let ext = if asset.os == "windows" { "zip" } else { "tar.gz" };
    if !super::install::valid_tag(tag)
        || asset.name != format!("basalt-{tag}-{}-{}.{ext}", asset.os, asset.arch)
        || super::source::archive_platform(&asset.name).as_ref() != Some(&(asset.os.clone(), asset.arch.clone()))
    {
        return Err(format!("Unexpected engine archive name for {tag}."));
    }
    if unsigned {
        return Ok(Archive { size: asset.size, sha256: asset.sha256.clone(), verified: false });
    }
    let result = async {
        let url = reqwest::Url::parse(&asset.url).map_err(|e| e.to_string())?;
        let sibling = |name: &str| url.join(name).map_err(|e| e.to_string());
        let (data, signature) = tokio::try_join!(
            metadata(http, sibling("release.json")?, 1024 * 1024),
            metadata(http, sibling("release.json.minisig")?, 8192)
        )?;
        verify(key, &data, &signature, tag, asset, driver)
    }
    .await;
    if result.is_err() {
        discard(&dir.join(&asset.name))?;
    }
    result
}

fn discard(path: &Path) -> Result<(), String> {
    fetch::discard(path);
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("Cannot remove the unverified archive {}: {e}", path.display())),
    }
}

impl Archive {
    pub async fn download(
        &self,
        http: &Client,
        url: &str,
        path: &Path,
        mut progress: impl FnMut(u64, u64),
    ) -> Result<(), String> {
        // The shared downloader hashes every byte, including resumed ranges, before publishing the file.
        let result = fetch::download(http, url, path, &self.sha256, &AtomicBool::new(false), |done, _| {
            progress(done, self.size)
        })
        .await;
        match result {
            Ok(fetch::Outcome::Done) => {}
            Ok(fetch::Outcome::Paused) => return Err("Engine download paused.".into()),
            Err(e) => {
                if e == fetch::DAMAGED {
                    discard(path)?;
                }
                return Err(e);
            }
        }
        let actual = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
        if actual != self.size {
            discard(path)?;
            return Err(format!(
                "The engine archive has {actual} bytes. Expected {}. The download was removed.",
                self.size
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;

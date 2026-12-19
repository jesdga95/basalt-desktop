//! Only a signed, stable Desktop release can name a package. Velopack handles installation after exit.
use super::*;
use crate::bundle::LOCAL;
use minisign::{PublicKey, SignatureBox};
use semver::Version;
use sha2::{Digest, Sha256};
use std::{fs, io::Cursor, path::Path, sync::Mutex as SyncMutex};
use velopack::{
    UpdateInfo, UpdateManager, VelopackAsset,
    locator::{LocationContext, VelopackLocatorConfig, auto_locate_app_manifest},
    sources::FileSource,
};

const RELEASES: &str = "https://github.com/jesdga95/basalt-desktop/releases";
const ID: &str = "BasaltDesktop";
const KEY: &str = include_str!("../../../keys/release.pub");
const VERSION: &str = env!("CARGO_PKG_VERSION");
const INTERVAL: Duration = Duration::from_secs(6 * 3600);
/// A download that receives nothing for this long stops. A slow one that keeps moving finishes.
const STALL: Duration = Duration::from_secs(60);

/// `step` unless it makes no progress within `limit`.
async fn moving<T>(step: impl std::future::Future<Output = reqwest::Result<T>>, limit: Duration) -> Result<T> {
    match tokio::time::timeout(limit, step).await {
        Ok(result) => Ok(result?),
        Err(_) => bail!("The download stalled. Basalt tries again later."),
    }
}

fn http_error(e: &anyhow::Error) -> Option<&reqwest::Error> {
    e.chain().find_map(|c| c.downcast_ref::<reqwest::Error>())
}

/// The feed answers 404 until the first release is published: nothing is newer than this build.
fn unpublished(e: &anyhow::Error) -> bool {
    http_error(e).and_then(reqwest::Error::status) == Some(reqwest::StatusCode::NOT_FOUND)
}

/// An update error as the About page shows it: network and server errors in words, the rest as they are.
fn friendly(e: &anyhow::Error) -> String {
    let Some(http) = http_error(e) else { return message(e) };
    match http.status() {
        Some(status) => format!("The update server answered {}. Basalt tries again later.", status.as_u16()),
        None => "Couldn’t reach the update server".into(),
    }
}

fn select(data: &[u8], signature: &[u8], key: &PublicKey) -> Result<Option<VelopackAsset>> {
    let signature = SignatureBox::from_string(std::str::from_utf8(signature)?)?;
    minisign::verify(key, &signature, Cursor::new(data), true, false, false)
        .context("The Desktop update signature is invalid.")?;
    let doc: V = serde_json::from_slice(data)?;
    ensure!(doc["product"] == "basalt-desktop", "Wrong release product.");
    let version = Version::parse(text(&doc["version"]))?;
    ensure!(version.pre.is_empty() && version.build.is_empty(), "Expected a stable release.");
    if version <= Version::parse(VERSION)? {
        return Ok(None);
    }
    let name = format!("{ID}-{version}-{LOCAL}-full.nupkg");
    let mut matching = list(&doc["artifacts"]).iter().filter(|a| a["name"] == name);
    let artifact = matching.next().context("This release has no update for this computer.")?;
    ensure!(matching.next().is_none(), "Duplicate Desktop package.");
    let sha = text(&artifact["sha256"]);
    let size = artifact["size"].as_u64().unwrap_or_default();
    ensure!(
        artifact["kind"] == "desktop"
            && format!("{}-{}", text(&artifact["os"]), text(&artifact["arch"])) == LOCAL
            && sha.len() == 64
            && sha.bytes().all(|c| c.is_ascii_hexdigit())
            && (1..=1024 * 1024 * 1024).contains(&size),
        "Invalid Desktop package metadata."
    );
    Ok(Some(VelopackAsset {
        PackageId: ID.into(),
        Version: version.to_string(),
        Type: "Full".into(),
        FileName: name,
        SHA256: sha.to_ascii_lowercase(),
        Size: size,
        ..Default::default()
    }))
}

fn verify(path: &Path, asset: &VelopackAsset) -> Result<()> {
    let meta = path.symlink_metadata()?;
    ensure!(meta.is_file() && meta.len() == asset.Size, "Unexpected update size.");
    let mut sha = Sha256::new();
    use std::io::Read;
    let mut file = fs::File::open(path)?;
    let mut chunk = [0; 65536];
    loop {
        let n = file.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        sha.update(&chunk[..n]);
    }
    ensure!(hex::encode(sha.finalize()) == asset.SHA256, "Damaged Desktop update. Check again.");
    Ok(())
}

async fn metadata(client: &reqwest::Client, file: &str, limit: usize) -> Result<Vec<u8>> {
    let url = format!("{RELEASES}/latest/download/{file}");
    let mut response = client.get(url).timeout(Duration::from_secs(30)).send().await?.error_for_status()?;
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(data.len() + chunk.len() <= limit, "Oversized update metadata.");
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}

fn installation() -> Result<(PathBuf, Option<VelopackLocatorConfig>)> {
    let app = auto_locate_app_manifest(LocationContext::FromCurrentExe)
        .context("Install the packaged release of Basalt to enable updates.")?;
    ensure!(
        app.get_manifest_id() == ID
            && app.get_manifest_version() == Version::parse(VERSION)?
            && app.get_manifest_channel() == LOCAL,
        "This installation does not match this build."
    );
    #[cfg(target_os = "linux")]
    {
        // Velopack defaults to a shared /var/tmp directory. Isolate downloads, locks and cleanup by user.
        let dir = dirs::cache_dir().context("Cannot locate the update cache.")?.join("basalt-desktop/updates");
        let config = VelopackLocatorConfig {
            RootAppDir: app.get_appimage_path(),
            UpdateExePath: app.get_update_path(),
            PackagesDir: dir.clone(),
            ManifestPath: app.get_current_bin_dir().join("sq.version"),
            CurrentBinaryDir: app.get_current_bin_dir(),
            IsPortable: true,
        };
        Ok((dir, Some(config)))
    }
    #[cfg(not(target_os = "linux"))]
    Ok((app.get_packages_dir(), None))
}

struct Pending {
    manager: UpdateManager,
    asset: VelopackAsset,
    file: PathBuf,
}

impl Pending {
    fn stage(dir: tempfile::TempDir, asset: VelopackAsset) -> Result<Self> {
        let (packages, config) = installation()?;
        let file = packages.join(&asset.FileName);
        let manager = UpdateManager::new(FileSource::new(dir.path()), None, config)?;
        let info = UpdateInfo { TargetFullRelease: asset.clone(), ..Default::default() };
        manager.download_updates(&info, None)?;
        // Velopack can reuse an existing file without hashing it.
        if let Err(e) = verify(&file, &asset) {
            let _ = fs::remove_file(&file);
            return Err(e);
        }
        Ok(Self { manager, asset, file })
    }
    fn apply(&self, restart: bool) -> Result<()> {
        verify(&self.file, &self.asset)?;
        self.manager.wait_exit_then_apply_updates(&self.asset, true, restart, Vec::<String>::new())?;
        Ok(())
    }
}

/// Shared with the application's quit handler, which may run after the last window closes.
#[derive(Default, Clone)]
pub struct Updates(Arc<SyncMutex<Option<Pending>>>, Arc<std::sync::atomic::AtomicBool>);
impl Updates {
    pub fn startup() {
        // Handle installer hooks before launching GPUI. A cached package always needs signed metadata.
        let mut app = velopack::VelopackApp::build().set_auto_apply_on_startup(false);
        #[cfg(target_os = "linux")]
        match installation() {
            Ok((_, Some(config))) => app = app.set_locator(config),
            _ => return,
        };
        app.run();
    }
    pub(crate) fn executable() -> std::io::Result<PathBuf> {
        #[cfg(target_os = "linux")]
        if let Ok((_, Some(config))) = installation() {
            return Ok(config.RootAppDir);
        }
        std::env::current_exe()
    }

    /// The user chose "Restart to update": the update installs and Basalt starts again when the app quits, after
    /// `Host::stop_local` has ended the Agent and the local Manager. Velopack replaces the whole `current` folder
    /// and fails while anything of this installation still runs, so it starts only once those have exited.
    pub fn request_restart(&self) -> Result<()> {
        let slot = self.0.lock().unwrap();
        let update = slot.as_ref().context("No verified Desktop update is ready.")?;
        verify(&update.file, &update.asset)?;
        self.1.store(true, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    }
    /// Hand the staged update to Velopack, which installs it once this process exits. Called at quit after the
    /// Agent and the local Manager have exited; Basalt starts again only after `request_restart`.
    pub fn apply(&self) -> Result<()> {
        let mut slot = self.0.lock().unwrap();
        if let Some(update) = slot.as_ref() {
            update.apply(self.1.load(std::sync::atomic::Ordering::SeqCst))?;
            *slot = None;
        }
        Ok(())
    }
    pub(super) fn cancel(&self) {
        *self.0.lock().unwrap() = None;
    }
}

impl Host {
    async fn check_update(&self) -> Result<V> {
        let (packages, _) = installation()?;
        let client = reqwest::Client::builder()
            .https_only(true)
            .user_agent(concat!("Basalt-Desktop/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(12))
            .build()?;
        let feed = tokio::try_join!(
            metadata(&client, "release.json", 1024 * 1024),
            metadata(&client, "release.json.minisig", 8192)
        );
        let (data, sig) = match feed {
            Err(e) if unpublished(&e) => return Ok(json!({"state":"current"})),
            feed => feed?,
        };
        let key = PublicKey::from_box(KEY.to_owned().into())?;
        let Some(asset) = select(&data, &sig, &key)? else { return Ok(json!({"state":"current"})) };
        let version = asset.Version.clone();
        let dir = tempfile::tempdir()?;
        let file = dir.path().join(&asset.FileName);
        if !packages.join(&asset.FileName).exists() {
            let url = format!("{RELEASES}/download/v{version}/{}", asset.FileName);
            let mut response = moving(client.get(url).send(), STALL).await?.error_for_status()?;
            let mut dest = tokio::fs::File::create(&file).await?;
            let mut bytes = 0;
            let mut progress = None;
            while let Some(chunk) = moving(response.chunk(), STALL).await? {
                use tokio::io::AsyncWriteExt;
                bytes += chunk.len() as u64;
                ensure!(bytes <= asset.Size, "Desktop update exceeds signed size.");
                dest.write_all(&chunk).await?;
                let percent = bytes * 100 / asset.Size;
                if progress != Some(percent) {
                    progress = Some(percent);
                    push(&self.out, "update", json!({"state":"downloading","version":version,"percent":percent}))
                        .await?;
                }
            }
            dest.sync_all().await?;
            drop(dest);
            verify(&file, &asset)?;
        }
        let pending = tokio::task::spawn_blocking(move || Pending::stage(dir, asset)).await??;
        let mut slot = self.updates.0.lock().unwrap();
        ensure!(!self.removing(), "Basalt is being removed.");
        *slot = Some(pending);
        Ok(json!({"state":"ready","version":version}))
    }

    pub(super) async fn watch_updates(self: Arc<Self>, requests: async_channel::Receiver<()>) {
        if installation().is_err() {
            let _ = push(&self.out, "update", json!({"state":"unpackaged"})).await;
            return;
        }
        let disabled = self.profile.join("manual-updates");
        let mut delay = Duration::from_secs(8);
        loop {
            tokio::select! {
                result = requests.recv() => if result.is_err() { return; },
                _ = sleep(delay) => if disabled.exists() { delay = INTERVAL; continue; }
            }
            if self.removing() {
                return;
            }
            delay = INTERVAL;
            if push(&self.out, "update", json!({"state":"checking"})).await.is_err() {
                return;
            }
            let status = self.check_update().await.unwrap_or_else(|e| json!({"state":"error","message":friendly(&e)}));
            let ready = status["state"] == "ready";
            if push(&self.out, "update", status).await.is_err() || ready {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use minisign::{KeyAlgorithm, KeyPair};

    #[tokio::test]
    async fn a_stalled_download_stops_and_a_moving_one_continues() {
        let limit = Duration::from_millis(50);
        let stalled = moving(std::future::pending::<reqwest::Result<()>>(), limit).await.unwrap_err();
        assert_eq!(friendly(&stalled), "The download stalled. Basalt tries again later.");
        let slow = async {
            sleep(Duration::from_millis(30)).await;
            Ok(7)
        };
        assert_eq!(moving(slow, limit).await.unwrap(), 7);
    }

    #[test]
    fn an_unpublished_feed_is_current_and_other_http_errors_read_in_words() {
        let status = |code: u16| -> anyhow::Error {
            let response = http::Response::builder().status(code).body("").unwrap();
            reqwest::Response::from(response).error_for_status().unwrap_err().into()
        };
        assert!(unpublished(&status(404)));
        assert!(!unpublished(&status(503)));
        assert!(!unpublished(&anyhow::anyhow!("The Desktop update signature is invalid.")));
        assert_eq!(friendly(&status(503)), "The update server answered 503. Basalt tries again later.");
    }

    #[test]
    fn restarting_needs_a_staged_update_and_quitting_without_one_installs_nothing() {
        let updates = Updates::default();
        assert_eq!(updates.request_restart().unwrap_err().to_string(), "No verified Desktop update is ready.");
        updates.apply().unwrap();
        assert!(!updates.1.load(std::sync::atomic::Ordering::SeqCst));
    }

    #[test]
    fn only_signed_stable_target_specific_upgrades() {
        PublicKey::from_box(KEY.to_owned().into()).unwrap();
        let keys = KeyPair::generate_unencrypted_keypair(KeyAlgorithm::Ed25519).unwrap();
        let signed = |v: &V| {
            let data = serde_json::to_vec(v).unwrap();
            let sig = minisign::sign(None, &keys.sk, Cursor::new(&data), None, None).unwrap().to_string();
            (data, sig)
        };
        let check = |v: &V| {
            let (data, sig) = signed(v);
            select(&data, sig.as_bytes(), &keys.pk)
        };
        let (os, arch) = LOCAL.split_once('-').unwrap();
        let mut doc = json!({"product":"basalt-desktop","version":"999.0.0","artifacts":[{
            "kind":"desktop","name":format!("{ID}-999.0.0-{LOCAL}-full.nupkg"),"os":os,"arch":arch,
            "sha256":hex::encode(Sha256::digest(b"abc")), "size":3
        }]});
        let asset = check(&doc).unwrap().unwrap();
        let f = tempfile::NamedTempFile::new().unwrap();
        fs::write(f.path(), b"abc").unwrap();
        verify(f.path(), &asset).unwrap();
        fs::write(f.path(), b"bad").unwrap();
        assert!(verify(f.path(), &asset).is_err());
        let (mut data, sig) = signed(&doc);
        data.push(b' ');
        assert!(select(&data, sig.as_bytes(), &keys.pk).is_err());
        let mut twice = doc.clone();
        twice["artifacts"].as_array_mut().unwrap().push(doc["artifacts"][0].clone());
        assert!(check(&twice).is_err());
        doc["artifacts"][0]["arch"] = json!("wrong");
        assert!(check(&doc).is_err());
        doc["version"] = json!("999.0.0-beta");
        assert!(check(&doc).is_err());
        for v in ["0.0.0", VERSION] {
            doc["version"] = json!(v);
            assert!(check(&doc).unwrap().is_none());
        }
    }
}

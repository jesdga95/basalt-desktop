use super::*;
use std::{fs, path::Path};
pub trait Vault: Send + Sync {
    /// Let the user unlock or create their keyring before the Manager issues a credential.
    fn prepare(&self) -> Result<()> {
        Ok(())
    }
    fn put(&self, id: &str, token: &str) -> Result<()>;
    fn get(&self, id: &str) -> Result<String>;
    fn remove(&self, id: &str) -> Result<()>;
}
/// Why a device token could not be read or saved. A token that is gone means the machine needs pairing again; a
/// keychain that is locked, denied or not running gets Try again. Each shows as one plain sentence; the OS's own
/// detail goes to the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keychain {
    Gone,
    Locked,
    Unavailable,
}
/// The machine's token is no longer in the OS keychain, or its Manager no longer accepts it.
pub const PAIR_AGAIN: &str = "This machine needs pairing again.";
#[cfg(target_os = "macos")]
pub const KEYRING_LOCKED: &str = "The login keychain did not allow access.";
#[cfg(target_os = "macos")]
pub const KEYRING_UNAVAILABLE: &str = "Could not read the login keychain.";
#[cfg(windows)]
pub const KEYRING_LOCKED: &str = "Credential Manager is locked.";
#[cfg(windows)]
pub const KEYRING_UNAVAILABLE: &str = "Could not read Credential Manager.";
/// The error once a keyring prompt was closed. The window shows it with Try again.
#[cfg(not(any(target_os = "macos", windows)))]
pub const KEYRING_LOCKED: &str = "The keyring is locked.";
#[cfg(not(any(target_os = "macos", windows)))]
pub const KEYRING_UNAVAILABLE: &str = "Could not open the desktop keyring.";
impl std::fmt::Display for Keychain {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Gone => PAIR_AGAIN,
            Self::Locked => KEYRING_LOCKED,
            Self::Unavailable => KEYRING_UNAVAILABLE,
        })
    }
}
impl std::error::Error for Keychain {}
impl Keychain {
    /// The kind of a vault failure, for an error that is not one yet: anything unexplained counts as unavailable, so
    /// it keeps Try again and never drops a pairing.
    pub fn of(e: &anyhow::Error) -> Self {
        e.chain().find_map(|e| e.downcast_ref::<Self>()).copied().unwrap_or(Self::Unavailable)
    }
    /// The plain sentence for a vault failure. The full chain goes to the log when it says more.
    fn plain(e: anyhow::Error) -> anyhow::Error {
        let kind = Self::of(&e);
        if e.downcast_ref::<Self>().is_none() {
            eprintln!("Keychain: {e:#}");
        }
        kind.into()
    }
    /// macOS Security framework status codes.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    fn osstatus(code: i32) -> Self {
        match code {
            -25300 => Self::Gone,                   // errSecItemNotFound
            -25308 | -25293 | -128 => Self::Locked, // errSecInteractionNotAllowed, errSecAuthFailed, userCanceled
            _ => Self::Unavailable,
        }
    }
    /// Windows Credential Manager error codes.
    #[cfg_attr(not(windows), allow(dead_code))]
    fn win32(code: Option<i32>) -> Self {
        if code == Some(1168) { Self::Gone } else { Self::Unavailable } // ERROR_NOT_FOUND
    }
}
pub struct System;
#[cfg(target_os = "macos")]
fn keychain(e: security_framework::base::Error) -> anyhow::Error {
    eprintln!("Keychain: {e} ({})", e.code());
    Keychain::osstatus(e.code()).into()
}
#[cfg(target_os = "macos")]
pub(super) mod mac {
    use super::*;
    use security_framework::base::Error;
    use std::{collections::BTreeSet, sync::Mutex};
    /// Machines whose keychain prompt the user denied. The app retries its connections in the background, so after a
    /// Deny no further prompt opens for that machine until the user picks it or asks with Try again.
    static DENIED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
    /// The user picked machine `id`: its next read may open the prompt again.
    pub fn allow(id: &str) {
        DENIED.lock().unwrap().remove(id);
    }
    /// Try again: every machine's next read may open the prompt again.
    pub fn retry() {
        DENIED.lock().unwrap().clear();
    }
    /// Run `read`, a keychain read for machine `id`, unless the user denied the last one.
    pub(super) fn ask(id: &str, read: impl FnOnce() -> Result<Vec<u8>, Error>) -> Result<Vec<u8>> {
        ensure!(!DENIED.lock().unwrap().contains(id), Keychain::Locked);
        read().map_err(|e| {
            // userCanceled, errSecAuthFailed. A keychain that is only locked is read again.
            if matches!(e.code(), -128 | -25293) {
                DENIED.lock().unwrap().insert(id.into());
            }
            keychain(e)
        })
    }
}
#[cfg(target_os = "macos")]
impl Vault for System {
    fn put(&self, id: &str, token: &str) -> Result<()> {
        security_framework::passwords::set_generic_password("com.basaltllm.desktop.manager", id, token.as_bytes())
            .map_err(keychain)
    }
    fn get(&self, id: &str) -> Result<String> {
        let bytes =
            mac::ask(id, || security_framework::passwords::get_generic_password("com.basaltllm.desktop.manager", id))?;
        String::from_utf8(bytes).map_err(|e| Keychain::plain(e.into()))
    }
    fn remove(&self, id: &str) -> Result<()> {
        match security_framework::passwords::delete_generic_password("com.basaltllm.desktop.manager", id) {
            Err(e) if e.code() != -25300 => Err(e.into()),
            _ => Ok(()),
        }
    }
}
/// Linux keeps device tokens in the freedesktop Secret Service (GNOME Keyring, KWallet) over D-Bus, as items with
/// the attributes `application=basalt-desktop` and `machine=<id>` in the default collection. A locked collection, such
/// as the login keyring after an automatic login, is opened through the service's own unlock prompt. Where no Secret
/// Service exists on the session bus (minimal window managers, no session bus), tokens go to `device-tokens.json` in
/// the desktop's data folder, readable only by the user.
#[cfg(target_os = "linux")]
pub(super) mod linux {
    use super::*;
    use oo7::{
        dbus::{Collection, Service},
        zbus,
    };
    const NAME: &str = "org.freedesktop.secrets";
    fn attributes(id: &str) -> Vec<(&'static str, &str)> {
        vec![("application", "basalt-desktop"), ("machine", id)]
    }
    /// Whether a Secret Service runs on the session bus or can be started there.
    async fn available() -> bool {
        let Ok(bus) = zbus::Connection::session().await else {
            return false;
        };
        let Ok(dbus) = zbus::fdo::DBusProxy::new(&bus).await else {
            return false;
        };
        dbus.name_has_owner(zbus::names::WellKnownName::from_static_str_unchecked(NAME).into()).await.unwrap_or(false)
            || dbus.list_activatable_names().await.is_ok_and(|names| names.iter().any(|n| n.as_str() == NAME))
    }
    /// Set once the user closes a keyring prompt. The app retries its connections in the background, so after a
    /// Cancel no further prompt opens until the user asks with Try again; a keyring unlocked some other way still
    /// works.
    static CLOSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    /// Try again: the next keyring call opens the prompt once more. Calls take turns, so one prompt opens and the
    /// calls waiting behind it see its answer; another Cancel closes it again.
    pub fn retry() {
        CLOSED.store(false, std::sync::atomic::Ordering::SeqCst);
    }
    /// Keyring calls take turns, so requests made while a prompt is open wait for its answer instead of stacking
    /// prompts of their own.
    static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
    fn keyring<T>(call: impl Future<Output = Result<T>>) -> Result<T> {
        let _turn = TURN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        async_io::block_on(call)
    }
    /// What a Secret Service failure means: a closed prompt or a locked collection is locked, an item or collection
    /// that does not exist (or was deleted) is gone, anything else leaves the keyring unavailable.
    pub(super) fn kind(e: &oo7::dbus::Error) -> Keychain {
        use oo7::dbus::{Error, ServiceError};
        match e {
            Error::Dismissed | Error::Service(ServiceError::IsLocked(_)) => Keychain::Locked,
            Error::Deleted | Error::NotFound(_) | Error::Service(ServiceError::NoSuchObject(_)) => Keychain::Gone,
            _ => Keychain::Unavailable,
        }
    }
    /// Map a Secret Service failure to its plain sentence, and remember a closed prompt.
    pub(super) fn prompted<T>(result: Result<T, oo7::dbus::Error>) -> Result<T> {
        result.map_err(|e| {
            if matches!(e, oo7::dbus::Error::Dismissed) {
                CLOSED.store(true, std::sync::atomic::Ordering::SeqCst);
            } else {
                eprintln!("Desktop keyring: {e}");
            }
            kind(&e).into()
        })
    }
    pub(super) fn closed() -> bool {
        CLOSED.load(std::sync::atomic::Ordering::SeqCst)
    }
    /// The default collection. Creating it when missing (no login keyring yet, as after an automatic login) goes
    /// through the service's own prompt for a new keyring password.
    async fn collection(create: bool) -> Result<Option<Collection<'static>>> {
        let service = prompted(Service::new().await)?;
        let found = prompted(service.with_alias(Service::DEFAULT_COLLECTION).await)?;
        if found.is_some() || !create {
            return Ok(found);
        }
        ensure!(!closed(), Keychain::Locked);
        // The label libsecret gives the default keyring when it creates one.
        prompted(service.with_alias_or_create(Service::DEFAULT_COLLECTION, "Default keyring", None).await).map(Some)
    }
    /// Unlock the collection through the service's own unlock prompt.
    async fn unlock(collection: &Collection<'_>) -> Result<()> {
        if prompted(collection.is_locked().await)? {
            ensure!(!closed(), Keychain::Locked);
            prompted(collection.unlock(None).await)?;
        }
        Ok(())
    }
    fn file() -> Result<PathBuf> {
        Ok(crate::host::profile().context("Could not locate the desktop data folder.")?.join("device-tokens.json"))
    }
    pub(super) fn read(path: &Path) -> Result<serde_json::Map<String, V>> {
        match fs::read(path) {
            Ok(b) => Ok(serde_json::from_slice(&b).context("Invalid device token file.")?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Default::default()),
            Err(e) => Err(e.into()),
        }
    }
    /// The token saved in the token file, if any. A file that cannot be read leaves the keyring unavailable.
    pub(super) fn lookup(path: &Path, id: &str) -> Result<Option<String>> {
        Ok(read(path).map_err(Keychain::plain)?.get(id).map(|t| text(t).to_owned()))
    }
    /// Replace the token file atomically. The temporary file is created with mode 0600.
    pub(super) fn write(path: &Path, tokens: &serde_json::Map<String, V>) -> Result<()> {
        let dir = path.parent().context("Invalid device token path.")?;
        fs::create_dir_all(dir)?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer_pretty(&mut tmp, tokens)?;
        tmp.as_file().sync_all()?;
        tmp.persist(path)?;
        Ok(())
    }
    impl Vault for System {
        fn prepare(&self) -> Result<()> {
            keyring(async {
                if available().await {
                    let collection = collection(true).await?.ok_or(Keychain::Unavailable)?;
                    unlock(&collection).await?;
                }
                Ok(())
            })
        }
        fn put(&self, id: &str, token: &str) -> Result<()> {
            keyring(async {
                if !available().await {
                    let path = file()?;
                    let mut tokens = read(&path)?;
                    tokens.insert(id.into(), json!(token));
                    return write(&path, &tokens);
                }
                let collection = collection(true).await?.ok_or(Keychain::Unavailable)?;
                unlock(&collection).await?;
                prompted(
                    collection
                        .create_item("Basalt Manager", &attributes(id), oo7::Secret::text(token), true, None)
                        .await,
                )?;
                Ok(())
            })
        }
        fn get(&self, id: &str) -> Result<String> {
            let path = file()?;
            if let Some(token) = lookup(&path, id)? {
                return Ok(token);
            }
            keyring(async {
                // Without a Secret Service the token file is the vault, and it has no token for this machine.
                ensure!(available().await, Keychain::Gone);
                let collection = collection(false).await?.ok_or(Keychain::Gone)?;
                let items = prompted(collection.search_items(&attributes(id)).await)?;
                let item = items.first().ok_or(Keychain::Gone)?;
                unlock(&collection).await?;
                let secret = prompted(item.secret().await)?;
                String::from_utf8(secret.as_bytes().to_vec()).map_err(|e| Keychain::plain(e.into()))
            })
        }
        fn remove(&self, id: &str) -> Result<()> {
            let path = file()?;
            let mut tokens = read(&path)?;
            if tokens.remove(id).is_some() {
                write(&path, &tokens)?;
            }
            keyring(async {
                if !available().await {
                    return Ok(());
                }
                let Some(collection) = collection(false).await? else {
                    return Ok(());
                };
                let items = collection.search_items(&attributes(id)).await?;
                if !items.is_empty() {
                    unlock(&collection).await?;
                }
                for item in items {
                    item.delete(None).await?;
                }
                Ok(())
            })
        }
    }
}
#[cfg(windows)]
mod windows {
    use super::*;
    use windows_sys::Win32::Security::Credentials::*;
    fn target(id: &str) -> Vec<u16> {
        format!("Basalt/Manager/{id}\0").encode_utf16().collect()
    }
    impl Vault for System {
        fn put(&self, id: &str, token: &str) -> Result<()> {
            let mut name = target(id);
            let cred = CREDENTIALW {
                Type: CRED_TYPE_GENERIC,
                TargetName: name.as_mut_ptr(),
                CredentialBlobSize: token.len().try_into()?,
                CredentialBlob: token.as_ptr().cast_mut(),
                Persist: CRED_PERSIST_LOCAL_MACHINE,
                ..Default::default()
            };
            // Credential Manager copies the name and bytes before returning.
            if unsafe { CredWriteW(&cred, 0) } == 0 {
                eprintln!("Credential Manager: {}", std::io::Error::last_os_error());
                bail!(Keychain::Unavailable);
            }
            Ok(())
        }
        fn get(&self, id: &str) -> Result<String> {
            let mut p = std::ptr::null_mut();
            if unsafe { CredReadW(target(id).as_ptr(), CRED_TYPE_GENERIC, 0, &mut p) } == 0 {
                let err = std::io::Error::last_os_error();
                eprintln!("Credential Manager: {err}");
                return Err(Keychain::win32(err.raw_os_error()).into());
            }
            // CredRead owns the result until CredFree. Copy the blob before releasing it.
            let bytes = unsafe {
                let b = std::slice::from_raw_parts((*p).CredentialBlob, (*p).CredentialBlobSize as usize).to_vec();
                CredFree(p.cast());
                b
            };
            String::from_utf8(bytes).map_err(|e| Keychain::plain(e.into()))
        }
        fn remove(&self, id: &str) -> Result<()> {
            if unsafe { CredDeleteW(target(id).as_ptr(), CRED_TYPE_GENERIC, 0) } == 0 {
                let err = std::io::Error::last_os_error();
                if err.raw_os_error() != Some(1168) {
                    return Err(err.into());
                }
            }
            Ok(())
        }
    }
}
pub struct Store {
    file: PathBuf,
    vault: Box<dyn Vault>,
    /// The tokens read in this run. The OS may ask the user for a password on every read.
    read: HashMap<String, String>,
    pub doc: V,
}
impl Store {
    pub fn new(profile: &Path, vault: Box<dyn Vault>) -> Result<Self> {
        fs::create_dir_all(profile)?;
        let file = profile.join("paired-machines.json");
        // Preserve older system-encrypted profiles until the user pairs again.
        let source = if file.exists() { file.clone() } else { profile.join("machines.json") };
        let mut doc: V = match fs::read(&source) {
            Ok(b) => serde_json::from_slice(&b).context("Invalid machine metadata. Repair the file before pairing.")?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({"machines":[],"current":null}),
            Err(e) => return Err(e.into()),
        };
        let rows = doc["machines"].as_array_mut().context("Invalid machine list.")?;
        for row in rows {
            let obj = row.as_object_mut().context("Invalid machine.")?;
            if obj.remove("token").is_some() {
                obj.insert("needsPairing".into(), json!(true));
            }
        }
        Ok(Self { file, vault, read: HashMap::new(), doc })
    }
    fn write(&mut self, doc: V) -> Result<()> {
        let mut tmp = tempfile::NamedTempFile::new_in(self.file.parent().unwrap())?;
        serde_json::to_writer_pretty(&mut tmp, &doc)?;
        tmp.as_file().sync_all()?;
        tmp.persist(&self.file)?;
        self.doc = doc;
        Ok(())
    }
    pub fn find(&self, id: &str) -> Result<&V> {
        list(&self.doc["machines"]).iter().find(|m| m["id"] == id).context("Pair a machine first.")
    }
    pub fn current(&self) -> V {
        self.find(text(&self.doc["current"])).cloned().unwrap_or_default()
    }
    /// The machine's device token. A token the OS keychain no longer has marks the machine as needing pairing
    /// again, so the machines list and the next start offer that instead of a connection that cannot succeed.
    pub fn token(&mut self, id: &str) -> Result<String> {
        if !needs_secret(self.find(id)?) {
            return Ok(String::new());
        }
        ensure!(self.find(id)?["needsPairing"] != true, Keychain::Gone);
        if let Some(token) = self.read.get(id) {
            return Ok(token.clone());
        }
        let e = match self.vault.get(id) {
            Ok(token) => {
                self.read.insert(id.into(), token.clone());
                return Ok(token);
            }
            Err(e) => Keychain::plain(e),
        };
        if Keychain::of(&e) == Keychain::Gone && self.find(id)?["kind"] == "api" {
            bail!("The saved API key is missing. Forget this connection and add it again in Settings.");
        }
        if Keychain::of(&e) == Keychain::Gone {
            self.mark(id);
        }
        Err(e)
    }
    fn mark(&mut self, id: &str) {
        let mut doc = self.doc.clone();
        for m in doc["machines"].as_array_mut().into_iter().flatten().filter(|m| m["id"] == id) {
            m["needsPairing"] = json!(true);
        }
        if let Err(e) = self.write(doc) {
            eprintln!("Could not save the machine list: {e:#}");
        }
    }
    /// The machine's Manager refused its token: drop the token and mark the machine, as for one the keychain lost.
    pub fn refused(&mut self, id: &str) {
        self.read.remove(id);
        if self.find(id).is_ok_and(|m| m["needsPairing"] != true) {
            if let Err(e) = self.vault.remove(id) {
                eprintln!("Keychain: {e:#}");
            }
            self.mark(id);
        }
    }
    pub fn prepare(&self) -> Result<()> {
        self.vault.prepare().map_err(Keychain::plain)
    }
    pub fn add(&mut self, mut m: V) -> Result<V> {
        let secret = m.as_object_mut().context("Invalid machine.")?.remove("token").context("No device token.")?;
        ensure!(!text(&secret).is_empty() && text(&m["fingerprint"]).len() == 64, "Incomplete pairing reply.");
        self.save_machine(m, text(&secret), true)
    }
    /// Selection goes through machines:select so the previous stream is closed first.
    pub fn add_api(&mut self, mut m: V, key: &str) -> Result<V> {
        m["hasKey"] = json!(!key.is_empty());
        self.save_machine(m, key, false)
    }
    fn save_machine(&mut self, mut m: V, secret: &str, paired: bool) -> Result<V> {
        let id = hex::encode(rand::random::<[u8; 16]>());
        m["id"] = json!(id);
        let mut doc = self.doc.clone();
        doc["machines"]
            .as_array_mut()
            .unwrap()
            .retain(|row| !paired || row["needsPairing"] != true || row["fingerprint"] != m["fingerprint"]);
        doc["machines"].as_array_mut().unwrap().push(m.clone());
        if paired {
            doc["current"] = json!(id);
        }
        if !secret.is_empty() {
            self.vault.put(&id, secret).map_err(|e| match Keychain::of(&Keychain::plain(e)) {
                Keychain::Locked => Keychain::Locked,
                _ => Keychain::Unavailable,
            })?;
        }
        if let Err(e) = self.write(doc) {
            if !secret.is_empty() {
                self.vault.remove(&id)?;
            }
            return Err(e);
        }
        Ok(m)
    }
    /// Take every saved device token out of the OS keychain (Remove Basalt). The machine list file goes with the
    /// app's data folder, and the list in memory now: a connection that still asks for its token would mark its machine
    /// as needing pairing, and write the deleted file again.
    pub fn forget_all(&mut self) -> Result<()> {
        self.read.clear();
        for m in list(&self.doc["machines"]).iter().filter(|m| m["needsPairing"] != true && needs_secret(m)) {
            self.vault.remove(text(&m["id"]))?;
        }
        self.doc = json!({"machines": [], "current": null});
        Ok(())
    }
    pub fn change(&mut self, id: &str, remove: bool) -> Result<()> {
        let m = self.find(id)?;
        let mut doc = self.doc.clone();
        if remove {
            let remove_secret = m["needsPairing"] != true && needs_secret(m);
            doc["machines"].as_array_mut().unwrap().retain(|r| r["id"] != id);
            if doc["current"] == id {
                doc["current"] = list(&doc["machines"])
                    .iter()
                    .find(|r| r["needsPairing"] != true)
                    .map(|r| r["id"].clone())
                    .unwrap_or_default();
            }
            let old = self.doc.clone();
            self.write(doc)?;
            if remove_secret && let Err(e) = self.vault.remove(id) {
                self.write(old)?;
                return Err(e);
            }
            self.read.remove(id);
            Ok(())
        } else {
            // a machine that needs pairing again can be current: the window offers that pairing
            doc["current"] = json!(id);
            self.write(doc)
        }
    }
}

fn needs_secret(machine: &V) -> bool {
    machine["kind"] != "api" || machine["hasKey"] != false
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Unavailable;
    impl Vault for Unavailable {
        fn put(&self, _: &str, _: &str) -> Result<()> {
            bail!("Locked")
        }
        fn get(&self, _: &str) -> Result<String> {
            bail!("Locked")
        }
        fn remove(&self, _: &str) -> Result<()> {
            bail!("Locked")
        }
    }
    /// A vault holding some tokens, failing like the platform vaults: a missing token is gone, and `locked` makes
    /// every read fail as a locked keychain.
    #[derive(Default)]
    struct Tokens {
        tokens: std::sync::Mutex<std::collections::HashMap<String, String>>,
        locked: std::sync::atomic::AtomicBool,
    }
    impl Vault for std::sync::Arc<Tokens> {
        fn put(&self, id: &str, token: &str) -> Result<()> {
            self.tokens.lock().unwrap().insert(id.into(), token.into());
            Ok(())
        }
        fn get(&self, id: &str) -> Result<String> {
            ensure!(!self.locked.load(std::sync::atomic::Ordering::SeqCst), Keychain::Locked);
            Ok(self.tokens.lock().unwrap().get(id).ok_or(Keychain::Gone)?.clone())
        }
        fn remove(&self, id: &str) -> Result<()> {
            self.tokens.lock().unwrap().remove(id);
            Ok(())
        }
    }
    #[test]
    fn each_platforms_missing_item_is_gone_and_the_rest_can_be_tried_again() {
        // macOS Security framework
        assert_eq!(Keychain::osstatus(-25300), Keychain::Gone);
        for code in [-25308, -25293, -128] {
            assert_eq!(Keychain::osstatus(code), Keychain::Locked, "{code}");
        }
        assert_eq!(Keychain::osstatus(-67), Keychain::Unavailable);
        // Windows Credential Manager
        assert_eq!(Keychain::win32(Some(1168)), Keychain::Gone);
        assert_eq!(Keychain::win32(Some(5)), Keychain::Unavailable);
        assert_eq!(Keychain::win32(None), Keychain::Unavailable);
        // an unexplained failure never drops a pairing, and context above a kind keeps it
        assert_eq!(Keychain::of(&anyhow::anyhow!("D-Bus broke")), Keychain::Unavailable);
        assert_eq!(Keychain::of(&anyhow::Error::new(Keychain::Gone).context("Reading")), Keychain::Gone);
        // each shows as one plain sentence
        for k in [Keychain::Gone, Keychain::Locked, Keychain::Unavailable] {
            let text = Keychain::plain(anyhow::Error::new(k).context("Outer.")).to_string();
            assert!(text.ends_with('.') && !text.contains(':'), "{text}");
            assert_eq!(text, k.to_string());
        }
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn secret_service_and_token_file_misses_are_gone() {
        use oo7::dbus::{Error, ServiceError};
        for e in
            [Error::Deleted, Error::NotFound("login".into()), Error::Service(ServiceError::NoSuchObject("x".into()))]
        {
            assert_eq!(linux::kind(&e), Keychain::Gone, "{e}");
        }
        for e in [Error::Dismissed, Error::Service(ServiceError::IsLocked("x".into()))] {
            assert_eq!(linux::kind(&e), Keychain::Locked, "{e}");
        }
        assert_eq!(linux::kind(&Error::IO(std::io::Error::other("x"))), Keychain::Unavailable);
        // the token file: no file and no entry both miss, a broken file is unavailable
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("device-tokens.json");
        assert_eq!(linux::lookup(&path, "a").unwrap(), None);
        let mut tokens = serde_json::Map::new();
        tokens.insert("b".into(), json!("secret"));
        linux::write(&path, &tokens).unwrap();
        assert_eq!(linux::lookup(&path, "a").unwrap(), None);
        assert_eq!(linux::lookup(&path, "b").unwrap().as_deref(), Some("secret"));
        fs::write(&path, "{").unwrap();
        assert_eq!(Keychain::of(&linux::lookup(&path, "b").unwrap_err()), Keychain::Unavailable);
    }
    #[test]
    fn a_gone_token_marks_only_its_machine_for_pairing_again() {
        let dir = tempfile::tempdir().unwrap();
        let vault = std::sync::Arc::new(Tokens::default());
        let mut s = Store::new(dir.path(), Box::new(vault.clone())).unwrap();
        let fp = |c: &str| c.repeat(64);
        let a = s.add(json!({"token":"a","fingerprint":fp("a"),"kind":"lan","name":"A"})).unwrap();
        let b = s.add(json!({"token":"b","fingerprint":fp("b"),"kind":"ssh","name":"B"})).unwrap();
        let (a, b) = (text(&a["id"]).to_owned(), text(&b["id"]).to_owned());
        s.change(&a, false).unwrap();
        // locked: Try again, nothing marked
        vault.locked.store(true, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(s.token(&a).unwrap_err().to_string(), KEYRING_LOCKED);
        assert_ne!(s.find(&a).unwrap()["needsPairing"], true);
        vault.locked.store(false, std::sync::atomic::Ordering::SeqCst);
        // the Keychain entry was wiped while the machine list survived
        vault.tokens.lock().unwrap().remove(&a);
        assert_eq!(s.token(&a).unwrap_err().to_string(), PAIR_AGAIN);
        assert_eq!(s.find(&a).unwrap()["needsPairing"], true);
        assert_eq!(s.token(&b).unwrap(), "b");
        // the mark is saved, and the next start still opens that machine so the window offers the pairing
        let mut again = Store::new(dir.path(), Box::new(vault.clone())).unwrap();
        assert_eq!(again.current()["id"], a.as_str());
        assert_eq!(again.current()["needsPairing"], true);
        assert_eq!(Keychain::of(&again.token(&a).unwrap_err()), Keychain::Gone);
        assert_eq!(again.token(&b).unwrap(), "b");
        // pairing it again replaces the row
        let fresh = again.add(json!({"token":"a2","fingerprint":fp("a"),"kind":"lan","name":"A"})).unwrap();
        assert_eq!(list(&again.doc["machines"]).len(), 2);
        assert_eq!(again.token(text(&fresh["id"])).unwrap(), "a2");
        // or removing it leaves the other machine current
        let mut s = Store::new(dir.path(), Box::new(vault.clone())).unwrap();
        vault.tokens.lock().unwrap().clear();
        vault.tokens.lock().unwrap().insert(b.clone(), "b".into());
        let current = text(&s.doc["current"]).to_owned();
        assert!(s.token(&current).is_err());
        s.change(&current, true).unwrap();
        assert_eq!(s.current()["id"], b.as_str());
        assert_eq!(s.token(&b).unwrap(), "b");
    }
    #[test]
    fn a_refused_token_is_dropped_and_its_machine_needs_pairing_again() {
        let dir = tempfile::tempdir().unwrap();
        let vault = std::sync::Arc::new(Tokens::default());
        let mut s = Store::new(dir.path(), Box::new(vault.clone())).unwrap();
        let mut add = |token: &str, fp: &str| {
            let m = s.add(json!({"token":token,"fingerprint":fp.repeat(64),"kind":"local"})).unwrap();
            text(&m["id"]).to_owned()
        };
        let (a, b) = (add("a", "a"), add("b", "b"));
        s.refused(&a);
        assert_eq!(s.token(&a).unwrap_err().to_string(), PAIR_AGAIN);
        assert_eq!(s.token(&b).unwrap(), "b");
        assert_eq!(vault.tokens.lock().unwrap().keys().collect::<Vec<_>>(), [&b]);
        // the mark is saved for the next start, and pairing again replaces the row
        let mut again = Store::new(dir.path(), Box::new(vault.clone())).unwrap();
        assert_eq!(again.find(&a).unwrap()["needsPairing"], true);
        again.add(json!({"token":"a2","fingerprint":"a".repeat(64),"kind":"local"})).unwrap();
        assert_eq!(list(&again.doc["machines"]).len(), 2);
        // a machine that is gone from the list changes nothing
        again.refused("missing");
        assert_eq!(list(&again.doc["machines"]).len(), 2);
    }
    #[cfg(target_os = "macos")]
    #[test]
    fn a_denied_keychain_prompt_stays_closed_until_the_user_picks_the_machine() {
        let reads = std::cell::Cell::new(0);
        let ask = |id: &str, code: i32| {
            mac::ask(id, || {
                reads.set(reads.get() + 1);
                Err(security_framework::base::Error::from_code(code))
            })
            .unwrap_err()
            .to_string()
        };
        for code in [-128, -25293] {
            reads.set(0);
            assert_eq!(ask("denied", code), KEYRING_LOCKED);
            assert_eq!(ask("denied", code), KEYRING_LOCKED);
            assert_eq!(reads.get(), 1, "no second prompt after {code}");
            ask("other", -25300);
            assert_eq!(reads.get(), 2, "another machine still asks");
            mac::allow("denied");
            ask("denied", code);
            assert_eq!(reads.get(), 3);
            mac::allow("denied");
        }
        // a locked keychain, as while the Mac sleeps, is read again without the user
        reads.set(0);
        ask("locked", -25308);
        ask("locked", -25308);
        assert_eq!(reads.get(), 2);
    }
    #[test]
    fn a_token_is_read_from_the_keychain_once_per_run() {
        let dir = tempfile::tempdir().unwrap();
        let vault = std::sync::Arc::new(Tokens::default());
        let lock = |on| vault.locked.store(on, std::sync::atomic::Ordering::SeqCst);
        let mut s = Store::new(dir.path(), Box::new(vault.clone())).unwrap();
        let m = s.add(json!({"token":"a","fingerprint":"a".repeat(64),"kind":"lan","name":"A"})).unwrap();
        let id = text(&m["id"]).to_owned();
        lock(true);
        assert_eq!(s.token(&id).unwrap_err().to_string(), KEYRING_LOCKED, "a failed read is tried again");
        lock(false);
        assert_eq!(s.token(&id).unwrap(), "a");
        lock(true);
        assert_eq!(s.token(&id).unwrap(), "a");
        lock(false);
        s.refused(&id);
        assert_eq!(s.token(&id).unwrap_err().to_string(), PAIR_AGAIN);
        // the next start reads it again
        assert!(Store::new(dir.path(), Box::new(vault.clone())).unwrap().read.is_empty());
    }
    #[test]
    fn a_connection_that_asks_after_the_removal_brings_no_file_back() {
        let dir = tempfile::tempdir().unwrap();
        let vault = std::sync::Arc::new(Tokens::default());
        let mut s = Store::new(dir.path(), Box::new(vault.clone())).unwrap();
        let m = s.add(json!({"token":"a","fingerprint":"a".repeat(64),"kind":"local"})).unwrap();
        s.forget_all().unwrap();
        assert!(vault.tokens.lock().unwrap().is_empty());
        fs::remove_file(&s.file).unwrap();
        assert!(s.token(text(&m["id"])).is_err());
        s.refused(text(&m["id"]));
        assert!(!s.file.exists());
    }
    #[test]
    fn locked_keychain_never_stores_plaintext() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::new(dir.path(), Box::new(Unavailable)).unwrap();
        assert!(s.add(json!({"token":"test","fingerprint":"ab".repeat(32)})).is_err());
        assert!(!s.file.exists());
        assert!(s.current().is_null());
    }
    #[test]
    fn previous_profile_keeps_its_original_file_and_requires_new_pairing() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("machines.json");
        let doc = json!({"current":"id","machines":[{"id":"id","token":"encrypted","kind":"ssh"}]});
        fs::write(&old, doc.to_string()).unwrap();
        let mut s = Store::new(dir.path(), Box::new(Unavailable)).unwrap();
        assert_eq!(s.current()["needsPairing"], true);
        assert!(s.find("id").unwrap()["token"].is_null());
        assert_eq!(s.token("id").unwrap_err().to_string(), PAIR_AGAIN);
        s.change("id", true).unwrap();
        assert_eq!(fs::read_to_string(old).unwrap(), doc.to_string());
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn token_file_is_private_and_round_trips() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("device-tokens.json");
        assert!(linux::read(&path).unwrap().is_empty());
        let mut tokens = serde_json::Map::new();
        tokens.insert("id".into(), json!("secret"));
        linux::write(&path, &tokens).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(linux::read(&path).unwrap()["id"], "secret");
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn a_closed_prompt_stays_closed_until_try_again() {
        linux::retry();
        let e = linux::prompted::<()>(Err(oo7::dbus::Error::Dismissed)).unwrap_err();
        assert_eq!(e.to_string(), KEYRING_LOCKED);
        assert!(linux::closed());
        // the background retries see the same error without a prompt
        assert!(format!("{:#}", e.context("Unlock the OS keychain.")).ends_with(KEYRING_LOCKED));
        linux::retry();
        assert!(!linux::closed());
        // other failures do not close it
        assert!(linux::prompted::<()>(Err(oo7::dbus::Error::NotFound("x".into()))).is_err());
        assert!(!linux::closed());
    }
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "Uses a temporary entry in the desktop keyring"]
    fn system_keyring_round_trip() {
        let id = hex::encode(rand::random::<[u8; 16]>());
        System.put(&id, "temporary-test-value").unwrap();
        let value = System.get(&id);
        System.remove(&id).unwrap();
        assert_eq!(value.unwrap(), "temporary-test-value");
        assert!(System.get(&id).is_err());
    }
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "Uses a temporary entry in the macOS login Keychain"]
    fn system_keychain_round_trip() {
        let id = hex::encode(rand::random::<[u8; 16]>());
        System.put(&id, "temporary-test-value").unwrap();
        let value = System.get(&id);
        System.remove(&id).unwrap();
        assert_eq!(value.unwrap(), "temporary-test-value");
        assert!(System.get(&id).is_err());
    }
}

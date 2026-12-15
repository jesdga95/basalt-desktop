//! The paired machines, kept in one JSON file in the app's data folder. Device tokens live in the OS keychain
//! (one entry per machine), never in the file: the file's `token` field stays empty, where the Electron app kept
//! its keychain-encrypted copy. A machine paired by the Electron app must be paired again here.

#[cfg(test)]
use std::collections::HashMap;
use std::path::{Path, PathBuf};
#[cfg(test)]
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::model::{Machine, MachineInfo};

/// Where device tokens live, one per machine id.
pub trait TokenStore: Send + Sync {
    fn set(&self, id: &str, token: &str) -> Result<(), String>;
    fn get(&self, id: &str) -> Result<String, String>;
    fn remove(&self, id: &str);
}

/// The OS keychain (GNOME Keyring or KWallet on Linux), as the Electron app required.
pub struct KeyringStore;

impl TokenStore for KeyringStore {
    fn set(&self, id: &str, token: &str) -> Result<(), String> {
        let entry = keyring::Entry::new("Basalt Desktop", id)
            .map_err(|e| format!("the OS keychain is unavailable ({e}); a keychain is needed to pair"))?;
        entry
            .set_password(token)
            .map_err(|e| format!("could not keep the token in the OS keychain ({e}); a keychain is needed to pair"))?;
        Ok(())
    }

    fn get(&self, id: &str) -> Result<String, String> {
        let entry =
            keyring::Entry::new("Basalt Desktop", id).map_err(|e| format!("the OS keychain is unavailable ({e})"))?;
        entry.get_password().map_err(|_| "no token for this machine in the OS keychain; pair it again".to_string())
    }

    fn remove(&self, id: &str) {
        if let Ok(entry) = keyring::Entry::new("Basalt Desktop", id) {
            let _ = entry.delete_credential();
        }
    }
}

/// In-memory tokens, for tests.
#[cfg(test)]
pub struct MemoryStore(pub Mutex<HashMap<String, String>>);

#[cfg(test)]
impl Default for MemoryStore {
    fn default() -> Self {
        MemoryStore(Mutex::new(HashMap::new()))
    }
}

#[cfg(test)]
impl TokenStore for MemoryStore {
    fn set(&self, id: &str, token: &str) -> Result<(), String> {
        self.0.lock().unwrap().insert(id.to_string(), token.to_string());
        Ok(())
    }

    fn get(&self, id: &str) -> Result<String, String> {
        self.0.lock().unwrap().get(id).cloned().ok_or_else(|| "no token in memory".to_string())
    }

    fn remove(&self, id: &str) {
        self.0.lock().unwrap().remove(id);
    }
}

#[derive(Debug, Clone)]
pub struct NewMachine {
    pub name: String,
    pub kind: crate::model::MachineKind,
    pub host: String,
    pub port: u16,
    pub fingerprint: String,
    pub ssh_target: Option<String>,
    pub ssh_args: Option<Vec<String>>,
    pub lan: bool,
    pub token: String,
}

#[derive(Serialize, Deserialize)]
struct Stored {
    id: String,
    name: String,
    kind: crate::model::MachineKind,
    host: String,
    port: u16,
    fingerprint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ssh_target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ssh_args: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "is_false")]
    lan: bool,
    /// Unused: the token is in the keychain. Kept so the file shape matches the Electron app's.
    token: String,
}

fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(Serialize, Deserialize, Default)]
struct FileShape {
    current: Option<String>,
    machines: Vec<Stored>,
}

impl From<&Stored> for MachineInfo {
    fn from(s: &Stored) -> Self {
        MachineInfo {
            id: s.id.clone(),
            name: s.name.clone(),
            kind: s.kind.clone(),
            host: s.host.clone(),
            port: s.port,
            fingerprint: s.fingerprint.clone(),
            ssh_target: s.ssh_target.clone(),
            ssh_args: s.ssh_args.clone(),
            lan: s.lan,
        }
    }
}

pub struct MachineStore {
    file: PathBuf,
    tokens: Box<dyn TokenStore>,
}

impl MachineStore {
    pub fn new(dir: &Path, tokens: Box<dyn TokenStore>) -> Self {
        let _ = std::fs::create_dir_all(dir);
        MachineStore { file: dir.join("machines.json"), tokens }
    }

    pub fn keyring(dir: &Path) -> Self {
        Self::new(dir, Box::new(KeyringStore))
    }

    fn read(&self) -> Result<FileShape, String> {
        match std::fs::read_to_string(&self.file) {
            Ok(text) => serde_json::from_str(&text).map_err(|_| {
                format!("{} is not valid JSON. Fix it or delete it and pair the machines again.", self.file.display())
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(FileShape::default()),
            Err(e) => Err(e.to_string()),
        }
    }

    fn write(&self, doc: &FileShape) -> Result<(), String> {
        let tmp = self.file.with_extension("json.tmp");
        let text = serde_json::to_string_pretty(doc).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::io::Write;
            use std::os::unix::fs::OpenOptionsExt;
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&tmp)
                .map_err(|e| e.to_string())?;
            f.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
        }
        #[cfg(not(unix))]
        std::fs::write(&tmp, &text).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &self.file).map_err(|e| e.to_string())
    }

    /// Add a machine; the first one added becomes the current one.
    pub fn add(&self, m: NewMachine) -> Result<MachineInfo, String> {
        let mut doc = self.read()?;
        let id = new_id();
        self.tokens.set(&id, &m.token)?;
        doc.machines.push(Stored {
            id: id.clone(),
            name: m.name,
            kind: m.kind,
            host: m.host,
            port: m.port,
            fingerprint: m.fingerprint,
            ssh_target: m.ssh_target,
            ssh_args: m.ssh_args,
            lan: m.lan,
            token: String::new(),
        });
        if doc.current.is_none() {
            doc.current = Some(id.clone());
        }
        self.write(&doc)?;
        let s = doc.machines.iter().find(|s| s.id == id).unwrap();
        Ok(MachineInfo::from(s))
    }

    pub fn remove(&self, id: &str) -> Result<(), String> {
        let mut doc = self.read()?;
        doc.machines.retain(|m| m.id != id);
        if doc.current.as_deref() == Some(id) {
            doc.current = doc.machines.first().map(|m| m.id.clone());
        }
        self.write(&doc)?;
        self.tokens.remove(id);
        Ok(())
    }

    pub fn list(&self) -> Vec<MachineInfo> {
        self.read().map(|d| d.machines.iter().map(MachineInfo::from).collect()).unwrap_or_default()
    }

    /// One machine with its token; an error when the id is unknown or the keychain has no token.
    pub fn get(&self, id: &str) -> Result<Machine, String> {
        let doc = self.read()?;
        let s = doc
            .machines
            .iter()
            .find(|m| m.id == id)
            .ok_or_else(|| format!("No paired machine with id {id}. Pair it again from the machines list."))?;
        Ok(Machine { info: MachineInfo::from(s), token: self.tokens.get(id)? })
    }

    pub fn select(&self, id: &str) -> Result<(), String> {
        let mut doc = self.read()?;
        if !doc.machines.iter().any(|m| m.id == id) {
            return Err(format!("No paired machine with id {id}."));
        }
        doc.current = Some(id.to_string());
        self.write(&doc)
    }

    pub fn current(&self) -> Option<MachineInfo> {
        let doc = self.read().ok()?;
        let cur = doc.current?;
        doc.machines.iter().find(|m| m.id == cur).map(MachineInfo::from)
    }
}

fn new_id() -> String {
    let mut b = [0u8; 16];
    crate::pinned::fill_random_pub(&mut b);
    let hex: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &hex[0..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..32])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::MachineKind;

    #[test]
    fn keyring_roundtrip() {
        // Needs a Secret Service (GNOME Keyring or KWallet); runners without one skip.
        let store = KeyringStore;
        let id = format!("roundtrip-{}", std::process::id());
        let set = store.set(&id, "secret-token");
        if let Err(e) = &set {
            eprintln!("skipping keyring roundtrip: no OS keychain here ({e})");
            return;
        }
        let got = store.get(&id);
        store.remove(&id);
        assert_eq!(got.as_deref(), Ok("secret-token"), "get failed: {got:?}");
    }

    #[test]
    fn add_list_select_remove() {
        let dir = std::env::temp_dir().join(format!("basalt-machines-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = MachineStore::new(&dir, Box::new(MemoryStore::default()));
        let info = store
            .add(NewMachine {
                name: "forge".into(),
                kind: MachineKind::Local,
                host: "127.0.0.1".into(),
                port: 7443,
                fingerprint: "ab".repeat(32),
                ssh_target: None,
                ssh_args: None,
                lan: false,
                token: "secret".into(),
            })
            .unwrap();
        assert_eq!(store.current().unwrap().id, info.id);
        assert_eq!(store.get(&info.id).unwrap().token, "secret");
        assert_eq!(store.list().len(), 1);
        store.remove(&info.id).unwrap();
        assert!(store.list().is_empty());
        assert!(store.get(&info.id).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

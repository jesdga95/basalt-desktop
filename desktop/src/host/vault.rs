use super::*;
use std::{fs, path::Path};
pub trait Vault: Send + Sync {
    fn put(&self, id: &str, token: &str) -> Result<()>;
    fn get(&self, id: &str) -> Result<String>;
    fn remove(&self, id: &str) -> Result<()>;
}
pub struct System;
#[cfg(target_os = "macos")]
impl Vault for System {
    fn put(&self, id: &str, token: &str) -> Result<()> {
        security_framework::passwords::set_generic_password("com.basaltllm.desktop.manager", id, token.as_bytes())?;
        Ok(())
    }
    fn get(&self, id: &str) -> Result<String> {
        Ok(String::from_utf8(security_framework::passwords::get_generic_password(
            "com.basaltllm.desktop.manager",
            id,
        )?)?)
    }
    fn remove(&self, id: &str) -> Result<()> {
        match security_framework::passwords::delete_generic_password("com.basaltllm.desktop.manager", id) {
            Err(e) if e.code() != -25300 => Err(e.into()),
            _ => Ok(()),
        }
    }
}
#[cfg(target_os = "linux")]
impl System {
    fn secret(&self, op: &str, id: &str, token: Option<&str>) -> Result<String> {
        use std::io::Write;
        let mut cmd = std::process::Command::new("secret-tool");
        cmd.arg(op);
        if token.is_some() {
            cmd.arg("--label=Basalt Manager");
        }
        let mut child = cmd
            .args(["application", "basalt-desktop", "machine", id])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .context("Install libsecret-tools and unlock the desktop keyring.")?;
        if let Some(value) = token {
            child.stdin.take().unwrap().write_all(value.as_bytes())?;
        }
        let out = child.wait_with_output()?;
        ensure!(out.status.success(), "Unlock the desktop keyring or pair the machine again.");
        Ok(String::from_utf8(out.stdout)?.trim_end().into())
    }
}
#[cfg(target_os = "linux")]
impl Vault for System {
    fn put(&self, id: &str, token: &str) -> Result<()> {
        self.secret("store", id, Some(token)).map(drop)
    }
    fn get(&self, id: &str) -> Result<String> {
        self.secret("lookup", id, None)
    }
    fn remove(&self, id: &str) -> Result<()> {
        self.secret("clear", id, None).map(drop)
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
            ensure!(unsafe { CredWriteW(&cred, 0) } != 0, "Could not save the device token in Credential Manager.");
            Ok(())
        }
        fn get(&self, id: &str) -> Result<String> {
            let mut p = std::ptr::null_mut();
            ensure!(
                unsafe { CredReadW(target(id).as_ptr(), CRED_TYPE_GENERIC, 0, &mut p) } != 0,
                "Pair this machine again."
            );
            // CredRead owns the result until CredFree. Copy the blob before releasing it.
            let bytes = unsafe {
                let b = std::slice::from_raw_parts((*p).CredentialBlob, (*p).CredentialBlobSize as usize).to_vec();
                CredFree(p.cast());
                b
            };
            Ok(String::from_utf8(bytes)?)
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
        if list(&doc["machines"]).iter().any(|m| m["id"] == doc["current"] && m["needsPairing"] == true) {
            doc["current"] = V::Null;
        }
        Ok(Self { file, vault, doc })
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
    pub fn token(&self, id: &str) -> Result<String> {
        ensure!(
            self.find(id)?["needsPairing"] != true,
            "Pair this machine again to store its token in the OS keychain."
        );
        self.vault.get(id).context("Unlock the OS keychain or pair this machine again.")
    }
    pub fn add(&mut self, mut m: V) -> Result<V> {
        let secret = m.as_object_mut().context("Invalid machine.")?.remove("token").context("No device token.")?;
        ensure!(!text(&secret).is_empty() && text(&m["fingerprint"]).len() == 64, "Incomplete pairing reply.");
        let id = hex::encode(rand::random::<[u8; 16]>());
        m["id"] = json!(id);
        let mut doc = self.doc.clone();
        doc["machines"]
            .as_array_mut()
            .unwrap()
            .retain(|row| row["needsPairing"] != true || row["fingerprint"] != m["fingerprint"]);
        doc["machines"].as_array_mut().unwrap().push(m.clone());
        doc["current"] = json!(id);
        self.vault.put(&id, text(&secret)).context("Could not save this pairing in the OS keychain.")?;
        if let Err(e) = self.write(doc) {
            self.vault.remove(&id)?;
            return Err(e);
        }
        Ok(m)
    }
    /// Take every saved device token out of the OS keychain (Remove Basalt). The machine list file goes with the
    /// app's data folder.
    pub fn forget_all(&self) -> Result<()> {
        for m in list(&self.doc["machines"]).iter().filter(|m| m["needsPairing"] != true) {
            self.vault.remove(text(&m["id"]))?;
        }
        Ok(())
    }
    pub fn change(&mut self, id: &str, remove: bool) -> Result<()> {
        let m = self.find(id)?;
        let mut doc = self.doc.clone();
        if remove {
            let legacy = m["needsPairing"] == true;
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
            if !legacy && let Err(e) = self.vault.remove(id) {
                self.write(old)?;
                return Err(e);
            }
            Ok(())
        } else {
            ensure!(m["needsPairing"] != true, "Pair this machine again from the machines list.");
            doc["current"] = json!(id);
            self.write(doc)
        }
    }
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
        assert!(s.current().is_null());
        assert!(s.find("id").unwrap()["token"].is_null());
        assert!(s.change("id", false).is_err());
        s.change("id", true).unwrap();
        assert_eq!(fs::read_to_string(old).unwrap(), doc.to_string());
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

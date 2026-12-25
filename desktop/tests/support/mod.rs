use basalt_desktop::host::Vault;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
/// Clones share what they hold, as every start of the app reads the same keychain.
#[derive(Default, Clone)]
pub struct Memory(Arc<Mutex<HashMap<String, String>>>);
impl Vault for Memory {
    fn put(&self, id: &str, token: &str) -> anyhow::Result<()> {
        self.0.lock().unwrap().insert(id.into(), token.into());
        Ok(())
    }
    fn get(&self, id: &str) -> anyhow::Result<String> {
        Ok(self.0.lock().unwrap()[id].clone())
    }
    fn remove(&self, id: &str) -> anyhow::Result<()> {
        self.0.lock().unwrap().remove(id);
        Ok(())
    }
}

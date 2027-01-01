//! How the agent works, set once for the app (not per server or chat) and kept in the data folder: round limits, the
//! command limits, how a search reads, the subagents, the user's own instructions and whether a folder's AGENTS.md is read.
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use basalt_common::util::write_atomic;

/// The command output sizes the app offers, in KB.
pub const OUTPUT_KB: [u32; 4] = [4, 16, 64, 256];
/// How many files at once the app lets a search open.
pub const SEARCH_FILES: [u32; 6] = [1, 4, 8, 16, 32, 64];
const ROUNDS_MAX: u32 = 10_000;
const PROMPT_MAX: usize = 20_000;
/// A command may run at most a week; 0 means no limit.
const TIMEOUT_MAX: u64 = 7 * 86_400;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// Tool rounds the assistant gets per message; 0 is no limit.
    pub tool_rounds: u32,
    /// Seconds a command may run that the assistant gave no limit; 0 is no limit (Stop still ends it). One that it started
    /// in the background, or that serves pages on this computer, is not held to it.
    pub command_timeout_s: u64,
    /// The most seconds the assistant may give a command; 0 is no limit.
    pub command_timeout_max_s: u64,
    /// Seconds after which a command goes on in the background and the assistant goes on too; 0 is never.
    pub background_after_s: u64,
    /// KB of a command's output the model reads.
    pub command_output_kb: u32,
    /// How many files a search opens at once. What is fastest depends on the disk, the processor and the virus scanner.
    pub search_files: u32,
    /// The assistant can hand a task to a subagent.
    pub subagents: bool,
    /// A subagent can also write files and run commands, asking as the chat does.
    pub subagents_edit: bool,
    /// Tool rounds a subagent gets per task; 0 is no limit.
    pub subagent_rounds: u32,
    /// The user's own instructions, added to the prompt of the assistant and its subagents.
    pub system_prompt: String,
    /// Load the chat folder's AGENTS.md into the context.
    pub read_agents_md: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            tool_rounds: 0,
            command_timeout_s: 600,
            command_timeout_max_s: 3600,
            background_after_s: 30,
            command_output_kb: 16,
            search_files: 8,
            subagents: true,
            subagents_edit: false,
            subagent_rounds: 0,
            system_prompt: String::new(),
            read_agents_md: true,
        }
    }
}

impl Settings {
    pub fn check(&self) -> Result<(), String> {
        if self.tool_rounds > ROUNDS_MAX || self.subagent_rounds > ROUNDS_MAX {
            return Err(format!("Rounds go from 0 to {ROUNDS_MAX}"));
        }
        if self.command_timeout_s.max(self.command_timeout_max_s).max(self.background_after_s) > TIMEOUT_MAX {
            return Err("A command's time limit is at most a week".into());
        }
        if !OUTPUT_KB.contains(&self.command_output_kb) {
            return Err(format!("Command output is one of {OUTPUT_KB:?} KB"));
        }
        if !SEARCH_FILES.contains(&self.search_files) {
            return Err(format!("Files searched at once is one of {SEARCH_FILES:?}"));
        }
        if self.system_prompt.chars().count() > PROMPT_MAX {
            return Err(format!("The system prompt is at most {PROMPT_MAX} characters"));
        }
        Ok(())
    }

    /// The bytes of a command's output the model reads.
    pub fn output_max(&self) -> usize {
        self.command_output_kb as usize * 1024
    }
}

/// The settings file. It holds only what differs from the defaults, and a key this version does not know is passed over:
/// an older or newer version still starts with it.
pub struct SettingsStore {
    file: PathBuf,
    cur: Mutex<Settings>,
}

impl SettingsStore {
    pub fn load(file: PathBuf) -> Result<Self, String> {
        let cur = match std::fs::read_to_string(&file) {
            Ok(t) => {
                let s: Settings = serde_json::from_str(&t).map_err(|e| format!("{}: {e}", file.display()))?;
                s.check().map_err(|e| format!("{}: {e}", file.display()))?;
                s
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Settings::default(),
            Err(e) => return Err(format!("{}: {e}", file.display())),
        };
        Ok(SettingsStore { file, cur: Mutex::new(cur) })
    }

    pub fn get(&self) -> Settings {
        self.cur.lock().unwrap().clone()
    }

    /// Change the named settings (a JSON object with some of the fields) and keep the result.
    pub fn patch(&self, change: &Value) -> Result<Settings, String> {
        let mut cur = self.cur.lock().unwrap();
        let mut v = serde_json::to_value(&*cur).map_err(|e| e.to_string())?;
        let (Some(to), Some(from)) = (v.as_object_mut(), change.as_object()) else {
            return Err("send the settings to change as an object".into());
        };
        for (k, x) in from {
            *to.get_mut(k).ok_or_else(|| format!("there is no setting {k}"))? = x.clone();
        }
        let next: Settings = serde_json::from_value(v).map_err(|e| e.to_string())?;
        next.check()?;
        let mut kept = serde_json::to_value(&next).map_err(|e| e.to_string())?;
        let plain = serde_json::to_value(Settings::default()).map_err(|e| e.to_string())?;
        if let Some(o) = kept.as_object_mut() {
            o.retain(|k, x| *x != plain[k.as_str()]);
        }
        write_atomic(&self.file, serde_json::to_string_pretty(&kept).map_err(|e| e.to_string())?.as_bytes())?;
        *cur = next.clone();
        Ok(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn defaults_are_unlimited_rounds_ten_minutes_and_16_kb() {
        let d = Settings::default();
        assert_eq!((d.tool_rounds, d.subagent_rounds, d.command_timeout_s, d.command_output_kb), (0, 0, 600, 16));
        assert!(d.subagents && !d.subagents_edit && d.read_agents_md && d.system_prompt.is_empty());
        assert_eq!((d.background_after_s, d.command_timeout_max_s, d.output_max()), (30, 3600, 16 << 10));
        assert_eq!(d.search_files, 8);
    }

    #[test]
    fn changes_are_checked_kept_and_read_back_after_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        let store = SettingsStore::load(file.clone()).unwrap();
        assert_eq!(store.get(), Settings::default());
        let s = store
            .patch(&json!({"tool_rounds": 30, "subagents_edit": true, "system_prompt": "Reply in French."}))
            .unwrap();
        assert_eq!((s.tool_rounds, s.subagents_edit), (30, true));
        // a wrong value changes nothing
        assert!(store.patch(&json!({"command_output_kb": 5})).is_err());
        assert!(store.patch(&json!({"search_files": 0})).is_err());
        assert!(store.patch(&json!({"tool_rounds": -1})).is_err());
        assert!(store.patch(&json!({"nonsense": 1})).is_err());
        assert_eq!(store.get().tool_rounds, 30);
        let again = SettingsStore::load(file.clone()).unwrap();
        assert_eq!(again.get(), s);
        // the file names only what the user changed, and a key from another version does not keep the agent from starting
        let mut kept: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(kept, json!({"tool_rounds": 30, "subagents_edit": true, "system_prompt": "Reply in French."}));
        kept["from_another_version"] = json!(1);
        std::fs::write(&file, kept.to_string()).unwrap();
        assert_eq!(SettingsStore::load(file.clone()).unwrap().get(), s);
        store.patch(&json!({"search_files": 32})).unwrap();
        assert_eq!(SettingsStore::load(file).unwrap().get().search_files, 32);
    }
}

use super::*;

/// Only preferences are persisted. Opening a chat, napping and dragging are session state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PetSettings {
    pub enabled: bool,
    pub on_top: bool,
    pub wander: bool,
    pub bubbles: bool,
    pub still: bool,
    pub size: u8,
    pub origin: Option<[i32; 2]>,
}

impl Default for PetSettings {
    fn default() -> Self {
        Self::load(&V::Null)
    }
}

impl PetSettings {
    pub(super) fn load(v: &V) -> Self {
        Self {
            enabled: v["enabled"] == true,
            on_top: v["on_top"] != false,
            wander: v["wander"] == true,
            bubbles: v["bubbles"] != false,
            still: v["still"] == true,
            size: v["size"].as_u64().filter(|n| (1..=3).contains(n)).unwrap_or(2) as u8,
            origin: serde_json::from_value(v["origin"].clone()).ok(),
        }
    }
}

impl State {
    pub fn change_pet(&mut self, change: impl FnOnce(&mut PetSettings)) {
        change(&mut self.buddy.pet);
        let p = self.buddy.pet;
        self.store_choice(
            "desktop_salty",
            json!({
                "enabled":p.enabled, "on_top":p.on_top, "wander":p.wander, "bubbles":p.bubbles,
                "still":p.still, "size":p.size, "origin":p.origin
            }),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_choices_are_independent_and_survive_restart() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("composer.json");
        let mut s = State::default();
        s.load_composer(file.clone());
        assert!(!s.buddy.pet.enabled);
        s.change_pet(|p| {
            p.enabled = true;
            p.origin = Some([-600, 100]);
            p.size = 3;
            p.bubbles = false;
        });
        s.toggle_buddy();
        let mut restored = State::default();
        restored.load_composer(file);
        assert_eq!(restored.buddy.pet, s.buddy.pet);
        assert!(restored.buddy.hidden);
        assert_eq!(PetSettings::load(&json!({"size":99,"origin":[3]})), PetSettings::default());
    }
}

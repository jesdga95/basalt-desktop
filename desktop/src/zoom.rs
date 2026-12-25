//! How large the app draws everything, in percent.
use crate::state::State;
use serde_json::{Value as V, json};

const STEPS: [u32; 9] = [80, 90, 100, 110, 125, 150, 175, 200, 250];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Zoom(pub u32);
impl Default for Zoom {
    fn default() -> Self {
        Self(100)
    }
}
impl Zoom {
    /// A saved zoom; anything but one of the steps is the normal size.
    pub(crate) fn saved(value: &V) -> Self {
        STEPS.into_iter().find(|step| value.as_u64() == Some(u64::from(*step))).map_or_else(Self::default, Self)
    }
    fn larger(self) -> Self {
        STEPS.into_iter().find(|step| *step > self.0).map_or(self, Self)
    }
    fn smaller(self) -> Self {
        STEPS.into_iter().rev().find(|step| *step < self.0).map_or(self, Self)
    }
}

impl State {
    pub fn zoom_in(&mut self) {
        self.set_zoom(self.zoom.larger());
    }
    pub fn zoom_out(&mut self) {
        self.set_zoom(self.zoom.smaller());
    }
    pub fn reset_zoom(&mut self) {
        self.set_zoom(Zoom::default());
    }
    fn set_zoom(&mut self, zoom: Zoom) {
        if self.zoom != zoom {
            self.zoom = zoom;
            self.store_choice("zoom", json!(zoom.0));
        }
        self.notice = format!("Zoom {}%", zoom.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_moves_by_steps_and_is_remembered() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("composer.json");
        let mut s = State::default();
        s.load_composer(file.clone());
        s.zoom_in();
        s.zoom_in();
        let mut again = State::default();
        again.load_composer(file.clone());
        assert_eq!(again.zoom, Zoom(125));
        for _ in 0..STEPS.len() {
            again.zoom_out();
        }
        assert_eq!(again.zoom, Zoom(80));
        for _ in 0..STEPS.len() {
            again.zoom_in();
        }
        assert_eq!(again.zoom, Zoom(250));
        again.reset_zoom();
        assert_eq!(again.zoom, Zoom::default());
    }
    #[test]
    fn an_unknown_saved_zoom_is_the_normal_size() {
        for value in [json!(null), json!(0), json!(5000), json!("150"), json!(-90)] {
            assert_eq!(Zoom::saved(&value), Zoom::default(), "{value}");
        }
    }
}

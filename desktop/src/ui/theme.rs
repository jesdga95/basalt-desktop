use super::{shell::*, *};
use std::{cell::Cell, path::PathBuf, time::Duration};

#[derive(Clone, Copy, Default, PartialEq, Debug)]
enum Theme {
    #[default]
    Basalt,
    Motion,
}

// GPUI builds and paints the desktop on the UI thread, including deferred text and canvas elements.
thread_local! {
    static ACTIVE: Cell<Theme> = const { Cell::new(Theme::Basalt) };
}

impl Theme {
    fn name(self) -> &'static str {
        match self {
            Self::Basalt => "Basalt",
            Self::Motion => "Motion",
        }
    }

    fn color(self, value: u32) -> u32 {
        match self {
            Self::Basalt => value,
            Self::Motion => match value {
                BG | 0x0f1011 => 0x110e16,
                SIDE | 0x121315 => 0x17131e,
                CARD | 0x151a1f => 0x1e1928,
                0x1e1f23 => 0x30263e,
                HOVER => 0x382e46,
                LINE | 0x292a2d | 0x1c1d20 => 0x40364c,
                FG | 0xe9eaec => 0xfaf7f5,
                SOFT | SECOND => 0xbcb9c6,
                MUTED | 0x74777e => 0xa39bad,
                ACCENT => 0xd5baff,
                0xff8a52 | 0xff8645 | 0xff8643 => 0xe5d5ff,
                _ => value,
            },
        }
    }
}

pub(super) fn rgb(value: u32) -> Rgba {
    gpui::rgb(ACTIVE.get().color(value))
}

pub(super) fn rgba(value: u32) -> Rgba {
    gpui::rgba((ACTIVE.get().color(value >> 8) << 8) | (value & 255))
}

#[derive(Default)]
pub(super) struct Appearance {
    path: Option<PathBuf>,
    theme: Theme,
    reduced: bool,
}

impl Appearance {
    pub(super) fn activate(&self) {
        ACTIVE.set(self.theme);
    }

    pub(super) fn load(&mut self, path: PathBuf) -> Result<(), String> {
        self.path = Some(path.clone());
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(format!("Could not read appearance.json: {e}")),
        };
        let saved: V = serde_json::from_slice(&bytes).map_err(|e| format!("Invalid appearance.json: {e}"))?;
        let theme = [Theme::Basalt, Theme::Motion].into_iter().find(|t| saved["theme"] == t.name());
        let (Some(theme), Some(reduced)) = (theme, saved["reduced"].as_bool()) else {
            return Err("Invalid theme or motion setting in appearance.json. Choose a theme in Settings.".into());
        };
        self.theme = theme;
        self.reduced = reduced;
        Ok(())
    }

    fn select(&mut self, theme: Theme, reduced: bool) -> Result<(), String> {
        let path = self.path.as_ref().ok_or("Could not locate the desktop data folder.")?;
        let value = json!({"theme":theme.name(),"reduced":reduced});
        basalt_common::util::write_atomic(path, value.to_string().as_bytes())?;
        self.theme = theme;
        self.reduced = reduced;
        Ok(())
    }

    pub(super) fn settings(&self, cx: &Cx) -> Div {
        let choice = |id: &'static str, face: Div, theme, reduced| {
            face.measure(id, cx).id(id).cursor_pointer().hover(|d| d.bg(rgb(HOVER))).on_click(cx.listener(
                move |ui, _, w, cx| {
                    ui.s.error = ui.appearance.select(theme, reduced).err().unwrap_or_default();
                    ui.sync(w, cx);
                },
            ))
        };
        let mut options = col().gap(px(8.)).child(settings_view::heading("Theme"));
        for theme in [Theme::Basalt, Theme::Motion] {
            let face = row()
                .rounded(px(10.))
                .p(px(14.))
                .gap(px(12.))
                .bg(rgb(CARD))
                .child(div().size(px(18.)).rounded_full().bg(gpui::rgb(theme.color(ACCENT))))
                .child(label(theme.name(), 15., FG).flex_1())
                .when(theme == self.theme, |d| d.child(icon("check").text_color(rgb(ACCENT))));
            options = options.child(choice(theme.name(), face, theme, self.reduced));
        }
        options.when(self.theme == Theme::Motion, |d| {
            let face = row()
                .rounded(px(10.))
                .p(px(14.))
                .justify_between()
                .child(label("Reduce motion", 15., FG))
                .child(toggle_switch(self.reduced, false));
            d.child(choice("reduce-motion", face, self.theme, !self.reduced))
        })
    }

    pub(super) fn backdrop(&self) -> Background {
        match self.theme {
            Theme::Basalt => rgb(0x0f1011).into(),
            Theme::Motion => {
                linear_gradient(112., linear_color_stop(rgb(BG), 0.), linear_color_stop(rgb(0x1d141d), 1.))
            }
        }
    }

    fn animate(&self, active: bool) -> bool {
        self.theme == Theme::Motion && active && !self.reduced && !steps::reduce_motion()
    }

    pub(super) fn greeting(&self, content: Div, window: &Window) -> AnyElement {
        if !self.animate(window.is_window_active()) {
            return content.into_any_element();
        }
        content
            .with_animation("greeting", Animation::new(Duration::from_millis(195)), |d, t| {
                d.opacity(1. - (1. - t).powi(3))
            })
            .into_any_element()
    }

    pub(super) fn composer(&self, streaming: bool, window: &Window) -> Div {
        if self.theme == Theme::Basalt {
            return col().rounded(px(14.)).bg(rgb(CARD));
        }
        let base = div().absolute().inset_0().rounded(px(25.));
        let paint = |d: Div, phase: f32| {
            let shift = 0.18 * (phase * std::f32::consts::TAU).cos();
            d.border_1().border_color(rgba(0xffffff27)).bg(linear_gradient(
                112.,
                linear_color_stop(rgb(CARD), 0.2 + shift),
                linear_color_stop(rgb(0x241820), 0.8 + shift),
            ))
        };
        let layer = if !self.animate(window.is_window_active()) {
            paint(base, 0.).into_any_element()
        } else if streaming {
            base.with_animation("flow", Animation::new(Duration::from_secs(5)).repeat().with_max_fps(24.), paint)
                .into_any_element()
        } else {
            base.with_animation("enter", Animation::new(Duration::from_millis(195)), move |d, t| {
                paint(d, t * 0.5 + 0.5).opacity(0.65 + 0.35 * t)
            })
            .into_any_element()
        };
        col().relative().rounded(px(25.)).child(layer)
    }
}

#[cfg(test)]
mod tests {
    use super::super::window_tests::window;
    use super::{ACCENT, Appearance, Page, RED, Theme, rgb, rgba};
    use gpui::TestAppContext;

    #[test]
    fn missing_invalid_and_unwritable_preferences_keep_the_default() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("appearance.json");
        let mut a = Appearance::default();
        a.load(path.clone()).unwrap();
        assert_eq!(a.theme, Theme::Basalt);
        std::fs::write(&path, r#"{"theme":"unknown","reduced":false}"#).unwrap();
        assert!(a.load(path).is_err());
        a.path = Some(dir.path().to_owned());
        assert!(a.select(Theme::Motion, true).is_err());
        assert_eq!(a.theme, Theme::Basalt);
        assert!(!a.reduced);
    }

    #[test]
    fn motion_preserves_alpha_and_status_colours() {
        let mut a = Appearance { theme: Theme::Motion, ..Default::default() };
        a.activate();
        assert_eq!(rgba(0xff7a3d59), gpui::rgba(0xd5baff59));
        assert_eq!(rgb(RED), gpui::rgb(RED));
        assert!(!a.animate(false));
        a.reduced = true;
        assert!(!a.animate(true));
        Appearance::default().activate();
        assert_eq!(rgb(ACCENT), gpui::rgb(ACCENT));
    }

    #[gpui::test]
    fn settings_switch_live_and_restore_from_disk(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("appearance.json");
        let (view, win) = window(cx, Page::Settings);
        win.update(|_, app| view.update(app, |ui, _| ui.appearance.load(path.clone()).unwrap()));
        for id in ["tab-Appearance", "Motion", "reduce-motion", "Basalt"] {
            let bounds = win.debug_bounds(id).unwrap();
            win.simulate_click(bounds.center(), Default::default());
            win.run_until_parked();
            if id == "tab-Appearance" {
                continue;
            }
            let mut saved = Appearance::default();
            saved.load(path.clone()).unwrap();
            assert_eq!(saved.theme, if id == "Basalt" { Theme::Basalt } else { Theme::Motion });
            assert_eq!(saved.reduced, id != "Motion");
            assert_eq!(win.debug_bounds("reduce-motion").is_some(), id != "Basalt");
        }
    }
}

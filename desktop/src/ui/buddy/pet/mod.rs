//! Desktop Salty shares the main window's state and Agent. Only the sprite redraws on animation ticks.
use super::*;
use basalt_desktop::buddy::PetSettings;
use std::time::Duration;

mod motion;
mod native;
mod quick;
mod settings;
use motion::Pet;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Popup {
    Chat,
    Menu,
}

#[derive(Default)]
pub(in crate::ui) struct Slot {
    main: Option<AnyWindowHandle>,
    sprite: Option<AnyWindowHandle>,
    popup: Option<(Popup, AnyWindowHandle)>,
    launching: bool,
    opening: bool,
    config: Option<(u8, bool)>,
    last_origin: Option<[i32; 2]>,
    fullscreen: bool,
    wayland: bool,
    layer_unavailable: bool,
}

fn close(handle: AnyWindowHandle, cx: &mut App) {
    cx.defer(move |cx| {
        let _ = handle.update(cx, |_, w, _| w.remove_window());
    });
}

impl Slot {
    pub(in crate::ui) fn visible(&self) -> bool {
        self.sprite.is_some() || self.chatting()
    }
    pub(in crate::ui) fn focus(&self, key: &str, focus: FocusHandle, w: &mut Window, cx: &mut Cx) {
        if key.contains("salty")
            && let Some((Popup::Chat, h)) = self.popup
            && h != w.window_handle()
        {
            cx.defer(move |cx| {
                let _ = h.update(cx, |_, w, cx| focus.focus(w, cx));
            });
        } else {
            focus.focus(w, cx);
        }
    }
    pub(in crate::ui) fn chatting(&self) -> bool {
        matches!(self.popup, Some((Popup::Chat, _)))
    }
    fn collapse(&mut self, cx: &mut App) {
        if let Some((_, h)) = self.popup.take() {
            close(h, cx);
        }
    }
}

fn fit(mut origin: Point<Pixels>, dimensions: Size<Pixels>, screen: Bounds<Pixels>) -> Bounds<Pixels> {
    origin.x = origin.x.min(screen.right() - dimensions.width).max(screen.left());
    origin.y = origin.y.min(screen.bottom() - dimensions.height).max(screen.top());
    Bounds::new(origin, dimensions)
}

fn screen_at(at: Point<Pixels>, cx: &App) -> Option<Bounds<Pixels>> {
    cx.displays()
        .into_iter()
        .find(|d| d.bounds().contains(&at))
        .or_else(|| cx.active_display())
        .or_else(|| cx.primary_display())
        .or_else(|| cx.displays().into_iter().next())
        .map(|d| d.visible_bounds())
}

// Wayland has no primary display. At startup the compositor may not yet have
// associated the main window with an output, even when outputs are available.
fn home(
    p: PetSettings,
    preferred: Option<DisplayId>,
    displays: &[(DisplayId, Bounds<Pixels>)],
) -> Option<(DisplayId, Bounds<Pixels>)> {
    let k = f32::from(p.size);
    let dimensions = size(px((88. * k).max(156.)), px(80. * k + 32.));
    let saved = p.origin.map(|[x, y]| point(px(x as f32), px(y as f32)));
    let screen = saved.and_then(|o| {
        displays.iter().find(|(_, area)| area.contains(&(o + point(dimensions.width / 2., dimensions.height / 2.))))
    });
    let (id, area, origin) = if let (Some(&(id, area)), Some(o)) = (screen, saved) {
        (id, area, o)
    } else {
        let &(id, area) = displays.iter().find(|(id, _)| Some(*id) == preferred).or_else(|| displays.first())?;
        (id, area, point(area.right() - dimensions.width - px(24.), area.bottom() - dimensions.height - px(60.)))
    };
    Some((id, fit(origin, dimensions, area)))
}

fn options(bounds: Bounds<Pixels>, pet: bool, top: bool) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        kind: if top { WindowKind::PopUp } else { WindowKind::Normal },
        titlebar: None,
        focus: !pet,
        is_resizable: false,
        is_minimizable: false,
        app_owns_titlebar_drag: true,
        window_background: WindowBackgroundAppearance::Transparent,
        window_decorations: Some(WindowDecorations::Client),
        app_id: Some("com.basaltllm.desktop".into()),
        ..Default::default()
    }
}

impl Desktop {
    pub(in crate::ui) fn sync_pet(&mut self, w: &mut Window, cx: &mut Cx) {
        let slot = &mut self.pet;
        let main = *slot.main.get_or_insert(w.window_handle());
        if w.window_handle() == main {
            slot.fullscreen = w.is_fullscreen();
            #[cfg(target_os = "linux")]
            if self.s.buddy.pet.enabled && slot.sprite.is_none() {
                use raw_window_handle::{HasWindowHandle, RawWindowHandle};
                slot.wayland =
                    HasWindowHandle::window_handle(w).is_ok_and(|h| matches!(h.as_raw(), RawWindowHandle::Wayland(_)));
            }
        }
        let p = self.s.buddy.pet;
        let enabled = p.enabled && self.s.page.shell() && !slot.fullscreen;
        if !enabled || self.s.panel == Panel::Salty && slot.chatting() {
            slot.collapse(cx);
        }
        let key = (p.size, p.on_top);
        if (!enabled || slot.config != Some(key) || slot.last_origin.is_some() && p.origin.is_none())
            && let Some(h) = slot.sprite.take()
        {
            close(h, cx);
        }
        slot.last_origin = p.origin;
        if !enabled || slot.sprite.is_some() || slot.launching {
            return;
        }
        let displays: Vec<_> = cx.displays().into_iter().map(|d| (d.id(), d.visible_bounds())).collect();
        let preferred = w.display(cx).or_else(|| cx.primary_display()).map(|d| d.id());
        let Some((display, bounds)) = home(p, preferred, &displays) else { return };
        slot.config = Some(key);
        slot.launching = true;
        let desktop = cx.entity();
        let pinned = slot.wayland && p.on_top && !slot.layer_unavailable;
        let opts = WindowOptions { display_id: Some(display), ..options(bounds, true, p.on_top && !slot.wayland) };
        #[cfg(target_os = "linux")]
        let opts = if pinned {
            use gpui::layer_shell::{Anchor, KeyboardInteractivity, LayerShellOptions};
            let offset = bounds.origin - cx.find_display(display).map(|d| d.bounds().origin).unwrap_or_default();
            WindowOptions {
                kind: WindowKind::LayerShell(LayerShellOptions {
                    namespace: "desktop-salty".into(),
                    anchor: Anchor::TOP | Anchor::LEFT,
                    margin: Some((offset.y, px(0.), px(0.), offset.x)),
                    keyboard_interactivity: KeyboardInteractivity::None,
                    ..Default::default()
                }),
                ..opts
            }
        } else {
            opts
        };
        let opening = cx.open_window(opts, move |w, cx| {
            w.set_window_title("Desktop Salty");
            cx.new(|cx| Pet::new(desktop, w, cx, pinned.then_some(bounds)))
        });
        cx.spawn(async move |this, cx| {
            let result = opening.await;
            let _ = this.update(cx, |ui, cx| {
                ui.pet.launching = false;
                match result {
                    Ok(h) => {
                        ui.pet.sprite = Some(h.into());
                        ui.refresh_pet(cx);
                    }
                    Err(_) if pinned => {
                        ui.pet.layer_unavailable = true;
                        ui.refresh_pet(cx);
                    }
                    Err(e) => {
                        ui.s.change_pet(|p| p.enabled = false);
                        ui.s.error = format!("Could not show Desktop Salty. {e}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn refresh_pet(&self, cx: &mut Cx) {
        let Some(main) = self.pet.main else { return };
        let owner = cx.entity();
        cx.defer(move |cx| {
            let _ = main.update(cx, |_, w, cx| owner.update(cx, |ui, cx| ui.sync_pet(w, cx)));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{Duration, Page, Panel, ServerTab, fit, json};
    use gpui::{Bounds, Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px, size};

    #[gpui::test]
    fn settings_launch_one_pet_and_right_click_can_hide_it(cx: &mut TestAppContext) {
        let (desktop, main) = crate::ui::window_tests::window(cx, Page::Settings);
        main.update(|w, app| {
            desktop.update(app, |ui, cx| {
                ui.s.server_tab = ServerTab::About;
                ui.sync(w, cx);
            })
        });
        main.run_until_parked();
        let enable = main.debug_bounds("desktop-salty").unwrap().center();
        main.simulate_click(enable, Modifiers::none());
        main.run_until_parked();
        for (name, size) in [("Large", 3), ("Small", 1), ("Medium", 2)] {
            let at = main.debug_bounds(name).unwrap().center();
            main.simulate_click(at, Modifiers::none());
            main.run_until_parked();
            main.update(|_, app| {
                assert_eq!(desktop.read(app).s.buddy.pet.size, size);
                assert_eq!(app.windows().len(), 2);
            });
        }
        let handle = main.update(|_, app| {
            assert_eq!(app.windows().len(), 2);
            desktop.read(app).pet.sprite.unwrap()
        });
        let mut sprite = VisualTestContext::from_window(handle, main);
        let at = point(px(88.), px(120.));
        sprite.simulate_mouse_move(at, None, Modifiers::none());
        sprite.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
        sprite.run_until_parked();
        let h = main.update(|_, app| desktop.read(app).pet.popup.unwrap().1);
        let mut menu = VisualTestContext::from_window(h, main);
        let hide = menu.debug_bounds("Hide Salty").unwrap().center();
        menu.simulate_click(hide, Modifiers::none());
        main.run_until_parked();
        main.update(|_, app| {
            assert!(!desktop.read(app).s.buddy.pet.enabled);
            assert_eq!(app.windows().len(), 1);
        });
    }
    #[gpui::test]
    fn click_type_collapse_reopen_and_hide(cx: &mut TestAppContext) {
        let (desktop, main) = crate::ui::window_tests::window(cx, Page::Chat);
        main.update(|w, app| {
            desktop.update(app, |ui, cx| {
                ui.s.machine = json!({"name":"Studio"});
                ui.s.server = json!({"state":"running"});
                ui.s.frame = json!({"engine":{"model":"tiny"}});
                ui.s.fields.insert("message", "untouched".into());
                ui.s.buddy.pet.enabled = true;
                ui.sync(w, cx);
            })
        });
        main.run_until_parked();
        let handle = main.update(|_, app| desktop.read(app).pet.sprite.unwrap());
        let mut sprite = VisualTestContext::from_window(handle, main);
        let mut open = || {
            sprite.simulate_click(point(px(80.), px(125.)), Modifiers::none());
            sprite.executor().advance_clock(Duration::from_millis(400));
            sprite.run_until_parked();
            let popup = main.update(|_, app| desktop.read(app).pet.popup.unwrap().1);
            VisualTestContext::from_window(popup, main)
        };
        let mut chat = open();
        chat.simulate_keystrokes("h i");
        chat.simulate_keystrokes("escape");
        chat.run_until_parked();
        let mut chat = open();
        chat.update(|_, app| {
            let ui = desktop.read(app);
            assert_eq!(ui.s.field("salty"), "hi");
            assert_eq!(ui.s.field("message"), "untouched");
        });
        chat.simulate_keystrokes("enter");
        main.deactivate_window();
        main.update(|w, app| {
            desktop.update(app, |ui, cx| {
                ui.s.salty.id = "pet-chat".into();
                ui.s.salty.streaming = true;
                ui.s.outbox.clear();
                ui.receive_packet(
                    json!({"event":"agent:event","data":{"type":"turns","chat":"pet-chat","from":0,"len":2,
                "turns":[{"role":"user","content":"hi"},{"role":"assistant","content":"Hello!"}]}}),
                    w,
                    cx,
                );
            })
        });
        main.run_until_parked();
        main.executor().advance_clock(Duration::from_millis(80));
        main.run_until_parked();
        chat.update(|_, app| {
            let ui = desktop.read(app);
            assert!(!ui.frame_pending);
            assert_eq!(ui.s.salty.turns[1]["content"], "Hello!");
        });
        let expand = chat.debug_bounds("expand-salty").unwrap().center();
        chat.simulate_click(expand, Modifiers::none());
        main.run_until_parked();
        main.update(|w, app| {
            desktop.update(app, |ui, cx| {
                assert_eq!(ui.s.panel, Panel::Salty);
                assert!(ui.s.salty.streaming);
                assert!(!ui.pet.chatting());
                assert_eq!(ui.s.field("salty"), "");
                ui.s.buddy.pet.enabled = false;
                ui.sync(w, cx);
            })
        });
        main.run_until_parked();
        main.update(|_, app| assert_eq!(app.windows().len(), 1));
    }

    #[test]
    fn wayland_without_a_primary_display_uses_the_window_output_or_first_available() {
        let left = Bounds::new(point(px(-1920.), px(0.)), size(px(1920.), px(1080.)));
        let right = Bounds::new(point(px(0.), px(0.)), size(px(1280.), px(800.)));
        let outputs = [(1u64.into(), left), (2u64.into(), right)];
        let mut p = super::PetSettings::default();
        let (id, b) = super::home(p, None, &outputs).unwrap();
        assert_eq!(id, outputs[0].0);
        assert!(left.contains(&b.center()));
        let preferred = Some(outputs[1].0);
        assert_eq!(super::home(p, preferred, &outputs).unwrap().0, outputs[1].0);
        p.origin = Some([-500, 300]);
        assert_eq!(super::home(p, preferred, &outputs).unwrap().0, outputs[0].0);
        assert_eq!(super::home(p, None, &outputs[1..]).unwrap().0, outputs[1].0);
    }

    #[test]
    fn keep_popup_on_negative_and_small_monitors() {
        let screen = Bounds::new(point(px(-1200.), px(0.)), size(px(1200.), px(760.)));
        let b = fit(point(px(-50.), px(600.)), size(px(360.), px(420.)), screen);
        assert_eq!(b.right(), px(0.));
        assert_eq!(b.bottom(), px(760.));
        assert_eq!(fit(point(px(-2000.), px(-60.)), b.size, screen).origin, screen.origin);
    }
}

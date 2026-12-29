use super::*;
use async_channel::Sender;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

pub(super) struct Tray {
    hidden: bool,
}
impl Global for Tray {}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Command {
    Show,
    Quit,
}

pub(super) fn start(w: &mut Window, cx: &mut Cx) {
    cx.spawn_in(w, async move |this, cx| {
        let (tx, rx) = async_channel::unbounded();
        // Keep the handle on the UI thread. Only offer Hide once registration succeeds.
        let _icon = match register(tx).await {
            Ok(icon) => icon,
            Err(e) => {
                eprintln!("System tray unavailable: {e}");
                return;
            }
        };
        if this
            .update_in(cx, |_, _, cx| {
                cx.set_global(Tray { hidden: false });
                cx.notify();
            })
            .is_err()
        {
            return;
        }
        while let Ok(command) = rx.recv().await {
            if cx.update(|w, cx| handle(command, w, cx)).is_err() {
                return;
            }
        }
        // The Linux tray host disappeared. Don't strand the user with an invisible window.
        let _ = this.update_in(cx, |_, w, cx| {
            if cx.global::<Tray>().hidden {
                show(w, cx);
            }
            cx.remove_global::<Tray>();
            cx.notify();
        });
    })
    .detach();
}

fn handle(command: Command, w: &mut Window, cx: &mut App) {
    show(w, cx);
    if command == Command::Quit && may_close(w, cx) {
        cx.quit();
    }
}

pub(super) fn hide(w: &mut Window, cx: &mut App) {
    if !cx.has_global::<Tray>() {
        return;
    }
    if let Err(e) = visibility(w, false) {
        eprintln!("Could not hide Basalt: {e}");
        w.minimize_window();
        return;
    }
    cx.global_mut::<Tray>().hidden = true;
}

pub(super) fn show(w: &mut Window, cx: &mut App) {
    if cx.try_global::<Tray>().is_some_and(|tray| tray.hidden) {
        match visibility(w, true) {
            Ok(()) => cx.global_mut::<Tray>().hidden = false,
            Err(e) => eprintln!("Could not restore Basalt: {e}"),
        }
    }
    cx.activate(true);
    w.activate_window();
}

#[cfg(target_os = "linux")]
fn map_x11(id: u32, visible: bool) -> anyhow::Result<()> {
    use x11rb::protocol::xproto::ConnectionExt;
    let (conn, _) = x11rb::connect(None)?;
    if visible { conn.map_window(id)? } else { conn.unmap_window(id)? }.check()?;
    Ok(())
}

fn visibility(w: &Window, visible: bool) -> anyhow::Result<()> {
    match HasWindowHandle::window_handle(w)?.as_raw() {
        #[cfg(target_os = "linux")]
        RawWindowHandle::Xcb(x) => map_x11(x.window.get(), visible)?,
        #[cfg(target_os = "linux")]
        RawWindowHandle::Wayland(_) => {
            // Wayland leaves taskbar visibility to the compositor.
            if !visible {
                w.minimize_window();
            }
        }
        #[cfg(windows)]
        RawWindowHandle::Win32(win) => {
            use windows_sys::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOW, ShowWindow};
            // Borrowed HWND of the live GPUI window on its owning thread.
            unsafe {
                ShowWindow(win.hwnd.get() as _, if visible { SW_SHOW } else { SW_HIDE });
            }
        }
        #[cfg(target_os = "macos")]
        RawWindowHandle::AppKit(mac) => {
            // GPUI's activate_window orders the window back to the front.
            if !visible {
                // The content view is borrowed from the live GPUI window on the main thread.
                let view = unsafe { mac.ns_view.cast::<objc2_app_kit::NSView>().as_ref() };
                view.window().ok_or_else(|| anyhow::anyhow!("Missing main window"))?.orderOut(None);
            }
        }
        _ => anyhow::bail!("Unsupported window system"),
    }
    Ok(())
}

fn icon() -> anyhow::Result<image::RgbaImage> {
    Ok(image::load_from_memory(include_bytes!("../../assets/app-icon/icons/32x32.png"))?.into_rgba8())
}

#[cfg(target_os = "linux")]
struct Item(Sender<Command>, ksni::Icon);

#[cfg(target_os = "linux")]
async fn register(tx: Sender<Command>) -> anyhow::Result<ksni::Handle<Item>> {
    use ksni::TrayMethods;
    let mut image = icon()?;
    for pixel in image.pixels_mut() {
        pixel.0.rotate_right(1); // StatusNotifierItem expects ARGB in network order.
    }
    let icon = ksni::Icon { width: image.width() as i32, height: image.height() as i32, data: image.into_raw() };
    Ok(Item(tx, icon).spawn().await?)
}

#[cfg(target_os = "linux")]
impl ksni::Tray for Item {
    fn id(&self) -> String {
        "com.basaltllm.desktop".into()
    }
    fn title(&self) -> String {
        "Basalt".into()
    }
    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        vec![self.1.clone()]
    }
    fn activate(&mut self, _: i32, _: i32) {
        let _ = self.0.try_send(Command::Show);
    }
    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        [("Open Basalt", Command::Show), ("Quit Basalt", Command::Quit)]
            .into_iter()
            .map(|(label, command)| {
                ksni::menu::StandardItem {
                    label: label.into(),
                    activate: Box::new(move |item: &mut Self| {
                        let _ = item.0.try_send(command);
                    }),
                    ..Default::default()
                }
                .into()
            })
            .collect()
    }
    fn watcher_offline(&self, _: ksni::OfflineReason) -> bool {
        self.0.close();
        false
    }
}

#[cfg(any(windows, target_os = "macos"))]
async fn register(tx: Sender<Command>) -> anyhow::Result<tray_icon::TrayIcon> {
    use tray_icon::{
        Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent,
        menu::{Menu, MenuEvent, MenuItem},
    };
    let image = icon()?;
    let (width, height) = image.dimensions();
    let open = MenuItem::with_id("open", "Open Basalt", true, None);
    let quit = MenuItem::with_id("quit", "Quit Basalt", true, None);
    let tray = TrayIconBuilder::new()
        .with_icon(Icon::from_rgba(image.into_raw(), width, height)?)
        .with_tooltip("Basalt")
        .with_menu(Box::new(Menu::with_items(&[&open, &quit])?))
        .with_menu_on_left_click(false)
        .build()?;
    let menu_tx = tx.clone();
    MenuEvent::set_event_handler(Some(Arc::new(move |event| {
        let command = match event.id.0.as_str() {
            "open" => Command::Show,
            "quit" => Command::Quit,
            _ => return,
        };
        let _ = menu_tx.try_send(command);
    })));
    TrayIconEvent::set_event_handler(Some(move |event| {
        if matches!(event, TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. }) {
            let _ = tx.try_send(Command::Show);
        }
    }));
    Ok(tray)
}

#[cfg(test)]
mod tests {
    use super::{Closing, Command, Page, Tray, handle, json, window_tests};
    #[cfg(target_os = "linux")]
    use super::{Item, icon};
    use gpui::TestAppContext;

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "run under xvfb-run without a window manager"]
    fn x11_restores_the_same_window() -> anyhow::Result<()> {
        use x11rb::{
            connection::Connection,
            protocol::xproto::{ConnectionExt, MapState, WindowClass},
        };
        let (conn, screen) = x11rb::connect(None)?;
        let id = conn.generate_id()?;
        let root = conn.setup().roots[screen].root;
        conn.create_window(0, id, root, 0, 0, 64, 64, 0, WindowClass::INPUT_OUTPUT, 0, &Default::default())?.check()?;
        conn.map_window(id)?.check()?;
        super::map_x11(id, false)?;
        assert_eq!(conn.get_window_attributes(id)?.reply()?.map_state, MapState::UNMAPPED);
        super::map_x11(id, true)?;
        assert_eq!(conn.get_window_attributes(id)?.reply()?.map_state, MapState::VIEWABLE);
        Ok(())
    }

    #[gpui::test]
    fn tray_control_requires_registration_and_quit_checks_jobs(cx: &mut TestAppContext) {
        let (view, win) = window_tests::window(cx, Page::Models);
        assert!(win.debug_bounds("minimize-to-tray").is_none());
        win.update(|w, app| {
            app.set_global(Closing(view.downgrade()));
            app.set_global(Tray { hidden: false });
            view.update(app, |ui, cx| {
                ui.s.agent_event(&json!({"type":"jobs","chat":"other","jobs":[{"id":"run-1","command":"build"}]}));
                ui.sync(w, cx);
            });
        });
        win.run_until_parked();
        assert!(win.debug_bounds("minimize-to-tray").is_some());
        win.update(|w, app| {
            handle(Command::Show, w, app);
            assert!(view.read(app).s.modal.is_none());
            handle(Command::Quit, w, app);
            assert_eq!(view.read(app).s.modal.as_deref(), Some(basalt_desktop::jobs::QUIT));
        });
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_activation_menu_and_watcher_loss() {
        use ksni::Tray as _;
        let (tx, rx) = async_channel::unbounded();
        let mut item = Item(tx, ksni::Icon { width: 32, height: 32, data: icon().unwrap().into_raw() });
        item.activate(0, 0);
        assert_eq!(rx.try_recv(), Ok(Command::Show));
        for entry in item.menu() {
            let ksni::MenuItem::Standard(button) = entry else { panic!("expected menu action") };
            (button.activate)(&mut item);
        }
        assert_eq!(rx.try_recv(), Ok(Command::Show));
        assert_eq!(rx.try_recv(), Ok(Command::Quit));
        assert!(!item.watcher_offline(ksni::OfflineReason::No));
        assert!(rx.is_closed());
    }
}

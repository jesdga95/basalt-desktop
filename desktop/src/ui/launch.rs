//! Opening the window: what the app sets up before it, and what it says when there is no screen to open it on.
use super::*;
use std::borrow::Cow;

pub(crate) fn default_window_size() -> Size<Pixels> {
    size(gpui::px(1280.), gpui::px(800.))
}
pub(super) fn main_titlebar() -> TitlebarOptions {
    TitlebarOptions {
        title: Some("Basalt".into()),
        // On Windows the transparent title bar also hides the native caption buttons: `caption` draws them.
        appears_transparent: true,
        traffic_light_position: Some(zoom::window_buttons()),
    }
}
pub(crate) fn run(raises: Option<async_channel::Receiver<basalt_desktop::host::Raise>>) {
    #[cfg(target_os = "linux")]
    basalt_desktop::launcher::check_at_startup();
    launch(default_window_size(), true, move |window, cx| {
        // a second start of Basalt asks for this window
        if let Some(raises) = raises {
            cx.spawn_in(window, async move |_, cx| {
                while let Ok(raise) = raises.recv().await {
                    let shown = cx.update(|window, cx| {
                        cx.activate(true);
                        window.activate_window();
                    });
                    if shown.is_err() {
                        return;
                    }
                    raise.done();
                }
            })
            .detach();
        }
        Desktop::new(window, cx)
    })
}
/// The window of a start that found another Basalt open which does not answer. It starts no session.
pub(crate) fn still_open() {
    launch(default_window_size(), true, |window, cx| {
        let mut ui = Desktop::build(window, cx);
        ui.s.page = Page::StillOpen;
        ui
    })
}
pub(crate) fn launch(
    dimensions: Size<Pixels>,
    activate: bool,
    build: impl FnOnce(&mut Window, &mut Cx) -> Desktop + 'static,
) {
    gpui_platform::application().with_assets(Icons).run(move |cx: &mut App| {
        input::bindings(cx);
        select::bindings(cx);
        #[cfg(target_os = "macos")]
        {
            menus::install(cx);
            cx.set_menus(menus::bar());
        }
        cx.set_cursor_hide_mode(CursorHideMode::Never);
        // Colour-fringed (subpixel) text is the default on Windows and Linux; Basalt is drawn in greyscale everywhere.
        cx.set_text_rendering_mode(TextRenderingMode::Grayscale);

        cx.text_system()
            .add_fonts(vec![
                Cow::Borrowed(include_bytes!("../../assets/geist.ttf")),
                Cow::Borrowed(include_bytes!("../../assets/geist-mono.ttf")),
                Cow::Borrowed(include_bytes!("../../assets/display.ttf")),
                Cow::Borrowed(include_bytes!("../../assets/medium.ttf")),
                Cow::Borrowed(include_bytes!("../../assets/semibold.ttf")),
            ])
            .expect("Embedded Geist fonts");

        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit()
            }
        })
        .detach();
        let bounds = Bounds::centered(None, dimensions, cx);
        let window = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(gpui::px(960.), gpui::px(640.))),
                titlebar: Some(main_titlebar()),
                // Battery saving modes would otherwise halve the frame rate; the display's own rate is the limit.
                low_power_frame_interval: None,
                // Compositors draw the frame where they can; GPUI reports a client frame where they cannot (GNOME).
                #[cfg(target_os = "linux")]
                window_decorations: Some(WindowDecorations::Server),
                // The Wayland app_id and X11 WM_CLASS, which docks match to com.basaltllm.desktop.desktop for the
                // name and icon. It is the macOS bundle identifier too.
                #[cfg(target_os = "linux")]
                app_id: Some("com.basaltllm.desktop".into()),
                ..Default::default()
            },
            |window, cx| {
                let desktop = cx.new(|cx| build(window, cx));
                cx.new(|cx| buddy::Root::new(desktop, window, cx))
            },
        );
        cx.spawn(async move |cx| {
            if let Err(e) = window.await {
                eprintln!("{}", no_window(&e.to_string()));
                std::process::exit(1);
            }
            if activate {
                cx.update(|cx| cx.activate(true));
            }
        })
        .detach();
    });
}
/// What the person reads when Basalt cannot open its window, which is nearly always a session without a screen
/// (SSH without a display, a service, a container). The cause follows in brackets.
fn no_window(cause: &str) -> String {
    format!(
        "Basalt needs a graphical desktop to open its window, and this session has none. Start it from the \
         desktop of the computer, not from a remote shell or a service. ({cause})"
    )
}
struct Icons;
impl AssetSource for Icons {
    fn list(&self, _: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(vec![])
    }
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        let data: Option<&'static str> = include!(concat!(env!("OUT_DIR"), "/icons.rs"));
        Ok(data.map(|s| Cow::Borrowed(s.as_bytes())))
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn a_missing_screen_is_explained_and_keeps_the_cause() {
        let text = super::no_window("cannot open windows while headless");
        assert!(text.starts_with("Basalt needs a graphical desktop"), "{text}");
        assert!(text.ends_with("(cannot open windows while headless)"), "{text}");
    }
}

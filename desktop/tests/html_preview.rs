//! An open HTML file that is edited while the app is zoomed: the same view shows the new page at the same size.
#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    use basalt_desktop::web_preview::Preview;
    use objc2::{MainThreadMarker, MainThreadOnly, rc::Retained};
    use objc2_app_kit::{NSApplication, NSBackingStoreType, NSView, NSWindow, NSWindowStyleMask};
    use objc2_foundation::{NSDate, NSPoint, NSRect, NSRunLoop, NSSize};
    use std::{
        ptr::NonNull,
        sync::{Arc, Mutex},
        time::Instant,
    };
    use wry::{
        Rect, WebViewExtMacOS,
        dpi::{LogicalPosition, LogicalSize},
        raw_window_handle::{AppKitWindowHandle, HandleError, HasWindowHandle, RawWindowHandle, WindowHandle},
    };

    struct Content(Retained<NSView>);
    impl HasWindowHandle for Content {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            let handle = AppKitWindowHandle::new(NonNull::from(&*self.0).cast());
            // SAFETY: the view lives as long as the handle that borrows it.
            Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::AppKit(handle)) })
        }
    }

    let main = MainThreadMarker::new().unwrap();
    let _app = NSApplication::sharedApplication(main);
    let frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(800., 600.));
    // SAFETY: a plain window that is never put on screen and that this function owns.
    let window = unsafe {
        let window = NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(main),
            frame,
            NSWindowStyleMask::Borderless,
            NSBackingStoreType::Buffered,
            false,
        );
        window.setReleasedWhenClosed(false);
        window
    };
    let content = Content(window.contentView().unwrap());
    let bounds = || Rect { position: LogicalPosition::new(0., 0.).into(), size: LogicalSize::new(500., 400.).into() };

    // How wide the page that holds `text` finds its window, once it is there.
    let width = |preview: &Preview, text: &str| -> f64 {
        let start = Instant::now();
        let answer = Arc::new(Mutex::new(String::new()));
        let script =
            format!("document.querySelector('iframe')?.srcdoc.includes({text:?}) ? String(window.innerWidth) : ''");
        while start.elapsed().as_secs() < 20 {
            let said = answer.clone();
            let view = preview.view.as_ref().unwrap();
            view.evaluate_script_with_callback(&script, move |v| *said.lock().unwrap() = v).unwrap();
            NSRunLoop::currentRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.05));
            if let Ok(width) = answer.lock().unwrap().trim_matches('"').parse() {
                return width;
            }
        }
        panic!("the page with {text:?} did not load");
    };
    let mut preview = Preview::default();
    preview.show(&content, Some((1, "<p>before</p>")), bounds(), 1.25).unwrap();
    assert_eq!(width(&preview, "before"), 400.);
    let view = Retained::as_ptr(&preview.view.as_ref().unwrap().webview());

    preview.show(&content, Some((2, "<p>after</p>")), bounds(), 1.25).unwrap();
    assert_eq!(width(&preview, "after"), 400., "the edited page has the size of the one before it");
    assert_eq!(Retained::as_ptr(&preview.view.as_ref().unwrap().webview()), view, "in the same view");
    assert_eq!(preview.key, Some(2));

    preview.show(&content, None, bounds(), 1.).unwrap();
    assert_eq!(width(&preview, "after"), 500., "and it follows the next zoom");
}

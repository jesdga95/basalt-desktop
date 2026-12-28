//! GPUI owns the window. Native calls are limited to moving it without activation
//! and making the transparent space around the sprite pass pointer events through.
use super::*;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

pub(super) struct Native {
    #[cfg(target_os = "linux")]
    x: Option<(x11rb::rust_connection::RustConnection, u32)>,
}

impl Native {
    pub fn new(_w: &Window) -> Self {
        #[cfg(target_os = "linux")]
        let x = HasWindowHandle::window_handle(_w).ok().and_then(|h| {
            let RawWindowHandle::Xcb(x) = h.as_raw() else { return None };
            x11rb::connect(None).ok().map(|(conn, _)| (conn, x.window.get()))
        });
        Self {
            #[cfg(target_os = "linux")]
            x,
        }
    }

    pub fn move_to(&self, w: &Window, origin: Point<Pixels>) -> bool {
        #[cfg(not(target_os = "macos"))]
        let (x, y) = (
            (f32::from(origin.x) * w.scale_factor()).round() as i32,
            (f32::from(origin.y) * w.scale_factor()).round() as i32,
        );
        #[cfg(target_os = "linux")]
        if let Some((conn, id)) = &self.x {
            use x11rb::{
                connection::Connection,
                protocol::xproto::{ConfigureWindowAux, ConnectionExt},
            };
            return conn.configure_window(*id, &ConfigureWindowAux::new().x(x).y(y)).is_ok() && conn.flush().is_ok();
        }
        #[cfg(windows)]
        if let Ok(h) = HasWindowHandle::window_handle(w)
            && let RawWindowHandle::Win32(win) = h.as_raw()
        {
            use windows_sys::Win32::UI::WindowsAndMessaging::*;
            // The HWND is borrowed from this live GPUI window on the UI thread.
            return unsafe {
                SetWindowPos(
                    win.hwnd.get() as _,
                    std::ptr::null_mut(),
                    x,
                    y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
                ) != 0
            };
        }
        #[cfg(target_os = "macos")]
        if let Ok(h) = HasWindowHandle::window_handle(w)
            && let RawWindowHandle::AppKit(mac) = h.as_raw()
        {
            // GPUI's content view lives as long as the borrowed window handle.
            let view = unsafe { mac.ns_view.cast::<objc2_app_kit::NSView>().as_ref() };
            if let Some(window) = view.window() {
                let delta = origin - w.bounds().origin;
                let mut location = window.frame().origin;
                location.x += f64::from(f32::from(delta.x));
                location.y -= f64::from(f32::from(delta.y));
                window.setFrameOrigin(location);
                return true;
            }
        }
        false
    }

    pub fn shape(&self, w: &Window, art: &[sprites::Block], brush: &Brush, _bubble: bool) {
        let rectangles = art.iter().map(|b| {
            (
                brush.at.0 + brush.k * i32::from(b.x),
                brush.at.1 + brush.k * i32::from(b.y),
                brush.k * i32::from(b.w),
                brush.k * i32::from(b.h),
            )
        });
        #[cfg(target_os = "linux")]
        if let Some((conn, id)) = &self.x {
            use x11rb::{
                connection::Connection,
                protocol::{
                    shape::{ConnectionExt, SK, SO},
                    xproto::{ClipOrdering, Rectangle},
                },
            };
            let rects: Vec<_> = rectangles
                .map(|(x, y, width, height)| Rectangle {
                    x: x as i16,
                    y: y as i16,
                    width: width as u16,
                    height: height as u16,
                })
                .collect();
            let _ = conn.shape_rectangles(SO::SET, SK::INPUT, ClipOrdering::UNSORTED, *id, 0, 0, &rects);
            let _ = conn.flush();
        } else {
            let logical = |v: i32| px(v as f32 / w.scale_factor());
            let region: Vec<_> = rectangles
                .map(|(x, y, a, b)| Bounds::new(point(logical(x), logical(y)), size(logical(a), logical(b))))
                .collect();
            w.set_input_region(Some(&region));
        }
        #[cfg(windows)]
        if let Ok(h) = HasWindowHandle::window_handle(w)
            && let RawWindowHandle::Win32(win) = h.as_raw()
        {
            use windows_sys::Win32::Graphics::Gdi::*;
            // SetWindowRgn transfers ownership only on success. Include the activity label
            // because Windows clips both painting and hit testing to this region.
            unsafe {
                let width = (f32::from(w.viewport_size().width) * w.scale_factor()) as i32;
                let height = if _bubble { (34. * w.scale_factor()).ceil() as i32 } else { 0 };
                let region = CreateRectRgn(0, 0, width, height);
                if region.is_null() {
                    return;
                }
                for (x, y, a, b) in rectangles {
                    let r = CreateRectRgn(x, y, x + a, y + b);
                    if !r.is_null() {
                        CombineRgn(region, region, r, RGN_OR);
                        DeleteObject(r);
                    }
                }
                if SetWindowRgn(win.hwnd.get() as _, region, 1) == 0 {
                    DeleteObject(region);
                }
            }
        }
        #[cfg(target_os = "macos")]
        if let Ok(h) = HasWindowHandle::window_handle(w)
            && let RawWindowHandle::AppKit(mac) = h.as_raw()
        {
            // The view and its window are borrowed only during this render on the UI thread.
            let view = unsafe { mac.ns_view.cast::<objc2_app_kit::NSView>().as_ref() };
            if let Some(window) = view.window() {
                let p = window.mouseLocationOutsideOfEventStream();
                let x = (p.x as f32 * w.scale_factor()) as i32;
                let y = ((f32::from(w.viewport_size().height) - p.y as f32) * w.scale_factor()) as i32;
                let mut rectangles = rectangles;
                let inside = rectangles.any(|(l, t, a, b)| x >= l && x < l + a && y >= t && y < t + b);
                window.setIgnoresMouseEvents(!inside);
            }
        }
    }
}

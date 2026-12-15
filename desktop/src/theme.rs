//! The app's colours and fonts, from `app/static/app.css`: solid near-black surfaces, no dividing lines, one
//! orange accent, green and red for added and removed lines.

use gpui::Rgba;

pub const fn rgb(v: u32) -> Rgba {
    Rgba {
        r: ((v >> 16) & 0xff) as f32 / 255.0,
        g: ((v >> 8) & 0xff) as f32 / 255.0,
        b: (v & 0xff) as f32 / 255.0,
        a: 1.0,
    }
}

pub const BG: Rgba = rgb(0x0f1011);
pub const SIDE: Rgba = rgb(0x141517);
pub const CARD: Rgba = rgb(0x18191c);
pub const CARD2: Rgba = rgb(0x1e1f23);
pub const HOVER: Rgba = rgb(0x26272c);
pub const TERM: Rgba = rgb(0x121315);
pub const FG: Rgba = rgb(0xe9eaec);
pub const FG2: Rgba = rgb(0x9c9fa6);
pub const FG3: Rgba = rgb(0x74777e);
pub const ICON: Rgba = rgb(0x5f6268);
pub const ACCENT: Rgba = rgb(0xff7a3d);
pub const ADD: Rgba = rgb(0x7fbf8e);
pub const DEL: Rgba = rgb(0xe0786c);
pub const WARN: Rgba = rgb(0xd9a35a);

pub const SANS: &str = "Geist";
pub const MONO: &str = "Geist Mono";

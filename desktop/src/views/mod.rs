//! The pages: first run, chat, models, engine, machines, settings, and the right panel (files, changes, Salty).
//! Each renders from the app state the service fills; buttons send commands and the answers come back as
//! messages. Helpers shared by pages live here.

pub mod bench;
pub mod chat;
pub mod engine;
pub mod first;
pub mod machines;
pub mod models;
pub mod panels;
pub mod settings;

use gpui::{div, px, InteractiveElement, IntoElement, ParentElement, SharedString, StatefulInteractiveElement, Styled};
use serde_json::Value;

use crate::theme;

/// A primary-looking button: card background, accent when it is the one action to take.
pub fn btn(id: &str, label: impl Into<SharedString>) -> gpui::Stateful<gpui::Div> {
    div()
        .id(SharedString::from(id.to_string()))
        .px(px(14.0))
        .py(px(8.0))
        .rounded_lg()
        .bg(theme::CARD2)
        .text_size(px(14.0))
        .cursor_pointer()
        .hover(|d| d.bg(theme::HOVER))
        .child(label.into())
}

/// A quiet button beside others.
pub fn quiet_btn(id: &str, label: impl Into<SharedString>) -> gpui::Stateful<gpui::Div> {
    div()
        .id(SharedString::from(id.to_string()))
        .px(px(10.0))
        .py(px(6.0))
        .rounded_md()
        .text_size(px(13.0))
        .text_color(theme::FG2)
        .cursor_pointer()
        .hover(|d| d.bg(theme::CARD).text_color(theme::FG))
        .child(label.into())
}

pub fn primary_btn(id: &str, label: impl Into<SharedString>) -> gpui::Stateful<gpui::Div> {
    div()
        .id(SharedString::from(id.to_string()))
        .px(px(16.0))
        .py(px(9.0))
        .rounded_lg()
        .bg(theme::ACCENT)
        .text_color(theme::BG)
        .text_size(px(14.0))
        .cursor_pointer()
        .hover(|d| d.opacity(0.85))
        .child(label.into())
}

pub fn heading(text: impl Into<String>) -> impl IntoElement {
    div().text_size(px(20.0)).pb(px(4.0)).child(text.into())
}

pub fn note(text: impl Into<String>) -> impl IntoElement {
    div().text_size(px(14.0)).text_color(theme::FG2).child(text.into())
}

pub fn kv_row(key: &str, value: &Value) -> impl IntoElement {
    div()
        .flex()
        .gap_3()
        .py(px(3.0))
        .child(div().w(px(180.0)).flex_none().text_color(theme::FG3).text_size(px(13.0)).child(key.to_string()))
        .child(div().flex_1().min_w(px(0.0)).text_size(px(13.0)).child(short_json(value)))
}

pub fn short_json(v: &Value) -> String {
    match v {
        Value::Null => "—".to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => {
            if let Some(f) = n.as_f64() {
                if f.fract() == 0.0 && f.abs() < 1e15 {
                    format!("{}", f as i64)
                } else {
                    format!("{f:.4}").trim_end_matches('0').trim_end_matches('.').to_string()
                }
            } else {
                n.to_string()
            }
        }
        Value::String(s) => s.clone(),
        Value::Array(a) => format!("[{} items]", a.len()),
        Value::Object(o) => format!("{{{} keys}}", o.len()),
    }
}

pub fn fmt_bytes(n: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KiB", "MiB", "GiB", "TiB", "PiB"];
    let mut v = n as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 {
        format!("{n} B")
    } else {
        format!("{v:.1} {}", UNITS[u])
    }
}

pub fn fmt_ms(ms: f64) -> String {
    if ms <= 0.0 {
        return String::new();
    }
    let secs = (std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as f64)
        .unwrap_or(0.0)
        - ms)
        / 1000.0;
    if secs < 60.0 {
        "just now".into()
    } else if secs < 3600.0 {
        format!("{} min ago", (secs / 60.0) as i64)
    } else if secs < 86_400.0 {
        format!("{} h ago", (secs / 3600.0) as i64)
    } else {
        format!("{} d ago", (secs / 86_400.0) as i64)
    }
}

/// A unified diff as coloured mono lines: additions green, removals red, hunks dimmed.
pub fn diff_view(diff: &str) -> impl IntoElement {
    let mut col = div().flex().flex_col().bg(theme::TERM).rounded_lg().px(px(12.0)).py(px(8.0)).overflow_hidden();
    for line in diff.lines() {
        let (color, text) = if line.starts_with("+++") || line.starts_with("---") {
            (theme::FG2, line.to_string())
        } else if line.starts_with('+') {
            (theme::ADD, line.to_string())
        } else if line.starts_with('-') {
            (theme::DEL, line.to_string())
        } else if line.starts_with('@') {
            (theme::FG3, line.to_string())
        } else {
            (theme::FG2, line.to_string())
        };
        col = col.child(
            div()
                .text_size(px(12.0))
                .font_family(theme::MONO)
                .text_color(color)
                .whitespace_nowrap()
                .child(if text.is_empty() { " ".to_string() } else { text }),
        );
    }
    col
}

/// A scrollable page column with the app's page padding.
pub fn page_scroll(id: &'static str) -> gpui::Stateful<gpui::Div> {
    div().id(id).flex_1().min_h(px(0.0)).overflow_y_scroll().px(px(24.0)).py(px(20.0)).flex().flex_col().gap_3()
}

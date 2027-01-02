// Only the outer document belongs to the view. Project scripts run in an opaque, script-only frame. A page without a
// background is white, as in a browser, but only once it is there: before that, white would flash in a dark window.
use wry::{NewWindowResponse, Rect, WebView, WebViewBuilder, raw_window_handle::HasWindowHandle};
const POLICY: &str = "default-src 'none'; frame-src about:; base-uri 'none'; form-action 'none'; connect-src 'none'; img-src data: blob:; style-src 'unsafe-inline'; script-src 'unsafe-inline'; font-src data:; media-src data: blob:";
pub fn document(source: &str) -> String {
    let escaped = source.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;").replace('>', "&gt;");
    format!(
        r#"<!doctype html><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="{POLICY}"><meta name="referrer" content="no-referrer"><style>body{{margin:0;background:#141517}}iframe{{display:block;border:0;border-radius:8px;width:100%;height:100vh}}</style><iframe onload="this.style.background='white'" sandbox="allow-scripts" allow="camera 'none'; microphone 'none'; geolocation 'none'; clipboard-read 'none'; clipboard-write 'none'" srcdoc="{escaped}"></iframe>"#
    )
}
fn allowed(url: String) -> bool {
    matches!(url.as_str(), "about:blank" | "about:srcdoc")
}
/// The page on screen.
#[derive(Default)]
pub struct Preview {
    pub view: Option<WebView>,
    pub key: Option<u64>,
    /// The zoom the page is shown at.
    zoom: f32,
}
impl Preview {
    /// Shows the page at `bounds`, which are the window's pixels. A `page` is one to load, with its key; an edited one
    /// loads in the view that is there.
    pub fn show(
        &mut self,
        window: &impl HasWindowHandle,
        page: Option<(u64, &str)>,
        bounds: Rect,
        zoom: f32,
    ) -> wry::Result<()> {
        match (&self.view, page) {
            (Some(view), page) => {
                if let Some((_, body)) = page {
                    // the page before it stays in view until the new one draws
                    view.load_html(&document(body))?;
                }
                view.set_bounds(bounds)?;
            }
            (None, Some((_, body))) => {
                self.view = Some(builder(body).with_bounds(bounds).build_as_child(window)?);
            }
            (None, None) => return Ok(()),
        }
        if let Some((key, _)) = page {
            self.key = Some(key);
        }
        // the page is a system view and does not follow the app's own lengths
        if let Some(view) = &self.view
            && self.zoom != zoom
        {
            view.zoom(f64::from(zoom))?;
            self.zoom = zoom;
        }
        Ok(())
    }
}
fn builder(source: &str) -> WebViewBuilder<'static> {
    WebViewBuilder::new()
        .with_incognito(true)
        .with_devtools(false)
        .with_clipboard(false)
        .with_autoplay(false)
        .with_focused(false)
        .with_back_forward_navigation_gestures(false)
        .with_navigation_handler(allowed)
        .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
        .with_download_started_handler(|_, _| false)
        .with_html(document(source))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn page_markup_cannot_change_the_wrapper() {
        let doc = document(r#""></iframe><script>test()</script>&quot;"#);
        assert_eq!(doc.matches("</iframe>").count(), 1);
        assert!(!doc.contains("<script>"));
        assert!(doc.contains("&amp;quot;"));
        assert!(doc.contains("sandbox=\"allow-scripts\""));
        assert!(doc.contains("connect-src 'none'"));
        assert!(!doc.contains("allow-same-origin"));
    }
    #[test]
    fn only_the_two_internal_loads_are_allowed() {
        assert!(allowed("about:srcdoc".into()));
        for url in ["https://example.com", "file:///example", "data:text/html,test", "about:blank?test", "blob:test"] {
            assert!(!allowed(url.into()));
        }
    }
}

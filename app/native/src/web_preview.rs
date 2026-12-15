// Only the outer document belongs to the view. Project scripts run in an opaque, script-only frame.
use wry::{NewWindowResponse, WebViewBuilder};
const POLICY: &str = "default-src 'none'; frame-src about:; base-uri 'none'; form-action 'none'; connect-src 'none'; img-src data: blob:; style-src 'unsafe-inline'; script-src 'unsafe-inline'; font-src data:; media-src data: blob:";
fn document(source: &str) -> String {
    let escaped = source.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;").replace('>', "&gt;");
    format!(
        r#"<!doctype html><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="{POLICY}"><meta name="referrer" content="no-referrer"><style>body{{margin:0;background:#141517}}iframe{{display:block;border:0;border-radius:8px;background:white;width:100%;height:100vh}}</style><iframe sandbox="allow-scripts" allow="camera 'none'; microphone 'none'; geolocation 'none'; clipboard-read 'none'; clipboard-write 'none'" srcdoc="{escaped}"></iframe>"#
    )
}
fn allowed(url: String) -> bool {
    matches!(url.as_str(), "about:blank" | "about:srcdoc")
}
pub fn builder(source: &str) -> WebViewBuilder<'static> {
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

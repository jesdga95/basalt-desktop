// Project resources are resolved before WebKit sees the document. The page has no file or network bridge.
use crate::state::*;
use lol_html::{RewriteStrSettings, element, html_content::ContentType, rewrite_str};
use regex::{Captures, Regex};
use serde_json::Value as V;
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};

const LIMIT: usize = 32 * 1024 * 1024;
const FILES: usize = 256;
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Css,
    Script,
    Image,
}
type Resource = (Kind, String);
#[derive(Default)]
struct Assets {
    pending: BTreeSet<Resource>,
    loaded: BTreeMap<Resource, String>,
    missing: usize,
    bytes: usize,
    expanded: usize,
    over: bool,
}
pub fn page(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("html") || ext.eq_ignore_ascii_case("htm"))
}
fn relative(file: &str, reference: &str) -> Option<String> {
    let raw = reference.trim().split(['?', '#']).next()?;
    let decoded = urlencoding::decode(raw).ok()?;
    if decoded.is_empty() || decoded.starts_with('/') || decoded.contains(['\\', ':', '\0']) {
        return None;
    }
    let mut pieces: Vec<_> = file.split('/').collect();
    pieces.pop();
    for part in decoded.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                pieces.pop()?;
            }
            p => pieces.push(p),
        }
    }
    (!pieces.is_empty()).then(|| pieces.join("/"))
}
impl Assets {
    fn lookup(&mut self, key: Resource) -> Option<&str> {
        if let Some(body) = self.loaded.get(&key) {
            self.expanded = self.expanded.saturating_add(body.len());
            if self.expanded > LIMIT {
                self.over = true;
                return None;
            }
            return Some(body);
        }
        if self.pending.len() + self.loaded.len() + self.missing >= FILES {
            self.over = true;
        } else {
            self.pending.insert(key);
        }
        None
    }
    fn css(&mut self, path: &str, css: &str) -> String {
        static URL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)url\(\s*['"]?([^'")]+?)['"]?\s*\)"#).unwrap());
        URL.replace_all(css, |c: &Captures<'_>| {
            relative(path, &c[1])
                .and_then(|p| self.lookup((Kind::Image, p)))
                .map_or_else(|| c[0].to_string(), |url| format!("url(\"{url}\")"))
        })
        .into_owned()
    }
    fn rewrite(&mut self, path: &str, source: &str) -> Result<String, String> {
        self.expanded = source.len();
        let assets = RefCell::new(self);
        let mut style = String::new();
        let output = rewrite_str(
            source,
            RewriteStrSettings {
                element_content_handlers: vec![
                    element!("link[href], script[src], img[src], source[src], video[poster]", |el| {
                        let (kind, attr) = match el.tag_name().as_str() {
                            "link"
                                if el.get_attribute("rel").is_some_and(|rel| {
                                    rel.split_ascii_whitespace().any(|s| s.eq_ignore_ascii_case("stylesheet"))
                                }) =>
                            {
                                (Kind::Css, "href")
                            }
                            "link" => return Ok(()),
                            "script" => (Kind::Script, "src"),
                            "video" => (Kind::Image, "poster"),
                            _ => (Kind::Image, "src"),
                        };
                        let Some(p) = relative(path, &el.get_attribute(attr).unwrap_or_default()) else {
                            return Ok(());
                        };
                        let mut assets = assets.borrow_mut();
                        let Some(body) = assets.lookup((kind, p.clone())) else { return Ok(()) };
                        match kind {
                            Kind::Image => el.set_attribute(attr, body)?,
                            Kind::Script => {
                                el.remove_attribute("src");
                                el.set_inner_content(&escape_end(body, "script"), ContentType::Html);
                            }
                            Kind::Css => {
                                let css = body.to_owned();
                                let css = assets.css(&p, &css);
                                el.replace(&format!("<style>{}</style>", escape_end(&css, "style")), ContentType::Html);
                            }
                        }
                        Ok(())
                    }),
                    lol_html::text!("style", |chunk| {
                        style.push_str(chunk.as_str());
                        if chunk.last_in_text_node() {
                            let css = assets.borrow_mut().css(path, &style);
                            chunk.replace(&css, ContentType::Html);
                            style.clear();
                        } else {
                            chunk.remove();
                        }
                        Ok(())
                    }),
                ],
                ..RewriteStrSettings::default()
            },
        )
        .map_err(|e| e.to_string())?;
        if assets.borrow().over || output.len() > LIMIT {
            return Err("The page has too many or too large assets to preview.".into());
        }
        Ok(output)
    }
}
fn escape_end(body: &str, tag: &str) -> String {
    let needle = format!("</{tag}");
    let mut result = String::new();
    let mut start = 0;
    for (i, _) in body.match_indices('<') {
        if body[i..].get(..needle.len()).is_some_and(|s| s.eq_ignore_ascii_case(&needle)) {
            result.push_str(&body[start..=i]);
            result.push('\\');
            start = i + 1;
        }
    }
    result.push_str(&body[start..]);
    result
}
impl State {
    pub(crate) fn prepare_html(&mut self) {
        let path = self.field("view-path");
        if !page(path) {
            return;
        }
        let mut assets = Assets::default();
        let source = text(&self.data("viewer")["text"]);
        match assets.rewrite(path, source) {
            Ok(output) if assets.pending.is_empty() => {
                self.cache.insert("preview-html".into(), V::String(output));
            }
            Ok(_) => self.next_resource(assets),
            Err(e) => self.preview_error(e),
        }
    }
    fn preview_error(&mut self, e: String) {
        self.error = format!("Could not prepare this preview. {e}");
        self.cache.insert("view-source".into(), V::Bool(true));
    }
    fn next_resource(&mut self, mut assets: Assets) {
        if assets.over || assets.bytes > LIMIT {
            self.preview_error("The project resources exceed the preview limit.".into());
            return;
        }
        let Some((kind, path)) = assets.pending.pop_first() else {
            match assets.rewrite(self.field("view-path"), text(&self.data("viewer")["text"])) {
                Ok(output) => {
                    self.cache.insert("preview-html".into(), V::String(output));
                    if assets.missing > 0 {
                        self.notice = format!("Some preview assets could not be read ({}).", assets.missing);
                    }
                }
                Err(e) => self.preview_error(e),
            }
            return;
        };
        let suffix = if kind == Kind::Image { "&bytes=true" } else { "" };
        self.project_read(&format!("file?path={}{suffix}", encode(&path)), "preview-resource", move |s, r| {
            let body = r.ok().and_then(|v| {
                if kind == Kind::Image {
                    let mime = v["mime"].as_str()?;
                    let b64 = v["base64"].as_str()?;
                    Some(format!("data:{mime};base64,{b64}"))
                } else {
                    v["text"].as_str().map(str::to_owned)
                }
            });
            if let Some(body) = body {
                assets.bytes += body.len();
                if kind == Kind::Css {
                    assets.css(&path, &body);
                }
                assets.loaded.insert((kind, path), body);
            } else {
                assets.missing += 1;
            }
            s.next_resource(assets)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "macos")]
    use serde_json::json;
    #[test]
    fn references_are_confined_to_the_project() {
        assert_eq!(relative("web/index.html", "../a%20b.png?v=2#x").as_deref(), Some("a b.png"));
        for r in ["/a", "//a", "%2fa", "a:b", "..%2f../outside", "..\\a", "https://example.com", "data:x", "#here"] {
            assert!(relative("web/index.html", r).is_none(), "{r}");
        }
    }
    #[test]
    fn rewrites_local_styles_scripts_and_images_only() {
        let mut a = Assets::default();
        let html = r#"<link rel="stylesheet" href="css/main.css"><img src="pic.png"><style>.a{background:url(pic.png)}</style><script src="x.js"></script><img src="https://example.com">"#;
        a.rewrite("index.html", html).unwrap();
        assert_eq!(a.pending.len(), 3);
        a.loaded.insert((Kind::Css, "css/main.css".into()), "div{background:url(../pic.png)}".into());
        a.loaded.insert((Kind::Script, "x.js".into()), "let x='</SCRIPT>'".into());
        a.loaded.insert((Kind::Image, "pic.png".into()), "data:image/png;base64,AQ==".into());
        let out = a.rewrite("index.html", html).unwrap();
        assert_eq!(out.matches("data:image/png").count(), 3);
        assert!(out.contains("<\\/SCRIPT>"));
        assert!(out.contains("https://example.com"));
        assert!(!out.contains("x.js"));
    }
    #[cfg(target_os = "macos")]
    #[test]
    fn closing_the_viewer_cancels_the_asset_chain() {
        let mut s = State::default();
        s.chat.folder = json!({"id":"folder"});
        s.open_file("demo.html".into());
        s.receive(json!({"id":1,"reply":{"ok":true,"value":{"text":"<script src='main.js'></script>"}}}));
        assert_eq!(s.outbox.len(), 2);
        s.clear_project_item("viewer");
        s.receive(json!({"id":2,"reply":{"ok":true,"value":{"text":"late"}}}));
        assert!(s.data("preview-html").is_null());
    }
}

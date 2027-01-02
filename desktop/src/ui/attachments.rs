use super::{shell::*, *};
use base64::{Engine, engine::general_purpose::STANDARD};

pub(super) const THUMBNAIL_FIT: ObjectFit = ObjectFit::Contain;

pub(super) fn image_data(url: &str) -> Option<Arc<Image>> {
    let (mime, bytes) = url.strip_prefix("data:")?.split_once(";base64,")?;
    let format = ImageFormat::from_mime_type(mime)?;
    tally("image decodes", 1);
    let data = STANDARD.decode(bytes).ok()?;
    Some(Arc::new(Image::from_bytes(format, data)))
}
/// The attached picture `url` holds, decoded once while it is drawn.
fn attached(url: &V) -> Option<Arc<Image>> {
    thread_local!(static IMAGES: kept::Kept<Option<Arc<Image>>> = Default::default());
    let mark = kept::fingerprint(url);
    IMAGES.with(|images| (*images.get(&mark.to_string(), mark, || image_data(text(url)))).clone())
}
pub fn size(n: f64) -> String {
    if n < 1024. {
        format!("{n} B")
    } else if n < 1048576. {
        format!("{} KB", (n / 1024.).round())
    } else {
        format!("{:.1} MB", n / 1048576.)
    }
}
pub fn picture(id: String, file: &V, cx: &Cx) -> Div {
    let name = text(&file["name"]).to_owned();
    let Some(image) = attached(&file["image"]) else {
        return label(format!("No preview available for {name}."), 13., SOFT);
    };
    let shot = img(image).object_fit(ObjectFit::Contain).w(px(190.)).h(px(125.)).rounded_md();
    let file = file.clone();
    div().child(action(cx, SharedString::from(id), div().child(shot), move |s| {
        s.cache.insert("picture".into(), file.clone());
        s.modal = Some("picture".into());
    }))
}
pub fn preview(s: &State) -> (String, Div) {
    let f = s.data("picture");
    let name = text(&f["name"]).to_owned();
    let Some(image) = attached(&f["image"]) else {
        return (name, label("The image could not be read.", 14., RED));
    };
    let body = col().gap(px(8.)).child(img(image.clone()).object_fit(ObjectFit::Contain).w_full().h(px(420.))).child(
        row().justify_between().child(label(size(number(&f["size"])), 13., SOFT)).child(
            control("copy", "Copy image")
                .id("copy-image")
                .cursor_pointer()
                .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_image(&image))),
        ),
    );
    (name, body)
}
pub fn sent(files: &[V], key: &str, cx: &Cx) -> Div {
    row().flex_wrap().gap(px(8.)).justify_end().children(files.iter().enumerate().map(|(i, f)| {
        if f["image"].is_string() {
            return picture(format!("image-{key}-{i}"), f, cx);
        }
        let mut detail = size(number(&f["size"]));
        if f["image_file"].is_string() {
            detail.push_str(" · image missing")
        }
        if !text(&f["text"]).is_empty() {
            detail.push_str(&format!(" · {} lines", text(&f["text"]).split('\n').count()))
        }
        row().gap(px(8.)).bg(rgb(CARD)).rounded_md().p(px(10.)).child(icon("file")).child(
            col()
                .min_w_0()
                .child(label(text(&f["name"]).to_owned(), 14., FG).truncate())
                .child(label(detail, 12., SOFT)),
        )
    }))
}
pub fn draft(files: &[V], salty: bool, cx: &Cx) -> Div {
    let section = if salty { "salty-attachments" } else { "chat-attachments" };
    let list = row().flex_wrap().gap(px(6.)).mb(px(8.)).measure(section, cx);
    list.children(files.iter().enumerate().map(|(i, f)| {
        let thumb = if let Some(image) = attached(&f["image"]) {
            img(image)
                .size(px(28.))
                .flex_none()
                .rounded_sm()
                .object_fit(THUMBNAIL_FIT)
                .debug_selector(|| format!("draft-image-{salty}-{i}"))
                .into_any_element()
        } else {
            icon("file").into_any_element()
        };
        row()
            .rounded_md()
            .bg(rgb(HOVER))
            .px(px(6.))
            .gap(px(6.))
            .max_w(px(220.))
            .child(thumb)
            .child(
                label(text(&f["name"]).to_owned(), 13., FG)
                    .min_w_0()
                    .truncate()
                    .debug_selector(|| format!("draft-name-{salty}-{i}")),
            )
            .child(action(
                cx,
                (if salty { "remove-salty" } else { "remove" }, i),
                control("x", "").flex_none(),
                move |s| {
                    s.remove_draft_file(salty, i);
                },
            ))
    }))
}
#[cfg(test)]
mod tests {
    use super::{image_data, size};
    #[test]
    fn preview_never_fetches_external_content() {
        assert!(image_data("https://example.org/file.png").is_none());
        assert!(image_data("data:text/html;base64,aGk=").is_none());
        assert!(image_data("data:image/png;base64,?").is_none());
        assert_eq!(size(262144.), "256 KB");
    }
}

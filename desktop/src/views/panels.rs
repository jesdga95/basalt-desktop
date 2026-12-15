//! The right panel's three panes: Files (the chat folder's tree and a file viewer, with attach), Changes
//! (the folder's git: staged and unstaged with diffs, commit the model's draft or your own, history and
//! branches), and Salty (an ephemeral conversation of his own).

use gpui::prelude::*;
use gpui::{
    div, px, Context, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled, Window,
};
use serde_json::{json, Value};

use crate::app::{BasaltApp, ChatState, Pending};
use crate::theme;
use crate::views::chat::convo_column;
use crate::views::{diff_view, note, quiet_btn};

fn panel_head(title: &str, _app: &mut BasaltApp, cx: &mut Context<BasaltApp>) -> impl IntoElement {
    div().flex().items_center().gap_2().px(px(14.0)).py(px(12.0)).child(div().flex_1().child(title.to_string())).child(
        quiet_btn("panel-close", "Close").on_click(cx.listener(|this, _ev, _w, cx| {
            this.panel = None;
            cx.notify();
        })),
    )
}

pub fn render_salty(app: &mut BasaltApp, _window: &mut Window, cx: &mut Context<BasaltApp>) -> impl IntoElement {
    let mut col = div().flex().flex_col().h_full().min_h(px(0.0));
    col = col.child(panel_head("Salty", app, cx));
    col = col.child(
        div()
            .px(px(14.0))
            .pb(px(6.0))
            .flex()
            .gap_2()
            .child(quiet_btn("salty-new", "New").on_click(cx.listener(|this, _ev, _w, cx| {
                if let Some(id) = this.salty.id.clone() {
                    this.agent_request(Pending::Send { salty: true }, "DELETE", &format!("/a/v1/chats/{id}"), None);
                }
                this.salty = ChatState::new();
                this.salty_suggest(cx);
                cx.notify();
            })))
            .child(quiet_btn("salty-again", "Fresh suggestions").on_click(cx.listener(|this, _ev, _w, cx| {
                this.salty_suggest(cx);
            }))),
    );
    col.child(div().flex_1().min_h(px(0.0)).child(convo_column(app, true, cx)))
}

pub fn render_files(app: &mut BasaltApp, _window: &mut Window, cx: &mut Context<BasaltApp>) -> impl IntoElement {
    let mut col =
        div().id("panel-files").flex().flex_col().w_full().h_full().min_h(px(0.0)).child(panel_head("Files", app, cx));
    let Some(folder) = app.chat.folder.clone() else {
        let mut inner = div().flex().flex_col().w_full().gap_2().px(px(14.0)).py(px(8.0));
        inner = inner.child(note(
            "This chat has no folder. Open one and the model can read, search and edit it, with your approval.",
        ));
        inner = inner
            .child(div().w_full().rounded_md().bg(theme::CARD).px(px(10.0)).py(px(7.0)).child(app.folder_path.clone()));
        inner = inner.child(quiet_btn("open-folder-path", "Open this folder").on_click(cx.listener(
            |this, _ev, _w, cx| {
                let path = this.folder_path.read(cx).content().trim().to_string();
                if path.is_empty() {
                    this.toast("Type a folder path on this computer.", false);
                    return;
                }
                this.agent_request(Pending::Folders, "POST", "/a/v1/folders", Some(json!({"path": path})));
            },
        )));
        for f in app.folders.clone() {
            if let Ok(folder) = serde_json::from_value::<crate::model::ChatFolder>(f.clone()) {
                let folder2 = folder.clone();
                inner = inner.child(
                    div()
                        .id(gpui::SharedString::from(format!("known-{}", folder.id)))
                        .rounded_md()
                        .bg(theme::CARD)
                        .px(px(10.0))
                        .py(px(8.0))
                        .cursor_pointer()
                        .hover(|d| d.bg(theme::CARD2))
                        .on_click(cx.listener(move |this, _ev, _w, cx| {
                            this.set_chat_folder(folder2.clone(), cx);
                            this.agent_request(
                                Pending::FolderTree,
                                "GET",
                                &format!("/a/v1/folders/{}/tree?depth=3", folder2.id),
                                None,
                            );
                            cx.notify();
                        }))
                        .child(folder.name.clone()),
                );
            }
        }
        return col.child(inner);
    };

    col =
        col.child(div().px(px(14.0)).pb(px(6.0)).text_size(px(13.0)).text_color(theme::FG3).child(folder.path.clone()));
    let tree = app.page_data.get("tree").cloned().unwrap_or(Value::Null);
    let mut list = div().id("file-tree").flex_1().min_h(px(0.0)).overflow_y_scroll().flex().flex_col().px(px(8.0));
    if let Some(entries) = tree["entries"].as_array() {
        for e in entries.clone() {
            let path = e["path"].as_str().unwrap_or_default().to_string();
            let is_dir = e["dir"].as_bool().unwrap_or(false);
            let depth = path.matches('/').count();
            let name = path.rsplit('/').next().unwrap_or(&path).to_string();
            let fid = folder.id.clone();
            let p = path.clone();
            list = list.child(
                div()
                    .id(gpui::SharedString::from(format!("file-{path}")))
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded_md()
                    .px(px(8.0))
                    .py(px(4.0))
                    .pl(px(8.0 + 14.0 * depth as f32))
                    .cursor_pointer()
                    .text_size(px(13.0))
                    .when(is_dir, |d| d.text_color(theme::FG).font_weight(gpui::FontWeight::SEMIBOLD))
                    .when(!is_dir, |d| d.text_color(theme::FG2))
                    .hover(|d| d.bg(theme::CARD))
                    .on_click(cx.listener(move |this, _ev, _w, _cx| {
                        if !is_dir {
                            let ext = p.rsplit('.').next().unwrap_or_default().to_ascii_lowercase();
                            if crate::app::image_mime(&ext).is_some() {
                                this.agent_request(
                                    Pending::FolderFile,
                                    "GET",
                                    &format!("/a/v1/folders/{fid}/file?path={}&bytes=true", urlencoding(&p)),
                                    None,
                                );
                                this.preview = None;
                            } else {
                                this.preview =
                                    if ext == "html" || ext == "htm" { Some((p.clone(), false)) } else { None };
                                this.agent_request(
                                    Pending::FolderFile,
                                    "GET",
                                    &format!("/a/v1/folders/{fid}/file?path={}", urlencoding(&p)),
                                    None,
                                );
                            }
                        }
                    }))
                    .child(if is_dir { "▸" } else { "·" })
                    .child(div().overflow_hidden().text_ellipsis().whitespace_nowrap().child(name)),
            );
        }
    }
    col = col.child(list);

    if let Some(file) = app.page_data.get("file").cloned() {
        let path = file["path"].as_str().unwrap_or_default().to_string();
        let text = file["text"].as_str().unwrap_or_default().to_string();
        let size = file["size"].as_u64().unwrap_or(text.len() as u64);
        let is_image = file.get("base64").and_then(|b| b.as_str()).is_some();
        let is_html = app.preview.as_ref().is_some_and(|(p, _)| *p == path);
        let show_code = app.preview.as_ref().is_some_and(|(p, code)| *p == path && *code);
        let mut viewer =
            div().flex_none().flex().flex_col().gap_2().m(px(10.0)).rounded_lg().bg(theme::CARD).p(px(12.0));
        let mut head_row = div()
            .flex()
            .items_center()
            .gap_2()
            .child(div().flex_1().child(path.clone()))
            .child(div().text_size(px(12.0)).text_color(theme::FG3).child(crate::views::fmt_bytes(size)));
        if is_html {
            let p_key = path.clone();
            let p_key2 = path.clone();
            head_row = head_row
                .child(quiet_btn("pv-preview", "Preview").on_click(cx.listener(move |this, _ev, _w, cx| {
                    this.preview = Some((p_key.clone(), false));
                    cx.notify();
                })))
                .child(quiet_btn("pv-code", "Code").on_click(cx.listener(move |this, _ev, _w, cx| {
                    this.preview = Some((p_key2.clone(), true));
                    cx.notify();
                })));
        }
        viewer = viewer.child(head_row);
        if is_image {
            let url = format!(
                "data:{};base64,{}",
                file["mime"].as_str().unwrap_or("image/png"),
                file["base64"].as_str().unwrap_or_default()
            );
            viewer = viewer.child(
                div().id("file-view").max_h(px(300.0)).overflow_y_scroll().child(
                    crate::views::chat::image_from_data_url(&url)
                        .map(|img| gpui::img(img).w(px(320.0)).max_h(px(280.0)).into_any_element())
                        .unwrap_or_else(|| div().child("[image]").into_any_element()),
                ),
            );
            let url_attach = url.clone();
            viewer = viewer.child(div().flex().gap_2().child(
                quiet_btn("attach-file", "Attach to the next message").on_click(cx.listener(
                    move |this, _ev, _w, cx| {
                        let name = path.rsplit('/').next().unwrap_or(&path).to_string();
                        let loaded = this.loaded_model();
                        if !loaded.is_empty() && !this.takes_images(&loaded) {
                            this.toast("The loaded model does not read images.", false);
                            return;
                        }
                        this.attachments.push(json!({"name": name, "size": size, "image": url_attach}));
                        this.toast("Attached; it goes with your next message.", true);
                        cx.notify();
                    },
                )),
            ));
        } else if is_html && !show_code {
            let md = html_to_markdown(&text);
            viewer = viewer.child(
                div()
                    .id("file-view")
                    .max_h(px(320.0))
                    .overflow_y_scroll()
                    .child(crate::views::chat::markdown_element(&md)),
            );
            viewer = viewer.child(
                div()
                    .text_size(px(12.0))
                    .text_color(theme::FG3)
                    .child("Preview shows the page's text; scripts do not run here."),
            );
            let text_open = text.clone();
            let path_open = path.clone();
            viewer = viewer.child(div().flex().gap_2().child(quiet_btn("open-browser", "Open in browser").on_click(
                cx.listener(move |this, _ev, _w, _cx| {
                    open_in_browser(&path_open, &text_open);
                    let _ = this;
                }),
            )));
        } else {
            viewer = viewer.child(
                div()
                    .id("file-view")
                    .max_h(px(260.0))
                    .overflow_y_scroll()
                    .font_family(theme::MONO)
                    .text_size(px(12.0))
                    .text_color(theme::FG2)
                    .whitespace_normal()
                    .child(if text.is_empty() { "(empty)".to_string() } else { text.clone() }),
            );
            viewer = viewer.child(div().flex().gap_2().child(
                quiet_btn("attach-file", "Attach to the next message").on_click(cx.listener(
                    move |this, _ev, _w, cx| {
                        let name = path.rsplit('/').next().unwrap_or(&path).to_string();
                        this.attachments.push(json!({"name": name, "size": size, "text": text}));
                        this.toast("Attached; it goes with your next message.", true);
                        cx.notify();
                    },
                )),
            ));
        }
        col = col.child(viewer);
    }
    col
}

fn change_row(
    _app: &mut BasaltApp,
    folder_id: &str,
    change: &Value,
    staged: bool,
    cx: &mut Context<BasaltApp>,
) -> impl IntoElement {
    let path = change["path"].as_str().unwrap_or_default().to_string();
    let code = change["code"].as_str().unwrap_or_default().to_string();
    let added = change["added"].as_u64().unwrap_or(0);
    let removed = change["removed"].as_u64().unwrap_or(0);
    let stats = if added + removed > 0 { format!(" +{added} −{removed}") } else { String::new() };
    let fid = folder_id.to_string();
    let fid2 = folder_id.to_string();
    let fid3 = folder_id.to_string();
    let fid4 = folder_id.to_string();
    let p_open = path.clone();
    let p_act = path.clone();
    let p_act2 = path.clone();
    let p_act3 = path.clone();
    let key = format!("{}:{}", if staged { "staged" } else { "unstaged" }, path);
    let mut row = div()
        .id(gpui::SharedString::from(format!("change-{key}")))
        .flex()
        .items_center()
        .gap_2()
        .rounded_md()
        .px(px(8.0))
        .py(px(5.0))
        .cursor_pointer()
        .hover(|d| d.bg(theme::CARD))
        .on_click(cx.listener(move |this, _ev, _w, cx| {
            this.agent_request(
                Pending::GitDiff(p_open.clone()),
                "GET",
                &format!("/a/v1/folders/{fid}/git/diff?path={}&staged={}", urlencoding(&p_open), staged),
                None,
            );
            cx.notify();
        }))
        .child(div().flex_none().w(px(14.0)).text_color(theme::FG3).child(code))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .child(format!("{path}{stats}")),
        );
    if staged {
        row = row.child(quiet_btn("unstage", "Unstage").on_click(cx.listener(move |this, _ev, _w, _cx| {
            this.agent_request(
                Pending::GitAction,
                "POST",
                &format!("/a/v1/folders/{fid2}/git/unstage"),
                Some(json!({"paths": [p_act.clone()]})),
            );
        })));
    } else {
        row = row.child(quiet_btn("stage", "Stage").on_click(cx.listener(move |this, _ev, _w, _cx| {
            this.agent_request(
                Pending::GitAction,
                "POST",
                &format!("/a/v1/folders/{fid3}/git/stage"),
                Some(json!({"paths": [p_act2.clone()]})),
            );
        })));
        row = row.child(quiet_btn("discard", "Discard").on_click(cx.listener(move |this, _ev, _w, cx| {
            let key = format!("discard:{}", p_act3);
            if this.confirm.as_deref() == Some(key.as_str()) {
                this.confirm = None;
                this.agent_request(
                    Pending::GitAction,
                    "POST",
                    &format!("/a/v1/folders/{fid4}/git/discard"),
                    Some(json!({"paths": [p_act3]})),
                );
            } else {
                this.confirm = Some(key);
                this.toast("Press Discard again to throw the change away.", false);
                cx.notify();
            }
        })));
    }
    row
}

pub fn render_changes(app: &mut BasaltApp, _window: &mut Window, cx: &mut Context<BasaltApp>) -> impl IntoElement {
    let col = div().id("panel-changes").flex().flex_col().h_full().min_h(px(0.0)).child(panel_head("Changes", app, cx));
    let Some(folder) = app.chat.folder.clone() else {
        return col.child(div().px(px(14.0)).child(note("Open a folder in a chat and its git shows here.")));
    };
    let git = app.page_data.get("git").cloned().unwrap_or(Value::Null);
    let mut exact = div()
        .id("changes-scroll")
        .flex_1()
        .min_h(px(0.0))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap_2()
        .px(px(10.0))
        .pb(px(12.0));
    let branch = git["branch"].as_str().unwrap_or_default().to_string();
    let ahead = git["ahead"].as_u64().unwrap_or(0);
    let behind = git["behind"].as_u64().unwrap_or(0);
    let mut sub = format!("branch {branch}");
    if ahead > 0 {
        sub.push_str(&format!(" · ahead {ahead}"));
    }
    if behind > 0 {
        sub.push_str(&format!(" · behind {behind}"));
    }
    exact = exact.child(div().px(px(6.0)).text_size(px(13.0)).text_color(theme::FG3).child(sub));

    let staged: Vec<Value> = git["staged"].as_array().cloned().unwrap_or_default();
    let unstaged: Vec<Value> = git["unstaged"].as_array().cloned().unwrap_or_default();
    if !staged.is_empty() {
        exact = exact.child(div().px(px(6.0)).pt(px(8.0)).text_size(px(13.0)).text_color(theme::FG3).child("Staged"));
        for c in &staged {
            exact = exact.child(change_row(app, &folder.id, c, true, cx));
        }
    }
    if !unstaged.is_empty() {
        exact = exact.child(div().px(px(6.0)).pt(px(8.0)).text_size(px(13.0)).text_color(theme::FG3).child("Unstaged"));
        for c in &unstaged {
            exact = exact.child(change_row(app, &folder.id, c, false, cx));
        }
    }
    if staged.is_empty() && unstaged.is_empty() && git.get("branch").is_some() {
        exact = exact.child(div().px(px(6.0)).child(note("No changes.")));
    }

    // The open diff, if a row was clicked.
    for (key, value) in app.page_data.clone().iter() {
        if let Some(path) = key.strip_prefix("diff:") {
            if let Some(diff) = value["diff"].as_str() {
                exact = exact.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(div().px(px(6.0)).text_size(px(13.0)).text_color(theme::FG2).child(path.to_string()))
                        .child(diff_view(diff)),
                );
            }
        }
        if let Some(hash) = key.strip_prefix("commitdiff:") {
            if let Some(diff) = value["diff"].as_str() {
                exact = exact.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .px(px(6.0))
                                .text_size(px(13.0))
                                .text_color(theme::FG2)
                                .child(format!("commit {hash}")),
                        )
                        .child(diff_view(diff)),
                );
            }
        }
    }

    // Commit: your message in the reason editor, or the model's draft into it.
    exact = exact.child(
        div().px(px(6.0)).pt(px(10.0)).child(div().text_size(px(13.0)).text_color(theme::FG3).child("Commit message")),
    );
    exact =
        exact.child(div().rounded_md().bg(theme::CARD).px(px(10.0)).py(px(7.0)).mx(px(6.0)).child(app.reason.clone()));
    let fid = folder.id.clone();
    let fid_draft = fid.clone();
    exact = exact.child(
        div()
            .flex()
            .flex_wrap()
            .gap_1()
            .px(px(6.0))
            .child(quiet_btn("draft-message", "Draft with the model").on_click(cx.listener(
                move |this, _ev, _w, _cx| {
                    let Some(endpoint) = this.endpoint().map(
                        |e| json!({"host": e.host, "port": e.port, "fingerprint": e.fingerprint, "token": e.token}),
                    ) else {
                        return;
                    };
                    let model = this.loaded_model();
                    this.agent_request(
                        Pending::GitMessage,
                        "POST",
                        &format!("/a/v1/folders/{}/git/message", fid_draft),
                        Some(json!({"endpoint": endpoint, "model": model})),
                    );
                },
            )))
            .child(quiet_btn("commit", "Commit").on_click(cx.listener(move |this, _ev, _w, cx| {
                let message = this.reason.read(cx).content().trim().to_string();
                if message.is_empty() {
                    this.toast("Write a commit message first, or draft one with the model.", false);
                    return;
                }
                let fid = fid.clone();
                let all = this.page_data.get("git").and_then(|g| g["staged"].as_array()).is_none_or(|a| a.is_empty());
                this.agent_request(
                    Pending::GitAction,
                    "POST",
                    &format!("/a/v1/folders/{fid}/git/commit"),
                    Some(json!({"message": message, "all": all})),
                );
            }))),
    );
    let fid = folder.id.clone();
    let mut ops = div().flex().flex_wrap().gap_1().px(px(6.0));
    for (label, route) in
        [("Fetch", "fetch"), ("Pull", "pull"), ("Push", "push"), ("Stash", "stash"), ("Undo last commit", "undo")]
    {
        let fid_op = fid.clone();
        ops = ops.child(quiet_btn("git-op", label).on_click(cx.listener(move |this, _ev, _w, _cx| {
            this.agent_request(
                Pending::GitAction,
                "POST",
                &format!("/a/v1/folders/{fid_op}/git/{route}"),
                Some(json!({})),
            );
        })));
    }
    exact = exact.child(ops);

    // Branches.
    if let Some(branches) = app.page_data.get("branches").cloned() {
        exact = exact.child(div().px(px(6.0)).pt(px(8.0)).text_size(px(13.0)).text_color(theme::FG3).child("Branches"));
        let list =
            branches["branches"].as_array().cloned().or_else(|| branches.as_array().cloned()).unwrap_or_default();
        for b in list {
            let name = b["name"].as_str().unwrap_or_default().to_string();
            let current = b["current"].as_bool().unwrap_or(false);
            let fid_b = folder.id.clone();
            let name2 = name.clone();
            exact = exact.child(
                div()
                    .id(gpui::SharedString::from(format!("branch-{name}")))
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded_md()
                    .px(px(8.0))
                    .py(px(5.0))
                    .cursor_pointer()
                    .hover(|d| d.bg(theme::CARD))
                    .on_click(cx.listener(move |this, _ev, _w, _cx| {
                        if !current {
                            this.agent_request(
                                Pending::GitAction,
                                "POST",
                                &format!("/a/v1/folders/{fid_b}/git/switch"),
                                Some(json!({"branch": name2})),
                            );
                        }
                    }))
                    .child(div().flex_1().child(name.clone()))
                    .when(current, |d| d.child(div().text_size(px(12.0)).text_color(theme::FG3).child("current"))),
            );
        }
    }

    // History.
    if let Some(commits) = app.page_data.get("commits").cloned() {
        exact = exact.child(div().px(px(6.0)).pt(px(8.0)).text_size(px(13.0)).text_color(theme::FG3).child("History"));
        let list = commits["commits"].as_array().cloned().or_else(|| commits.as_array().cloned()).unwrap_or_default();
        for c in list {
            let hash = c["hash"].as_str().unwrap_or_default().to_string();
            let short = hash.chars().take(7).collect::<String>();
            let subject = c["subject"].as_str().unwrap_or_default().to_string();
            let fid_c = folder.id.clone();
            let hash2 = hash.clone();
            exact = exact.child(
                div()
                    .id(gpui::SharedString::from(format!("commit-{hash}")))
                    .flex()
                    .gap_2()
                    .rounded_md()
                    .px(px(8.0))
                    .py(px(5.0))
                    .cursor_pointer()
                    .hover(|d| d.bg(theme::CARD))
                    .on_click(cx.listener(move |this, _ev, _w, _cx| {
                        this.agent_request(
                            Pending::GitCommitDiff(hash2.clone()),
                            "GET",
                            &format!("/a/v1/folders/{}/git/commits/{}/diff", fid_c, hash2),
                            None,
                        );
                    }))
                    .child(
                        div()
                            .flex_none()
                            .font_family(theme::MONO)
                            .text_size(px(12.0))
                            .text_color(theme::FG3)
                            .child(short),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(subject),
                    ),
            );
        }
    }
    col.child(exact)
}

fn urlencoding(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Write the page to a temp file and open it in the system browser, which runs its scripts and styles.
fn open_in_browser(path: &str, text: &str) {
    let name = path.rsplit('/').next().unwrap_or("page.html");
    let safe: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' { c } else { '_' })
        .collect();
    let file = std::env::temp_dir().join("basalt-preview").join(safe);
    if let Some(parent) = file.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if std::fs::write(&file, text).is_ok() {
        let _ = std::process::Command::new("xdg-open").arg(&file).spawn();
    }
}

fn decode_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let Some(end) = rest.find(';') else {
            out.push_str(rest);
            break;
        };
        let ent = &rest[1..end];
        let decoded: Option<String> = match ent {
            "amp" => Some("&".into()),
            "lt" => Some("<".into()),
            "gt" => Some(">".into()),
            "quot" => Some("\"".into()),
            "apos" | "#39" => Some("'".into()),
            "nbsp" => Some(" ".into()),
            "mdash" => Some("—".into()),
            "ndash" => Some("–".into()),
            "hellip" => Some("…".into()),
            _ => {
                if let Some(hex) = ent.strip_prefix("#x").or_else(|| ent.strip_prefix("#X")) {
                    u32::from_str_radix(hex, 16).ok().and_then(char::from_u32).map(|c| c.to_string())
                } else if let Some(dec) = ent.strip_prefix('#') {
                    dec.parse::<u32>().ok().and_then(char::from_u32).map(|c| c.to_string())
                } else {
                    None
                }
            }
        };
        match decoded {
            Some(d) => out.push_str(&d),
            None => out.push_str(&rest[..=end]),
        }
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

fn attr(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let at = lower.find(name)?;
    let rest = &tag[at + name.len()..];
    let rest = rest.trim_start().strip_prefix('=')?.trim_start();
    if let Some(q) = rest.chars().next().filter(|c| *c == '"' || *c == '\'') {
        let end = rest[1..].find(q)?;
        Some(rest[1..1 + end].to_string())
    } else {
        let end = rest.find(|c: char| c.is_whitespace() || c == '>').unwrap_or(rest.len());
        Some(rest[..end].to_string())
    }
}

/// A page as markdown: headings, paragraphs, lists, code and links keep their shape; scripts, styles and
/// chrome are dropped. This is the preview the Files panel draws (the full page runs in the browser).
pub fn html_to_markdown(html: &str) -> String {
    let mut out = String::new();
    let mut rest = html;
    let mut link_stack: Vec<Option<String>> = Vec::new();
    let mut in_pre = 0usize;
    let ends_block = |out: &mut String| {
        if !out.ends_with("\n\n") {
            out.push_str("\n\n");
        }
    };
    while let Some(lt) = rest.find('<') {
        let text = decode_entities(&rest[..lt]);
        if in_pre > 0 {
            out.push_str(&text);
        } else {
            out.push_str(text.split_whitespace().collect::<Vec<_>>().join(" ").as_str());
            out.push(' ');
        }
        let Some(gt) = rest[lt..].find('>') else { break };
        let tag_full = &rest[lt..lt + gt + 1];
        let inner = tag_full.trim_start_matches('<').trim_end_matches('>').trim();
        let closing = inner.starts_with('/');
        let name: String = inner
            .trim_start_matches('/')
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric())
            .collect::<String>()
            .to_ascii_lowercase();
        rest = &rest[lt + gt + 1..];
        match name.as_str() {
            "script" | "style" | "head" if !closing => {
                let close_tag = format!("</{name}>");
                if let Some(end) = rest.to_ascii_lowercase().find(&close_tag) {
                    rest = &rest[end + close_tag.len()..];
                }
            }
            "pre" => {
                if closing {
                    in_pre = in_pre.saturating_sub(1);
                    out.push_str("\n```\n\n");
                } else {
                    in_pre += 1;
                    out.push_str("\n```\n");
                }
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                if closing {
                    ends_block(&mut out);
                } else {
                    let level: usize = name[1..].parse().unwrap_or(1).min(6);
                    out.push_str(&format!("\n\n{} ", "#".repeat(level)));
                }
            }
            "li" => {
                if closing {
                    ends_block(&mut out);
                } else {
                    out.push_str("\n- ");
                }
            }
            "p" | "div" | "section" | "article" | "blockquote" | "tr" | "ul" | "ol" | "table" | "header" | "footer"
            | "main" | "figure" | "figcaption" => {
                ends_block(&mut out);
            }
            "br" => out.push('\n'),
            "a" => {
                if closing {
                    if let Some(Some(href)) = link_stack.pop() {
                        while out.ends_with(' ') {
                            out.pop();
                        }
                        out.push_str(&format!("]({href})"));
                    }
                } else {
                    let href = attr(inner, "href");
                    match &href {
                        Some(h) if !h.starts_with('#') => {
                            out.push('[');
                            link_stack.push(Some(h.clone()));
                        }
                        _ => link_stack.push(None),
                    }
                }
            }
            "img" => {
                let alt = attr(inner, "alt").unwrap_or_default();
                if !alt.is_empty() {
                    out.push_str(&format!("\n\n[image: {alt}]\n\n"));
                }
            }
            "strong" | "b" => {
                let mut popped = false;
                if closing {
                    while out.ends_with(' ') {
                        out.pop();
                        popped = true;
                    }
                }
                out.push_str("**");
                if popped {
                    out.push(' ');
                }
            }
            "em" | "i" => {
                let mut popped = false;
                if closing {
                    while out.ends_with(' ') {
                        out.pop();
                        popped = true;
                    }
                }
                out.push('*');
                if popped {
                    out.push(' ');
                }
            }
            "code" if in_pre == 0 => {
                let mut popped = false;
                if closing {
                    while out.ends_with(' ') {
                        out.pop();
                        popped = true;
                    }
                }
                out.push('`');
                if popped {
                    out.push(' ');
                }
            }
            "td" | "th" => out.push_str(" | "),
            _ => {}
        }
    }
    // tidy: collapse 3+ newlines, trim trailing spaces per line
    let mut cleaned = String::new();
    let mut blank = 0usize;
    for line in out.lines() {
        let line = line.trim_end();
        if line.is_empty() {
            blank += 1;
            if blank > 1 {
                continue;
            }
        } else {
            blank = 0;
        }
        cleaned.push_str(line);
        cleaned.push('\n');
    }
    cleaned.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_preview_shapes() {
        let md = html_to_markdown("<html><head><style>x{}</style><script>bad()</script></head><body><h1>Title</h1><p>Hello <strong>world</strong> &amp; friends.</p><ul><li>one</li><li>two</li></ul><pre>code  block</pre><p><a href=\"https://example.com\">link</a></p></body></html>");
        assert!(md.contains("# Title"), "{md}");
        assert!(md.contains("**world**"), "{md}");
        assert!(md.contains("- one"), "{md}");
        assert!(md.contains("```"), "{md}");
        assert!(md.contains("[link](https://example.com)"), "{md}");
        assert!(!md.contains("bad()"), "{md}");
        assert!(md.contains("& friends"), "{md}");
        assert!(md.contains("**world** &"), "{md}");
        let md2 = html_to_markdown("<p>Bring <strong>two</strong> blankets &amp; salad.</p>");
        assert!(md2.contains("**two** blankets"), "{md2}");
    }
}

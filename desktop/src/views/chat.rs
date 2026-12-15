//! The chat page: turns as the agent streams them (markdown answers, folded thought, tool rows), the approval
//! card above the composer for a held edit or command, and the composer itself with its folder, mode and
//! thinking controls. Salty's panel reuses the same turn rendering with its own conversation.

use gpui::{
    div, px, AnyElement, Context, FontStyle, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, StyledText, TextRun, Window,
};
use serde_json::Value;

use crate::app::{BasaltApp, ChatState, Page};
use crate::editor::Editor;
use crate::markdown::{self, Block, Span};
use crate::model::{pending_of, turn_role, turn_text};
use crate::theme;
use crate::views::diff_view;

/// Decoded chat images, by the hash of their data URL, so a streaming patch does not re-decode the same picture.
fn image_cache() -> &'static std::sync::Mutex<std::collections::HashMap<String, std::sync::Arc<gpui::RenderImage>>> {
    static CACHE: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, std::sync::Arc<gpui::RenderImage>>>,
    > = std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// A `data:<mime>;base64,...` URL as a GPUI image, decoded once and cached. None when it does not decode.
pub fn image_from_data_url(url: &str) -> Option<std::sync::Arc<gpui::RenderImage>> {
    let key = crate::pinned::fingerprint_of(url.as_bytes());
    if let Some(hit) = image_cache().lock().unwrap().get(&key) {
        return Some(hit.clone());
    }
    let bytes = decode_data_url(url)?;
    let dynimg = image::load_from_memory(&bytes).ok()?;
    let frame = image::Frame::new(dynimg.to_rgba8());
    let rendered = std::sync::Arc::new(gpui::RenderImage::new([frame]));
    image_cache().lock().unwrap().insert(key, rendered.clone());
    Some(rendered)
}

pub fn decode_data_url(url: &str) -> Option<Vec<u8>> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let (_, data) = url.split_once(',')?;
    STANDARD.decode(data.trim()).ok()
}

fn attachment_image(url: &str) -> gpui::AnyElement {
    match image_from_data_url(url) {
        Some(img) => gpui::img(img).w(px(420.0)).max_h(px(360.0)).rounded_lg().into_any_element(),
        None => div().text_size(px(13.0)).text_color(theme::FG3).child("[image]").into_any_element(),
    }
}

fn run_font(span: &Span) -> gpui::Font {
    let mut font = gpui::font(if span.code { theme::MONO } else { theme::SANS });
    if span.bold {
        font.weight = FontWeight::BOLD;
    }
    if span.italic {
        font.style = FontStyle::Italic;
    }
    font
}

fn spans_element(spans: &[Span]) -> impl IntoElement {
    let mut text = String::new();
    let mut runs: Vec<TextRun> = Vec::new();
    for span in spans {
        if span.text.is_empty() {
            continue;
        }
        text.push_str(&span.text);
        runs.push(TextRun {
            len: span.text.len(),
            font: run_font(span),
            color: if span.link.is_some() { theme::ACCENT.into() } else { theme::FG.into() },
            background_color: if span.code { Some(theme::TERM.into()) } else { None },
            underline: span.link.as_ref().map(|_| gpui::UnderlineStyle {
                color: Some(theme::ACCENT.into()),
                thickness: px(1.0),
                wavy: false,
            }),
            strikethrough: None,
        });
    }
    StyledText::new(text).with_runs(runs)
}

pub fn markdown_element(markdown: &str) -> impl IntoElement {
    let blocks = markdown::parse(markdown);
    let mut col = div().flex().flex_col().gap_2().w_full().min_w(px(0.0));
    for block in &blocks {
        col = match block {
            Block::Paragraph(spans) => col.child(spans_element(spans)),
            Block::Heading(level, spans) => {
                let size = match level {
                    1 => 20.0,
                    2 => 17.0,
                    _ => 15.0,
                };
                col.child(div().text_size(px(size)).font_weight(FontWeight::SEMIBOLD).child(spans_element(spans)))
            }
            Block::Code(code) => {
                col.child(div().rounded_lg().bg(theme::TERM).px(px(12.0)).py(px(10.0)).overflow_hidden().child(
                    div().text_size(px(12.5)).font_family(theme::MONO).child(StyledText::new(code.clone()).with_runs(
                        vec![TextRun {
                            len: code.len(),
                            font: gpui::font(theme::MONO),
                            color: theme::FG.into(),
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        }],
                    )),
                ))
            }
            Block::Item(spans) => col.child(
                div()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .child(div().text_color(theme::FG3).flex_none().child("•"))
                    .child(div().flex_1().min_w(px(0.0)).child(spans_element(spans))),
            ),
            Block::Quote(spans) => col.child(
                div()
                    .border_l_2()
                    .border_color(theme::ICON)
                    .pl(px(10.0))
                    .text_color(theme::FG2)
                    .child(spans_element(spans)),
            ),
            Block::Rule => col.child(div().h(px(1.0)).bg(theme::HOVER).my(px(4.0))),
        };
    }
    col
}

fn fold_key(chat_id: &str, index: usize, kind: &str) -> String {
    format!("{chat_id}:{index}:{kind}")
}

fn fold_row(
    app: &mut BasaltApp,
    chat_id: &str,
    index: usize,
    kind: &str,
    label: String,
    body: impl IntoElement + 'static,
    cx: &mut Context<BasaltApp>,
) -> impl IntoElement {
    let chat_id = chat_id.to_string();
    let kind = kind.to_string();
    let key = fold_key(&chat_id, index, &kind);
    let open = app.fold_open.contains(&key);
    let _open_clone = open;
    let mut col = div().flex().flex_col().gap_1().child(
        div()
            .id(gpui::SharedString::from(format!("fold-{key}")))
            .flex()
            .items_center()
            .gap_2()
            .cursor_pointer()
            .text_size(px(13.0))
            .text_color(theme::FG3)
            .hover(|d| d.text_color(theme::FG2))
            .on_click(cx.listener(move |this, _ev, _w, cx| {
                let k = fold_key(&chat_id, index, &kind);
                if this.fold_open.contains(&k) {
                    this.fold_open.remove(&k);
                } else {
                    this.fold_open.insert(k);
                }
                cx.notify();
            }))
            .child(label),
    );
    if open {
        col = col.child(body);
    }
    col
}

fn approval_card(app: &mut BasaltApp, salty: bool, turn: &Value, cx: &mut Context<BasaltApp>) -> impl IntoElement {
    let pending = pending_of(turn).expect("approval card without pending");
    let chat_id = if salty { app.salty.id.clone() } else { app.chat.id.clone() }.unwrap_or_default();
    let mut col = div().flex().flex_col().gap_2().rounded_lg().bg(theme::CARD).px(px(14.0)).py(px(12.0));
    if pending.kind == "edit" {
        col = col.child(div().child(format!("Edit {}", pending.path.clone().unwrap_or_default())));
        if let Some(diff) = &pending.diff {
            col = col.child(diff_view(diff));
        }
    } else {
        col = col.child(div().child("Run a command"));
        col = col.child(
            div()
                .rounded_md()
                .bg(theme::TERM)
                .px(px(10.0))
                .py(px(8.0))
                .font_family(theme::MONO)
                .text_size(px(13.0))
                .child(pending.command.clone().unwrap_or_default()),
        );
    }
    col = col.child(div().rounded_md().bg(theme::CARD2).px(px(10.0)).py(px(7.0)).child(app.reason.clone()));
    let pid = pending.id.clone();
    let pid2 = pending.id.clone();
    let pid3 = pending.id.clone();
    let prefix = pending.prefix.clone();
    let mut actions = div().flex().gap_2().items_center();
    actions = actions.child(
        div()
            .id("approve-once")
            .px(px(14.0))
            .py(px(8.0))
            .rounded_lg()
            .bg(theme::ACCENT)
            .text_color(theme::BG)
            .cursor_pointer()
            .hover(|d| d.opacity(0.85))
            .on_click(cx.listener(move |this, _ev, _w, cx| this.decide(salty, &pid, true, None, cx)))
            .child(if pending.kind == "edit" { "Approve edit" } else { "Run it" }),
    );
    if let Some(p) = &prefix {
        let p = p.clone();
        let p_click = p.clone();
        actions = actions.child(
            div()
                .id("approve-always")
                .px(px(14.0))
                .py(px(8.0))
                .rounded_lg()
                .bg(theme::CARD2)
                .cursor_pointer()
                .hover(|d| d.bg(theme::HOVER))
                .on_click(
                    cx.listener(move |this, _ev, _w, cx| this.decide(salty, &pid2, true, Some(p_click.clone()), cx)),
                )
                .child(format!("Always run {p}…")),
        );
    }
    actions = actions.child(
        div()
            .id("deny")
            .px(px(14.0))
            .py(px(8.0))
            .rounded_lg()
            .cursor_pointer()
            .text_color(theme::DEL)
            .hover(|d| d.bg(theme::CARD2))
            .on_click(cx.listener(move |this, _ev, _w, cx| this.decide(salty, &pid3, false, None, cx)))
            .child("Deny"),
    );
    let _ = chat_id;
    col.child(actions)
}

fn turn_element(
    app: &mut BasaltApp,
    salty: bool,
    index: usize,
    turn: &Value,
    cx: &mut Context<BasaltApp>,
) -> AnyElement {
    let state = if salty { &app.salty } else { &app.chat };
    let chat_id = state.id.clone().unwrap_or_default();
    let role = turn_role(turn);
    match role {
        "user" => {
            let text = turn_text(turn);
            let mut col = div().flex().flex_col().items_end().gap_1();
            let mut bubble = div()
                .max_w(px(640.0))
                .rounded_lg()
                .bg(theme::CARD2)
                .px(px(14.0))
                .py(px(10.0))
                .flex()
                .flex_col()
                .gap_2();
            if let Some(files) = turn["files"].as_array() {
                for f in files {
                    let name = f["name"].as_str().unwrap_or("file");
                    if let Some(url) = f["image"].as_str() {
                        bubble = bubble.child(attachment_image(url));
                    } else {
                        bubble = bubble
                            .child(div().text_size(px(12.0)).text_color(theme::FG3).child(format!("Attached: {name}")));
                    }
                }
            }
            if let Some(parts) = turn["content"].as_array() {
                for part in parts {
                    if let Some(url) = part["image_url"]["url"].as_str() {
                        bubble = bubble.child(attachment_image(url));
                    }
                }
            }
            if !text.is_empty() {
                bubble = bubble.child(div().whitespace_normal().child(text.clone()));
            }
            col = col.child(bubble);
            if !salty {
                let text2 = text.clone();
                col = col.child(
                    div()
                        .id(gpui::SharedString::from(format!("edit-{index}")))
                        .text_size(px(12.0))
                        .text_color(theme::FG3)
                        .cursor_pointer()
                        .hover(|d| d.text_color(theme::FG))
                        .on_click(cx.listener(move |this, _ev, _w, cx| {
                            this.chat.edit_from = Some(index);
                            this.composer.update(cx, |e, cx| e.set_content(&text2, cx));
                            cx.notify();
                        }))
                        .child("Edit and resend"),
                );
            }
            col.into_any_element()
        }
        "assistant" => {
            let mut col = div().flex().flex_col().gap_2().w_full().min_w(px(0.0));
            if let Some(reasoning) = turn["reasoning"].as_str() {
                if !reasoning.trim().is_empty() {
                    let body = div()
                        .rounded_lg()
                        .bg(theme::CARD)
                        .px(px(12.0))
                        .py(px(10.0))
                        .text_size(px(13.0))
                        .text_color(theme::FG2)
                        .child(markdown_element(reasoning));
                    col = col.child(fold_row(app, &chat_id, index, "reasoning", "Thought".to_string(), body, cx));
                }
            }
            let text = turn_text(turn);
            if !text.is_empty() {
                col = col.child(markdown_element(&text));
            }
            if let Some(err) = turn["error"].as_str() {
                col = col.child(div().text_color(theme::DEL).text_size(px(13.0)).child(err.to_string()));
            }
            if turn["stopped"].as_bool() == Some(true) {
                col = col.child(div().text_color(theme::FG3).text_size(px(13.0)).child("Stopped"));
            }
            let mut foot = String::new();
            if let Some(took) = turn["took"].as_f64() {
                foot = format!("Worked for {} s", took.round() as i64);
            }
            if let Some(stats) = turn["stats"].as_str() {
                if !foot.is_empty() {
                    foot.push_str(" · ");
                }
                foot.push_str(stats);
            }
            if !foot.is_empty() {
                col = col.child(div().text_size(px(12.0)).text_color(theme::FG3).child(foot));
            }
            col.into_any_element()
        }
        "tool" => {
            let mut col = div().flex().flex_col().gap_2().w_full().min_w(px(0.0));
            if let Some(pending) = pending_of(turn) {
                col = col.child(approval_card(app, salty, turn, cx));
                let _ = pending;
                return col.into_any_element();
            }
            if let Some(edit) = turn.get("edit") {
                let path = edit["path"].as_str().unwrap_or_default().to_string();
                let diff = edit["diff"].as_str().unwrap_or_default().to_string();
                let decided = turn["decided"].as_str().unwrap_or_default().to_string();
                let label =
                    if decided.is_empty() { format!("Edited {path}") } else { format!("Edited {path} ({decided})") };
                col = col.child(fold_row(
                    app,
                    &chat_id,
                    index,
                    "edit",
                    label,
                    div().flex().flex_col().child(diff_view(&diff)),
                    cx,
                ));
                return col.into_any_element();
            }
            let name = turn["name"].as_str().unwrap_or("tool").to_string();
            let note = turn["note"].as_str().unwrap_or_default().to_string();
            let label = if note.is_empty() { name.clone() } else { format!("{name} · {note}") };
            if turn["decided"].as_str() == Some("denied") {
                col = col.child(div().text_size(px(13.0)).text_color(theme::FG3).child(format!("{label} — denied")));
                return col.into_any_element();
            }
            let mut body = div().flex().flex_col().gap_2();
            if let Some(cmd) = turn["command"].as_str() {
                body = body.child(
                    div()
                        .rounded_md()
                        .bg(theme::TERM)
                        .px(px(10.0))
                        .py(px(8.0))
                        .font_family(theme::MONO)
                        .text_size(px(12.5))
                        .child(cmd.to_string()),
                );
            }
            if let Some(output) = turn["output"].as_str() {
                if !output.trim().is_empty() {
                    body = body.child(
                        div()
                            .rounded_md()
                            .bg(theme::TERM)
                            .px(px(10.0))
                            .py(px(8.0))
                            .font_family(theme::MONO)
                            .text_size(px(12.5))
                            .text_color(theme::FG2)
                            .whitespace_normal()
                            .child(output.to_string()),
                    );
                }
            }
            let content = turn_text(turn);
            let prose = matches!(name.as_str(), "read_doc" | "search_docs" | "task");
            if prose && !content.trim().is_empty() {
                body = body.child(markdown_element(&content));
            }
            if let Some(exit) = turn["exit"].as_i64() {
                body = body.child(div().text_size(px(12.0)).text_color(theme::FG3).child(format!("exit {exit}")));
            }
            if name == "view_image" {
                body = body.child(div().text_size(px(13.0)).text_color(theme::FG3).child("Image shown to the model."));
            }
            col.child(fold_row(app, &chat_id, index, "tool", label, body, cx)).into_any_element()
        }
        _ => {
            let text = turn_text(turn);
            if text.is_empty() {
                div().into_any_element()
            } else {
                div().text_size(px(13.0)).text_color(theme::FG3).child(text).into_any_element()
            }
        }
    }
}

fn composer_bar(app: &mut BasaltApp, salty: bool, cx: &mut Context<BasaltApp>) -> impl IntoElement {
    let state: &ChatState = if salty { &app.salty } else { &app.chat };
    let model = app.loaded_model();
    let levels = app.think_levels(&model);
    let think_label = if state.think.is_empty() {
        "Thinking".to_string()
    } else if state.think == "off" {
        "No thinking".to_string()
    } else if state.think == "on" {
        "Thinking".to_string()
    } else {
        state.think.clone()
    };
    let folder_label = match &state.folder {
        Some(f) => f.name.clone(),
        None => "Folder".to_string(),
    };
    let streaming = state.streaming;
    let queued = state.queued.clone();
    let editor: gpui::Entity<Editor> = if salty { app.salty_composer.clone() } else { app.composer.clone() };

    let mut col = div().flex().flex_col().gap_2();
    if let Some(q) = &queued {
        col = col.child(div().text_size(px(13.0)).text_color(theme::FG3).child(format!(
            "{}: {q}",
            if streaming { "Sends when this reply ends" } else { "Sends when the model is ready" }
        )));
    }
    if !app.attachments.is_empty() && !salty {
        let mut row = div().flex().flex_wrap().gap_1();
        for (i, f) in app.attachments.clone().iter().enumerate() {
            let name = f["name"].as_str().unwrap_or("file").to_string();
            row = row.child(
                div()
                    .id(gpui::SharedString::from(format!("attach-{i}")))
                    .px(px(8.0))
                    .py(px(3.0))
                    .rounded_md()
                    .bg(theme::CARD2)
                    .text_size(px(12.0))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _ev, _w, cx| {
                        if i < this.attachments.len() {
                            this.attachments.remove(i);
                        }
                        cx.notify();
                    }))
                    .child(format!("{name} ×")),
            );
        }
        col = col.child(row);
    }

    let mut bottom = div().flex().items_center().gap_2();
    if !salty {
        bottom = bottom.child(
            div()
                .id("folder-btn")
                .px(px(10.0))
                .py(px(6.0))
                .rounded_md()
                .text_size(px(13.0))
                .text_color(theme::FG2)
                .cursor_pointer()
                .hover(|d| d.bg(theme::CARD2))
                .on_click(cx.listener(|this, _ev, _w, cx| {
                    this.panel = Some(crate::app::Panel::Files);
                    this.refresh_folders(cx);
                    cx.notify();
                }))
                .child(folder_label),
        );
        let mode = state.mode.clone();
        let mode_label = if mode == "auto" { "Auto" } else { "Ask first" };
        bottom = bottom.child(
            div()
                .id("mode-btn")
                .px(px(10.0))
                .py(px(6.0))
                .rounded_md()
                .text_size(px(13.0))
                .text_color(theme::FG2)
                .cursor_pointer()
                .hover(|d| d.bg(theme::CARD2))
                .on_click(cx.listener(move |this, _ev, _w, cx| {
                    let s = &mut this.chat;
                    s.mode = if s.mode == "auto" { "ask".into() } else { "auto".into() };
                    cx.notify();
                }))
                .child(mode_label),
        );
        if !levels.is_empty() && state.folder.is_some() {
            let cur = state.think.clone();
            bottom = bottom.child(
                div()
                    .id("think-btn")
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded_md()
                    .text_size(px(13.0))
                    .text_color(theme::FG2)
                    .cursor_pointer()
                    .hover(|d| d.bg(theme::CARD2))
                    .on_click(cx.listener(move |this, _ev, _w, cx| {
                        let model = this.loaded_model();
                        let levels = this.think_levels(&model);
                        let cur = std::mem::take(&mut this.chat.think);
                        let next = if levels.is_empty() {
                            String::new()
                        } else if cur.is_empty() {
                            levels[0].clone()
                        } else {
                            let at = levels.iter().position(|l| *l == cur).unwrap_or(0);
                            if at + 1 < levels.len() {
                                levels[at + 1].clone()
                            } else {
                                String::new()
                            }
                        };
                        this.chat.think = next;
                        this.last_level = this.chat.think.clone();
                        cx.notify();
                    }))
                    .child(think_label),
            );
            let _ = cur;
        }
    }
    bottom = bottom.child(div().flex_1());
    if streaming {
        bottom = bottom.child(
            div()
                .id("answer-now")
                .px(px(10.0))
                .py(px(6.0))
                .rounded_md()
                .text_size(px(13.0))
                .text_color(theme::FG2)
                .cursor_pointer()
                .hover(|d| d.bg(theme::CARD2))
                .on_click(cx.listener(move |this, _ev, _w, _cx| {
                    let id = if salty { this.salty.id.clone() } else { this.chat.id.clone() };
                    if let Some(id) = id {
                        this.agent_request(
                            crate::app::Pending::Send { salty },
                            "POST",
                            &format!("/a/v1/chats/{id}/answer_now"),
                            None,
                        );
                    }
                }))
                .child("Answer now"),
        );
        bottom = bottom.child(
            div()
                .id("stop-btn")
                .px(px(14.0))
                .py(px(8.0))
                .rounded_lg()
                .bg(theme::DEL)
                .text_color(theme::BG)
                .text_size(px(13.0))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _ev, _w, cx| this.stop_chat(salty, cx)))
                .child("Stop"),
        );
    } else {
        bottom = bottom.child(
            div()
                .id("send-btn")
                .px(px(16.0))
                .py(px(8.0))
                .rounded_lg()
                .bg(theme::ACCENT)
                .text_color(theme::BG)
                .text_size(px(13.0))
                .cursor_pointer()
                .hover(|d| d.opacity(0.85))
                .on_click(cx.listener(move |this, _ev, _w, cx| this.send_chat(salty, cx)))
                .child("Ask"),
        );
    }

    col.child(
        div()
            .rounded_lg()
            .bg(theme::CARD)
            .px(px(12.0))
            .py(px(10.0))
            .flex()
            .flex_col()
            .gap_2()
            .child(editor)
            .child(bottom),
    )
}

pub fn convo_column(app: &mut BasaltApp, salty: bool, cx: &mut Context<BasaltApp>) -> impl IntoElement {
    let state_turns: Vec<Value> = if salty { app.salty.turns.clone() } else { app.chat.turns.clone() };
    let mut scroll = div()
        .id(if salty { "salty-scroll" } else { "chat-scroll" })
        .flex_1()
        .min_h(px(0.0))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .items_center()
        .px(px(16.0))
        .py(px(16.0));
    let mut inner = div().w(px(760.0)).max_w_full().flex().flex_col().gap_5();
    let model = app.loaded_model();
    if state_turns.is_empty() && !salty {
        let mut gate = div().flex().flex_col().gap_2().items_start().pt(px(40.0));
        if model.is_empty() {
            if app.server_state == "running" {
                gate = gate
                    .child(div().text_color(theme::FG2).child("The engine runs without a model. Pick one in Models."))
                    .child(
                        div()
                            .id("gate-models")
                            .px(px(14.0))
                            .py(px(8.0))
                            .rounded_lg()
                            .bg(theme::CARD2)
                            .cursor_pointer()
                            .hover(|d| d.bg(theme::HOVER))
                            .on_click(cx.listener(|this, _ev, _w, cx| this.go(Page::Models, cx)))
                            .child("Open Models"),
                    );
            } else {
                gate = gate
                    .child(div().text_color(theme::FG2).child("The engine is not running. Start it here; you can type your first message while the model loads."))
                    .child(
                        div()
                            .id("gate-start")
                            .px(px(14.0))
                            .py(px(8.0))
                            .rounded_lg()
                            .bg(theme::CARD2)
                            .cursor_pointer()
                            .hover(|d| d.bg(theme::HOVER))
                            .on_click(cx.listener(|this, _ev, _w, _cx| {
                                this.manager_request(crate::app::Pending::Manager("server".into()), "POST", "/m/v1/server/start", None);
                            }))
                            .child("Start the engine"),
                    );
            }
        } else {
            gate = gate.child(
                div()
                    .text_size(px(18.0))
                    .child(format!("Message {}", model.split([' ', '-', '_']).next().unwrap_or(&model))),
            );
        }
        inner = inner.child(gate);
    }
    if salty && state_turns.is_empty() {
        let mut gate = div().flex().flex_col().gap_2().items_start();
        gate = gate.child(div().text_size(px(18.0)).child("Ask me about Basalt."));
        if app.salty_suggestions.is_empty() {
            gate = gate.child(div().text_color(theme::FG2).text_size(px(14.0)).child("Engine versions, the config, models, speeds, first-run problems — ask, and I will read this machine's state and the engine's docs."));
        }
        for s in app.salty_suggestions.clone() {
            let s2 = s.clone();
            gate = gate.child(
                div()
                    .id(gpui::SharedString::from(format!("suggest-{}", s.len())))
                    .rounded_lg()
                    .bg(theme::CARD)
                    .px(px(12.0))
                    .py(px(8.0))
                    .cursor_pointer()
                    .hover(|d| d.bg(theme::CARD2))
                    .on_click(cx.listener(move |this, _ev, _w, cx| {
                        this.salty_composer.update(cx, |e, cx| e.set_content(&s2, cx));
                        this.send_chat(true, cx);
                    }))
                    .child(s),
            );
        }
        inner = inner.child(gate);
    }
    for (i, turn) in state_turns.iter().enumerate() {
        inner = inner.child(turn_element(app, salty, i, turn, cx));
    }
    scroll = scroll.child(inner);

    // Pending approvals sit above the composer, as in the Electron app. Files dropped anywhere on the
    // conversation attach to the next message (chat only; Salty takes no attachments).
    let col = div()
        .flex_1()
        .min_h(px(0.0))
        .flex()
        .flex_col()
        .on_drop::<gpui::ExternalPaths>(cx.listener(move |this, paths: &gpui::ExternalPaths, _w, cx| {
            if !salty {
                this.attach_paths(paths.paths(), cx);
            }
        }))
        .child(scroll);
    let pendings: Vec<Value> = state_turns.iter().filter(|t| pending_of(t).is_some()).cloned().collect();
    let mut dock = div().flex_none().flex().flex_col().items_center().px(px(16.0)).pb(px(14.0)).pt(px(8.0));
    let mut dock_inner = div().w(px(760.0)).max_w_full().flex().flex_col().gap_2();
    for p in &pendings {
        dock_inner = dock_inner.child(approval_card(app, salty, p, cx));
    }
    dock_inner = dock_inner.child(composer_bar(app, salty, cx));
    dock = dock.child(dock_inner);
    col.child(dock)
}

pub fn render(app: &mut BasaltApp, _window: &mut Window, cx: &mut Context<BasaltApp>) -> impl IntoElement {
    convo_column(app, false, cx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_spans_keep_text() {
        let blocks = markdown::parse("Hello **bold** world");
        assert_eq!(blocks.len(), 1);
    }
}

//! A portable transcript carries only user and assistant text. Imports never resume tools or inherit a workspace.
use super::{shell::Tip, *};
use std::{io::Read, path::Path};

const LIMIT: usize = 16 * 1024 * 1024;
const FORMAT: &str = "basalt-chat-v1";
const TOO_BIG: &str = "The transcript is larger than 16 MiB.";
const INVALID: &str = "Choose a Basalt chat JSON file containing messages.";

fn export(title: &str, turns: &[V]) -> Result<Vec<u8>, String> {
    let messages: Vec<_> = turns
        .iter()
        .filter_map(|t| {
            let role = t["role"].as_str()?;
            let content = t["content"].as_str()?;
            (matches!(role, "user" | "assistant") && !content.is_empty()).then_some((role, content))
        })
        .collect();
    if messages.is_empty() {
        return Err("There are no text messages to export.".into());
    }
    let bytes = serde_json::to_vec_pretty(&json!({"format":FORMAT,"title":title,"messages":messages}))
        .map_err(|e| e.to_string())?;
    if bytes.len() > LIMIT {
        return Err(TOO_BIG.into());
    }
    Ok(bytes)
}

fn import(path: &Path) -> Result<V, String> {
    if !path.is_file() {
        return Err(INVALID.into());
    }
    let mut data = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(LIMIT as u64 + 1).read_to_end(&mut data))
        .map_err(|e| e.to_string())?;
    if data.len() > LIMIT {
        return Err(TOO_BIG.into());
    }
    let v: V = serde_json::from_slice(&data).map_err(|_| INVALID)?;
    let messages = list(&v["messages"]);
    if v["format"] != FORMAT || messages.is_empty() {
        return Err(INVALID.into());
    }
    let mut turns = Vec::new();
    for m in messages {
        let [role, content] = list(m) else { return Err(INVALID.into()) };
        if !matches!(text(role), "user" | "assistant") || text(content).is_empty() {
            return Err(INVALID.into());
        }
        turns.push(json!({"role":role,"content":content}));
    }
    let title: String = text(&v["title"]).chars().filter(|c| !c.is_control()).take(120).collect();
    Ok(json!({"title":format!("Imported · {title}"),"turns":turns,"mode":"ask"}))
}

impl Desktop {
    pub(super) fn chat_transfer(&self, cx: &Cx) -> Div {
        let s = &self.s;
        let ready = !s.chat.turns.is_empty() && !s.chat.streaming && !s.waits(false);
        row()
            .flex_wrap()
            .gap(px(8.))
            .child(
                settings_view::face("Import JSON")
                    .id("chat-import")
                    .cursor_pointer()
                    .tooltip(|_, cx| {
                        cx.new(|_| Tip("Open a text transcript as a new chat without a project".into())).into()
                    })
                    .on_click(cx.listener(|_, _, w, cx| Self::import_chat(w, cx))),
            )
            .when(ready, |d| {
                d.child(
                    settings_view::face("Export current chat")
                        .id("chat-export")
                        .cursor_pointer()
                        .tooltip(|_, cx| {
                            cx.new(|_| Tip("Save message text as JSON without attachments or tool activity".into()))
                                .into()
                        })
                        .on_click(cx.listener(|ui, _, _, cx| ui.export_chat(cx))),
                )
                .child(action(
                    cx,
                    "duplicate-chat",
                    settings_view::face("Duplicate current chat"),
                    |s| {
                        s.branch_chat(s.chat.turns.len());
                    },
                ))
            })
    }

    fn import_chat(w: &mut Window, cx: &mut Cx) {
        let path = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import chat JSON".into()),
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = match path.await {
                Ok(Ok(Some(paths))) => {
                    let Some(file) = paths.into_iter().next() else { return };
                    cx.background_executor().spawn(async move { import(&file) }).await
                }
                Ok(Err(e)) => Err(e.to_string()),
                _ => return,
            };
            let _ = this.update_in(cx, |ui, w, cx| {
                match result {
                    Ok(body) => {
                        ui.s.modal = None;
                        ui.s.post("/a/v1/chats", body, |s, v| {
                            s.load_chats();
                            s.open_chat(text(&v["id"]).to_owned());
                        });
                    }
                    Err(e) => ui.s.error = format!("Could not import chat. {e}"),
                }
                ui.sync(w, cx);
            });
        })
        .detach();
    }

    fn export_chat(&mut self, cx: &mut Cx) {
        let dir = dirs::download_dir().or_else(dirs::home_dir).unwrap_or_default();
        let path = cx.prompt_for_new_path(&dir, Some("basalt-chat.json"));
        let data = export(&self.s.chat.title, &self.s.chat.turns);
        cx.spawn(async move |this, cx| {
            let result = match path.await {
                Ok(Ok(Some(file))) => {
                    cx.background_executor()
                        .spawn(async move { basalt_common::util::write_private(&file, &data?) })
                        .await
                }
                Ok(Err(e)) => Err(e.to_string()),
                _ => return,
            };
            let _ = this.update(cx, |ui, cx| {
                match result {
                    Ok(()) => ui.s.notice = "Chat exported.".into(),
                    Err(e) => ui.s.error = format!("Could not export chat. {e}"),
                }
                ui.sync_toast(cx);
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{FORMAT, LIMIT, export, import};
    use serde_json::json;

    #[test]
    fn only_message_text_survives_a_round_trip() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("chat.json");
        let turns = [
            json!({"role":"user","content":"你好","files":["private"]}),
            json!({"role":"tool","content":"private"}),
            json!({"role":"assistant","content":"hello","thinking":"private","calls":["private"]}),
        ];
        let data = export("Hi", &turns).unwrap();
        assert!(!std::str::from_utf8(&data).unwrap().contains("private"));
        std::fs::write(&path, data).unwrap();
        let body = import(&path).unwrap();
        assert!(body["folder"].is_null());
        assert_eq!(body["mode"], "ask");
        assert_eq!(body["turns"], json!([{"role":"user","content":"你好"},{"role":"assistant","content":"hello"}]));
    }

    #[test]
    fn unsupported_roles_invalid_and_oversize_files_are_rejected() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("chat.json");
        for messages in [json!([]), json!([["system", "go"]]), json!([["user", {}]])] {
            std::fs::write(&path, json!({"format":FORMAT,"messages":messages}).to_string()).unwrap();
            assert!(import(&path).is_err());
        }
        std::fs::File::create(&path).unwrap().set_len(LIMIT as u64 + 1).unwrap();
        assert_eq!(import(&path).unwrap_err(), super::TOO_BIG);
    }
}

use crate::state::*;
use basalt_common::attach::{IMAGE_MAX, QUESTION_MAX};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value as V, json};

pub fn join(dir: &str, name: &str) -> String {
    let sep = if dir.starts_with("\\\\") || dir.as_bytes().get(1) == Some(&b':') { '\\' } else { '/' };
    format!("{}{sep}{name}", dir.trim_end_matches(sep))
}
fn attachment(v: &V) -> Result<V, String> {
    let mime = text(&v["mime"]);
    let raw = text(&v["base64"]);
    let name = text(&v["name"]);
    let data = STANDARD.decode(raw).map_err(|e| e.to_string())?;
    let size = data.len();
    if mime.starts_with("image/") {
        if size as u64 > IMAGE_MAX {
            return Err(format!("{name} is larger than {} MB.", IMAGE_MAX >> 20));
        }
        Ok(json!({"name":name,"size":size,"image":format!("data:{mime};base64,{raw}")}))
    } else {
        if size > 256 * 1024 || data.contains(&0) {
            return Err(format!("{name} must be a text file up to 256 KB or an image."));
        }
        Ok(json!({"name":name,"size":size,"text":String::from_utf8_lossy(&data)}))
    }
}
impl State {
    /// A pasted image of any kind: the agent converts one the engine cannot read, and tells it by its bytes.
    pub fn paste_image(&mut self, data: &[u8]) {
        if data.len() as u64 > IMAGE_MAX {
            self.error = format!("Images up to {} MB go with a question.", IMAGE_MAX >> 20);
            return;
        }
        self.convert_image("pasted image", STANDARD.encode(data));
    }
    fn reads_images(&self) -> bool {
        self.model_images(self.chat_model()).unwrap_or(self.server["health"]["images"] != false)
    }
    /// The image through the agent, which refuses what the engine cannot read and cannot be converted.
    fn convert_image(&mut self, name: &str, raw: String) {
        if !self.reads_images() {
            self.error = self.no_images(self.chat_model());
            return;
        }
        let generation = self.chat.generation;
        self.chat.reading_files += 1;
        let body = json!({"name":name,"base64":raw});
        self.request("agent:request", json!(["POST", "/a/v1/attach", body]), move |s, r| {
            if s.chat.generation != generation {
                return;
            }
            s.chat.reading_files -= 1;
            match r.and_then(|v| attachment(&v)) {
                Ok(file) => s.add_attachment(file),
                Err(e) => s.error = e,
            }
        });
    }
    fn add_attachment(&mut self, file: V) {
        if file["image"].is_string() && !self.reads_images() {
            self.error = self.no_images(self.chat_model());
            return;
        }
        let held: u64 = self.chat.files.iter().map(|f| f["size"].as_u64().unwrap_or_default()).sum();
        if held + file["size"].as_u64().unwrap_or_default() > QUESTION_MAX {
            self.error = format!("A question takes files up to {} MB together.", QUESTION_MAX >> 20);
            return;
        }
        self.chat.files.push(file);
        if self.modal.is_none() {
            self.focus = Some("message");
        }
    }
    pub fn attach_many(&mut self, paths: Vec<String>) {
        self.chat.reading_files += paths.len();
        self.attach_next(paths.into_iter());
    }
    fn attach_next(&mut self, mut paths: std::vec::IntoIter<String>) {
        let Some(path) = paths.next() else {
            return;
        };
        let generation = self.chat.generation;
        self.request("agent:request", json!(["GET", format!("/a/v1/fs/read?path={}", encode(&path))]), move |s, r| {
            if s.chat.generation != generation {
                return;
            }
            s.chat.reading_files -= 1;
            match r.and_then(|v| attachment(&v)) {
                Ok(file) => s.add_attachment(file),
                Err(e) => s.error = e,
            }
            s.attach_next(paths);
        });
    }
    pub fn attach_viewer(&mut self) {
        let name = self.field("view-path").rsplit('/').next().unwrap_or_default();
        let v = self.data("viewer");
        let f = if self.data("view-source") == true && v["text"].is_string() {
            let body = text(&v["text"]);
            Ok(json!({"name":name,"size":body.len(),"text":body}))
        } else if let Some(bytes) = v["base64"].as_str() {
            let (name, bytes) = (name.to_owned(), bytes.to_owned());
            self.convert_image(&name, bytes);
            return;
        } else if let Some(body) = v["text"].as_str() {
            Ok(json!({"name":name,"size":body.len(),"text":body}))
        } else {
            Err("No file to attach.".to_owned())
        };
        match f {
            Ok(file) => self.add_attachment(file),
            Err(e) => self.error = e,
        }
    }
    pub fn show_panel(&mut self, panel: Panel) {
        if std::mem::take(&mut self.buddy.opening) {
            if panel == Panel::Salty {
                return;
            }
        } else if panel == Panel::Salty && self.buddy.in_the_way {
            // the panel makes the text field narrower: Salty leaves it first
            self.buddy.opening = true;
            return;
        }
        self.panel = if self.panel == panel { Panel::Closed } else { panel };
        self.refresh_panel();
    }
    pub fn refresh_panel(&mut self) {
        match self.panel {
            Panel::Files => self.refresh_tree(),
            Panel::Changes => self.refresh_changes(),
            Panel::Salty => self.greet_salty(),
            _ => {}
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn image_permissions_and_text_limits_apply_before_sending() {
        let mut s = State::default();
        s.server = json!({"health":{"images":false}});
        s.paste_image(b"abc");
        assert!(s.chat.files.is_empty() && s.outbox.is_empty());
        assert!(s.error.contains("images"));
        s.server["health"]["images"] = json!(true);
        s.paste_image(b"abc");
        let req = s.outbox.pop().unwrap();
        assert_eq!(req["args"], json!(["POST", "/a/v1/attach", {"name":"pasted image","base64":"YWJj"}]));
        s.receive(json!({"id":req["id"],"reply":{"ok":true,"value":{"name":"pasted image","mime":"image/png","base64":"YWJj"}}}));
        assert_eq!(s.chat.files[0]["image"], "data:image/png;base64,YWJj");
        let data = STANDARD.encode(vec![b'x'; 256 * 1024 + 1]);
        assert!(attachment(&json!({"name":"big.txt","base64":data})).is_err());
        assert!(s.outbox.is_empty());
    }
    #[test]
    fn late_attachments_do_not_leak_to_another_chat() {
        let mut s = State::default();
        s.attach_many(vec!["/file".into()]);
        s.open_chat(String::new());
        s.receive(json!({"id":1,"reply":{"ok":true,"value":{"name":"file","base64":"aGk="}}}));
        assert!(s.chat.files.is_empty());
    }
    #[test]
    fn paths_follow_the_folder_platform() {
        assert_eq!(join("C:\\", "data"), "C:\\data");
        assert_eq!(join("/", "data"), "/data");
    }
    #[test]
    fn text_and_image_are_distinct() {
        let mut f = json!({"name":"test","base64":"aGk=","mime":"text/plain"});
        assert_eq!(attachment(&f).unwrap()["text"], "hi");
        f["base64"] = json!("AA==");
        assert!(attachment(&f).is_err());
        f["mime"] = json!("image/png");
        assert_eq!(attachment(&f).unwrap()["image"], "data:image/png;base64,AA==");
    }
}

use crate::state::*;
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
        if size > 10 * 1024 * 1024 {
            return Err(format!("{name} is larger than 10 MB."));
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
    pub fn picker(&mut self, mode: &'static str) {
        self.modal = Some(mode.into());
        self.cache.remove("listing");
        self.fields.remove("filter");
        let api = if mode == "server-folder" { "/m" } else { "/a" };
        self.get(&format!("{api}/v1/fs/places"), move |s, v| {
            if s.modal.as_deref() != Some(mode) {
                return;
            }
            let home =
                if mode == "server-folder" && v["models"].is_string() { text(&v["models"]) } else { text(&v["home"]) };
            s.browse(home.to_owned());
            s.cache.insert("places".into(), v);
        });
    }
    pub fn browse(&mut self, path: String) {
        self.fields.remove("filter");
        self.fields.insert("path", path.clone());
        let mode = self.modal.clone();
        let api = if mode.as_deref() == Some("server-folder") { "/m" } else { "/a" };
        self.get(&format!("{api}/v1/fs/list?path={}", encode(&path)), move |s, v| {
            if mode == s.modal && s.field("path") == path {
                s.cache.insert("listing".into(), v);
            }
        })
    }
    pub fn attach(&mut self, path: &str) {
        let generation = self.chat.generation;
        self.get(&format!("/a/v1/fs/read?path={}", encode(path)), move |s, v| {
            if s.chat.generation != generation {
                return;
            }
            match attachment(&v) {
                Ok(a) if a["image"].is_string() && s.server["health"]["images"] == false => {
                    s.error = "The loaded model does not read images.".into()
                }
                Ok(a) => {
                    s.chat.files.push(a);
                    s.modal = None;
                    s.focus = Some("message")
                }
                Err(e) => s.error = e,
            }
        })
    }
    pub fn show_panel(&mut self, panel: Panel) {
        self.panel = if self.panel == panel { Panel::Closed } else { panel };
        self.refresh_panel();
    }
    pub fn project_get(&mut self, route: &str, key: &'static str) {
        let id = text(&self.chat.folder["id"]).to_owned();
        if id.is_empty() {
            return;
        }
        let path = format!("/a/v1/folders/{}/{route}", encode(&id));
        self.cache.insert(format!("{key}-path"), json!(path));
        self.get(&path.clone(), move |s, v| {
            if s.chat.folder["id"] == id && s.data(&format!("{key}-path")) == &path {
                s.cache.insert(key.into(), v);
            }
        });
    }
    pub fn refresh_panel(&mut self) {
        match self.panel {
            Panel::Files => self.tree(self.field("dir").to_owned()),
            Panel::Changes => {
                self.project_get("git", "git");
                self.project_get("git/commits?skip=0&limit=50", "history")
            }
            Panel::Salty => self.focus = Some("salty"),
            _ => {}
        }
    }
    pub fn tree(&mut self, dir: String) {
        self.project_get(&format!("tree?path={}&depth=1", encode(&dir)), "tree");
        self.fields.insert("dir", dir);
    }
    pub fn git(&mut self, op: &str, body: V) {
        let id = text(&self.chat.folder["id"]);
        let path = format!("/a/v1/folders/{}/git/{op}", encode(id));
        let commit = op == "commit";
        self.post(&path, body, move |s, _| {
            if commit {
                s.fields.remove("commit");
            }
            s.cache.remove("diff");
            s.refresh_panel()
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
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

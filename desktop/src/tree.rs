use crate::state::*;
use serde_json::{Value as V, json};
use std::collections::{BTreeSet, HashMap};

#[derive(Default)]
pub struct Project {
    open: BTreeSet<String>,
    pub changes: crate::changes::Changes,
    pub viewer_generation: u64,
    requests: HashMap<String, u64>,
    serial: u64,
}
fn tree_key(dir: &str) -> String {
    if dir.is_empty() { "tree".into() } else { format!("tree/{dir}") }
}
impl State {
    pub(crate) fn reset_project(&mut self) {
        self.clear_project_item("viewer");
        self.project.open.clear();
        self.project.changes = Default::default();
        self.project.requests.clear();
        self.cache.retain(|key, _| {
            !key.starts_with("tree/")
                && !key.starts_with("diff/")
                && !matches!(
                    key.as_str(),
                    "tree" | "git" | "git-target" | "branches" | "git-error" | "history" | "revision" | "viewer"
                )
        });
        for key in ["commit", "hash", "view-path"] {
            self.fields.remove(key);
        }
    }
    pub fn clear_project_item(&mut self, key: &str) {
        if key == "viewer" {
            self.project.requests.remove("preview-resource");
            self.cache.remove("preview-html");
        }
        self.cache.remove(key);
        self.project.requests.remove(key);
    }
    pub fn project_get(&mut self, route: &str, key: &str) {
        let dest = key.to_owned();
        self.project_read(route, key, move |s, r| match r {
            Ok(v) => {
                s.cache.insert(dest, v);
            }
            Err(e) => {
                s.cache.remove(&dest);
                s.error = e;
            }
        });
    }
    pub(crate) fn project_read(
        &mut self,
        route: &str,
        key: &str,
        done: impl FnOnce(&mut State, Result<V, String>) + 'static,
    ) {
        self.project_request(route, key, None, done)
    }
    pub(crate) fn project_request(
        &mut self,
        route: &str,
        key: &str,
        with_machine: Option<V>,
        done: impl FnOnce(&mut State, Result<V, String>) + 'static,
    ) {
        let id = text(&self.chat.folder["id"]).to_owned();
        if id.is_empty() {
            return;
        }
        let path = format!("/a/v1/folders/{}/{route}", encode(&id));
        let key = key.to_owned();
        self.project.serial += 1;
        let serial = self.project.serial;
        self.project.requests.insert(key.clone(), serial);
        let args = match with_machine {
            Some(body) => json!(["POST", path, body, true]),
            None => json!(["GET", path]),
        };
        self.request("agent:request", args, move |s, r| {
            if s.chat.folder["id"] != id || s.project.requests.get(&key) != Some(&serial) {
                return;
            }
            s.project.requests.remove(&key);
            done(s, r);
        });
    }
    fn load_dir(&mut self, dir: &str) {
        self.project_get(&format!("tree?path={}&depth=1", encode(dir)), &tree_key(dir));
    }
    pub fn toggle_dir(&mut self, dir: String) {
        if self.project.open.remove(&dir) {
            return;
        }
        self.project.open.insert(dir.clone());
        self.load_dir(&dir);
    }
    pub(crate) fn refresh_tree(&mut self) {
        self.load_dir("");
        for dir in self.project.open.clone() {
            self.load_dir(&dir);
        }
        self.refresh_changes();
    }
    pub fn file_rows(&self) -> Vec<(&V, usize, bool)> {
        let mut rows = vec![];
        let mut stack: Vec<_> = list(&self.data("tree")["entries"]).iter().rev().map(|e| (e, 0)).collect();
        while let Some((e, depth)) = stack.pop() {
            let path = text(&e["path"]);
            let open = e["dir"] == true && self.project.open.contains(path);
            rows.push((e, depth, open));
            if open {
                let children = list(&self.data(&tree_key(path))["entries"]);
                stack.extend(
                    children
                        .iter()
                        .rev()
                        .filter(|child| {
                            text(&child["path"]).starts_with(path) && text(&child["path"]).len() > path.len()
                        })
                        .map(|e| (e, depth + 1)),
                );
            }
        }
        rows
    }
    pub fn open_file(&mut self, path: String) {
        let image = matches!(
            path.rsplit('.').next().unwrap_or_default().to_ascii_lowercase().as_str(),
            "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "svg" | "avif" | "ico"
        );
        let suffix = if image { "&bytes=true" } else { "" };
        self.project.viewer_generation += 1;
        self.clear_project_item("viewer");
        self.cache.remove("view-source");
        self.project_read(&format!("file?path={}{suffix}", encode(&path)), "viewer", |s, r| match r {
            Ok(mut v) => {
                if s.field("view-path").to_ascii_lowercase().ends_with(".svg")
                    && let Some(raw) = v["base64"].as_str()
                {
                    use base64::Engine;
                    if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(raw) {
                        v["text"] = json!(String::from_utf8_lossy(&bytes));
                    }
                }
                s.cache.insert("viewer".into(), v);
                if cfg!(target_os = "macos") {
                    s.prepare_html();
                }
            }
            Err(e) => {
                s.cache.insert("viewer".into(), json!({"error":e}));
            }
        });
        self.fields.insert("view-path", path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refresh_and_folder_changes_ignore_stale_results() {
        let mut s = State::default();
        s.chat.folder = json!({"id":"a"});
        s.project_get("git", "git");
        s.project_get("git", "git");
        let reply = |id, branch| json!({"id":id,"reply":{"ok":true,"value":{"branch":branch}}});
        s.receive(reply(2, "new"));
        s.receive(reply(1, "old"));
        assert_eq!(s.data("git")["branch"], "new");
        s.fields.insert("commit", "private".into());
        s.project_get("git", "git");
        s.open_chat(String::new());
        s.chat.folder = json!({"id":"a"});
        s.receive(reply(3, "late"));
        assert!(s.data("git").is_null());
        assert!(s.field("commit").is_empty());
    }
    #[test]
    fn directory_rows_expand_in_place_and_collapse() {
        let mut s = State::default();
        s.chat.folder = json!({"id":"project"});
        s.cache.insert("tree".into(), json!({"entries":[{"dir":true,"path":"src"},{"path":"README"}]}));
        s.toggle_dir("src".into());
        s.receive(json!({"id":1,"reply":{"ok":true,"value":{"entries":[{"path":"src/main.rs"}]}}}));
        let rows = s.file_rows();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1].0["path"], "src/main.rs");
        assert_eq!(rows[1].1, 1);
        s.toggle_dir("src".into());
        assert_eq!(s.file_rows().len(), 2);
    }
}

use crate::{project::join, state::*};
use serde_json::{Value as V, json};
use std::collections::HashSet;

/// One row the picker draws, worked out from the state once and drawn many times.
#[derive(Clone, Debug)]
pub struct PickerRow {
    /// What the row says: a pack's model, when it has one.
    pub title: String,
    pub dir: bool,
    pub selected: bool,
    pub cursor: bool,
    /// A file the mode does not take, drawn dimmed and inert.
    pub inert: bool,
    /// The file's size in bytes, when there is one to show.
    pub size: Option<String>,
}

#[derive(Default)]
pub struct Picker {
    pub chosen: HashSet<String>,
    /// The row under the pointer, if any. Kept in state so a hover colours at once: the row is
    /// only built while it is on screen, and the pointer moves faster than its paint-time hover
    /// state would keep up with.
    pub hovered: Option<usize>,
    pub cursor: Option<usize>,
    anchor: Option<usize>,
    serial: u64,
    pub checking: bool,
    pub opening: Option<std::time::Instant>,
    pub editing_path: bool,
    previous: V,
}
impl State {
    fn models_folder(&self) -> Option<&str> {
        list(&self.data("/m/v1/settings")["model_dirs"])
            .iter()
            .filter(|d| d["path"].as_str().is_some_and(|p| !p.is_empty()))
            .min_by_key(|d| d["writable"] == true)
            .and_then(|d| d["path"].as_str())
    }
    fn picker_request(&mut self, route: String, done: impl FnOnce(&mut Self, V) + 'static) {
        let mode = self.modal.clone();
        let (channel, api) = if matches!(mode.as_deref(), Some("server-folder" | "server-pack")) {
            ("manager:request", "/m")
        } else {
            ("agent:request", "/a")
        };
        self.picks.serial += 1;
        let serial = self.picks.serial;
        self.error.clear();
        self.request(channel, json!(["GET", format!("{api}/v1/fs/{route}")]), move |s, r| {
            if s.modal != mode || s.picks.serial != serial {
                return;
            }
            s.picks.checking = false;
            s.picks.opening = None;
            s.picks.previous = V::Null;
            match r {
                Ok(v) => done(s, v),
                Err(e) => s.error = e,
            }
        });
    }
    pub fn picker(&mut self, mode: &'static str) {
        self.modal = Some(mode.into());
        self.picks = Picker { serial: self.picks.serial, ..Default::default() };
        self.cache.remove("listing");
        self.cache.remove("places");
        self.fields.remove("filter");
        self.fields.remove("path");
        self.focus = Some("filter");
        self.picker_request("places".into(), move |s, v| {
            let home = match mode {
                "server-folder" => s.models_folder().or(v["models"].as_str()),
                "server-pack" => v["models"].as_str(),
                _ => None,
            }
            .filter(|p| !p.is_empty())
            .unwrap_or_else(|| text(&v["home"]));
            if s.field("path").is_empty() {
                s.browse(home.into());
            }
            s.cache.insert("places".into(), v);
        });
    }
    pub fn browse(&mut self, path: String) {
        self.fields.remove("filter");
        self.fields.insert("path", path.clone());
        // Keep the old listing painted until the next reply. It is never a valid selection in flight.
        if let Some(previous) = self.cache.remove("listing") {
            self.picks.previous = previous;
        }
        self.picks.opening = Some(std::time::Instant::now());
        self.picks.editing_path = false;
        self.focus = Some("filter");
        self.picks.chosen.clear();
        self.picks.checking = false;
        self.reset_filter_cursor();
        self.picker_request(format!("list?path={}", encode(&path)), move |s, v| {
            if s.field("path") == path {
                s.fields.insert("path", text(&v["path"]).into());
                s.cache.insert("listing".into(), v);
            }
        });
    }
    pub fn reset_filter_cursor(&mut self) {
        self.picks.cursor = None;
        self.picks.hovered = None;
        self.picks.anchor = None;
    }
    pub fn displayed_listing(&self) -> &V {
        if self.picks.opening.is_some() { &self.picks.previous } else { self.data("listing") }
    }
    pub fn picker_entries(&self) -> Vec<&V> {
        self.filtered_entries(self.data("listing"))
    }
    pub fn filtered_entries<'a>(&self, listing: &'a V) -> Vec<&'a V> {
        let q = self.field("filter").trim().to_lowercase();
        list(&listing["entries"])
            .iter()
            .filter(|v| q.is_empty() || ["name", "model"].iter().any(|k| text(&v[*k]).to_lowercase().contains(&q)))
            .collect()
    }
    /// The rows to draw for `listing`. Pure: callers keep the result while nothing it depends on changes, so a
    /// hover repaint neither rebuilds the rows nor re-reads the listing to check whether they changed.
    pub fn picker_rows(&self, listing: &V) -> Vec<PickerRow> {
        self.filtered_entries(listing)
            .into_iter()
            .enumerate()
            .map(|(i, e)| PickerRow {
                title: match e["model"].as_str() {
                    Some(model) => format!("{model} · {}", text(&e["name"])),
                    None => text(&e["name"]).to_owned(),
                },
                dir: e["kind"] == "dir",
                selected: self.picks.chosen.contains(text(&e["name"])),
                cursor: self.picks.cursor == Some(i),
                // a file the mode does not take is drawn dimmed and inert
                inert: e["kind"] != "dir" && !self.accepts_file(e),
                size: if e["kind"] != "dir" && e["size"].is_number() { Some(bytes(number(&e["size"]))) } else { None },
            })
            .collect()
    }
    pub fn picker_step(&mut self, down: bool) {
        let n = self.picker_entries().len();
        if n == 0 {
            return;
        }
        self.picks.cursor = Some(match self.picks.cursor {
            None if down => 0,
            None => n - 1,
            Some(i) if down => (i + 1).min(n - 1),
            Some(i) => i.saturating_sub(1),
        });
    }
    pub fn picker_enter(&mut self) {
        if let Some(i) = self.picks.cursor {
            self.pick_row(i, false, false, true);
        } else if !self.picks.chosen.is_empty() {
            self.confirm_picker();
        } else if self.picker_entries().len() == 1 {
            self.pick_row(0, false, false, true);
        }
    }
    pub fn accepts_file(&self, e: &V) -> bool {
        e["kind"] == "file"
            && match self.modal.as_deref() {
                Some("server-pack") => text(&e["name"]).to_ascii_lowercase().ends_with(".basalt"),
                Some("attach") => true,
                _ => false,
            }
    }
    pub fn pick_row(&mut self, i: usize, extend: bool, toggle: bool, activate: bool) {
        if self.picks.opening.is_some() || !self.error.is_empty() {
            return;
        }
        let entries = self.picker_entries();
        let Some(e) = entries.get(i) else {
            return;
        };
        let name = text(&e["name"]).to_owned();
        if e["kind"] == "dir" {
            self.browse(join(text(&self.data("listing")["path"]), &name));
            return;
        }
        if !self.accepts_file(e) || self.picks.checking {
            return;
        }
        let multi = self.modal.as_deref() == Some("attach");
        if multi
            && extend
            && let Some(a) = self.picks.anchor.filter(|a| *a < entries.len())
        {
            self.picks.chosen = entries[i.min(a)..=i.max(a)]
                .iter()
                .filter(|e| e["kind"] == "file")
                .map(|e| text(&e["name"]).into())
                .collect();
        } else {
            if !multi || !toggle || activate {
                self.picks.chosen.clear();
            }
            if !self.picks.chosen.remove(&name) {
                self.picks.chosen.insert(name);
            }
            self.picks.anchor = Some(i);
        }
        self.picks.cursor = Some(i);
        if activate {
            self.confirm_picker();
        }
    }
    pub fn confirm_picker(&mut self) {
        let listing = self.data("listing");
        let path = text(&listing["path"]).to_owned();
        if self.picks.opening.is_some()
            || self.picks.checking
            || !self.error.is_empty()
            || path.is_empty()
            || path != self.field("path")
        {
            return;
        }
        if self.modal.as_deref() == Some("server-pack") {
            let Some(e) = list(&listing["entries"])
                .iter()
                .find(|e| self.accepts_file(e) && self.picks.chosen.contains(text(&e["name"])))
            else {
                return;
            };
            let name = text(&e["name"]);
            let file = json!({"path":join(&path,name),"name":e["model"].as_str().unwrap_or(name),"file":name,"model":self.pack_model(name).map(|m|&m["id"])});
            self.picks.checking = true;
            let serial = self.picks.serial;
            self.request("manager:request", json!(["GET", "/m/v1/config"]), move |s, r| {
                if s.modal.as_deref() != Some("server-pack") || serial != s.picks.serial {
                    return;
                }
                s.picks.checking = false;
                match r {
                    Ok(cfg) => s.register_pack(&cfg, &file),
                    Err(e) => s.error = e,
                }
            });
            return;
        }
        if self.modal.as_deref() == Some("attach") {
            let paths: Vec<_> = list(&listing["entries"])
                .iter()
                .filter(|e| e["kind"] == "file" && self.picks.chosen.contains(text(&e["name"])))
                .map(|e| join(&path, text(&e["name"])))
                .collect();
            if !paths.is_empty() {
                self.modal = None;
                self.attach_many(paths);
            }
            return;
        }
        if !matches!(self.modal.as_deref(), Some("server-folder" | "folder" | "project")) || listing["writable"] != true
        {
            return;
        }
        self.picks.checking = true;
        self.picker_request(format!("list?path={}", encode(&path)), move |s, v| {
            if s.field("path") != path {
                return;
            }
            if v["writable"] != true || v["path"] != path {
                s.cache.insert("listing".into(), v);
                s.error = "Choose a writable folder.".into();
                return;
            }
            match s.modal.take().as_deref() {
                Some("server-folder") => s.patch_preferences(json!({"model_dir":path})),
                Some("project") => s.add_project(path),
                _ => s.move_to_folder(path),
            }
        });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn listing() -> State {
        let mut s = State::default();
        s.modal = Some("attach".into());
        s.fields.insert("path", "/demo".into());
        s.cache.insert("listing".into(),json!({"path":"/demo","writable":true,"entries":[{"name":"a","kind":"file"},{"name":"dir","kind":"dir"},{"name":"b","kind":"file","model":"Gemma"},{"name":"c","kind":"file"}]}));
        s
    }
    #[test]
    fn server_pack_is_single_select_and_uses_fresh_config() {
        let mut s = State::default();
        s.models = json!({"catalog":{"models":[{"id":"b","maxContext":1048576}]}});
        s.setup.choices = json!({"setups":[{"model":"b","entry":{"max-context":262144,"kv":"int8","gpu":"0"}}]});
        s.picker("server-pack");
        assert_eq!(s.outbox[0]["channel"], "manager:request");
        s.receive(json!({"id":1,"reply":{"ok":true,"value":{"models":"/packs"}}}));
        s.receive(json!({"id":2,"reply":{"ok":true,"value":{"path":"/packs","entries":[{"kind":"file","name":"no.txt"},{"kind":"file","name":"a.basalt"},{"kind":"file","name":"b.BASALT"}]}}}));
        s.pick_row(0, false, false, true);
        assert!(s.picks.chosen.is_empty());
        s.pick_row(1, false, false, false);
        s.pick_row(2, true, true, false);
        assert_eq!(s.picks.chosen.len(), 1);
        s.confirm_picker();
        s.confirm_picker();
        assert_eq!(s.outbox.len(), 3);
        s.receive(json!({"id":3,"reply":{"ok":true,"value":{"text":"{\"engine\":{\"port\":9123},\"models\":[]}"}}}));
        assert_eq!(s.outbox[3]["args"][0], "PUT");
        let cfg: V = serde_json::from_str(text(&s.outbox[3]["args"][2]["text"])).unwrap();
        assert_eq!(cfg["engine"]["port"], 9123);
        assert_eq!(cfg["models"][0]["model"], "/packs/b.BASALT");
        assert_eq!(cfg["models"][0]["max-context"], 262144);
        assert_eq!(cfg["models"][0]["kv"], "int8");
    }
    #[test]
    fn closing_picker_while_config_loads_prevents_the_write() {
        let mut s = listing();
        s.modal = Some("server-pack".into());
        s.cache.get_mut("listing").unwrap()["entries"][0]["name"] = json!("a.basalt");
        s.pick_row(0, false, false, true);
        s.modal = None;
        s.receive(json!({"id":1,"reply":{"ok":true,"value":{"text":"{}"}}}));
        assert_eq!(s.outbox.len(), 1);
    }
    #[test]
    fn ranges_skip_folders_and_submit_in_listing_order() {
        let mut s = listing();
        s.pick_row(3, false, false, false);
        s.pick_row(0, true, false, false);
        assert_eq!(s.picks.chosen.len(), 3);
        s.pick_row(2, false, true, false);
        s.confirm_picker();
        assert!(s.modal.is_none());
        assert_eq!(s.outbox.len(), 1);
        assert!(text(&s.outbox[0]["args"][1]).ends_with("%2Fdemo%2Fa"));
        s.receive(json!({"id":1,"reply":{"ok":true,"value":{"name":"a","base64":"YQ=="}}}));
        assert!(text(&s.outbox[1]["args"][1]).ends_with("%2Fdemo%2Fc"));
        assert_eq!(s.chat.reading_files, 1);
        s.chat.folder = json!({"id":"folder"});
        s.server = json!({"state":"starting"});
        s.send(false);
        assert!(s.chat.queued.is_none());
        s.receive(json!({"id":2,"reply":{"ok":true,"value":{"name":"c","base64":"Yw=="}}}));
        assert_eq!(s.chat.reading_files, 0);
        assert_eq!(s.chat.files.len(), 2);
    }
    #[test]
    fn recheck_prevents_selecting_a_newly_read_only_folder() {
        let mut s = listing();
        s.modal = Some("folder".into());
        s.confirm_picker();
        s.confirm_picker();
        s.receive(json!({"id":1,"reply":{"ok":true,"value":{"path":"/demo","writable":false}}}));
        assert_eq!(s.outbox.len(), 1);
        assert!(!s.error.is_empty());
        assert!(s.chat.folder.is_null());
    }
    #[test]
    fn filtered_names_match_models_and_ignore_stale_reads() {
        let mut s = listing();
        s.fields.insert("filter", " GEMma ".into());
        assert_eq!(s.picker_entries()[0]["name"], "b");
        s.browse("/same".into());
        s.browse("/same".into());
        s.receive(json!({"id":1,"reply":{"ok":false,"error":"stale"}}));
        assert!(s.error.is_empty());
    }
}

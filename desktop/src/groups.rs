//! The sidebar's projects: the Agent's folders in its order, each with its chats, newest first. The Agent says which
//! folder a chat belongs to, so nothing here compares paths of its own. Worked out when a list arrives, not per frame.
use crate::state::*;
use serde_json::{Value as V, json};
use std::collections::{BTreeSet, HashMap, HashSet};

/// Chats a project shows before "Show more".
const SHOWN: usize = 5;

/// What a chat last said about itself, by its latest event.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Live {
    pub seq: u64,
    pub running: bool,
    pub waiting: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Mark {
    /// No reply runs, but this many commands do.
    Commands(usize),
    Running,
    Waiting,
}
impl Live {
    fn mark(self) -> Option<Mark> {
        // a question of the model waits when nothing runs, too
        if self.waiting { Some(Mark::Waiting) } else { self.running.then_some(Mark::Running) }
    }
}

#[derive(Default)]
pub struct Group {
    /// The Agent's folder; null for the chats saved without one.
    pub folder: V,
    /// What tells it from another project of the same name: the folder it is in.
    pub parent: String,
    /// Places in `State::chats`.
    chats: Vec<usize>,
}

#[derive(Default)]
pub struct Groups {
    list: Vec<Group>,
    /// The group of each chat.
    of: HashMap<String, usize>,
    /// Folded projects, by path: it holds when a folder is opened anew.
    folded: BTreeSet<String>,
    /// Projects that show all of their chats.
    whole: HashSet<String>,
    /// The project the menu or the dialog is about.
    pub selected: String,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Row {
    Project { group: usize, open: bool },
    Chat { at: usize, last: bool },
    More { group: usize, count: usize },
    Less { group: usize },
}

fn key(folder: &V) -> &str {
    text(&folder["path"])
}
/// A folder as a chat keeps it.
fn kept(f: &V) -> V {
    if f.is_null() { V::Null } else { json!({"id":f["id"],"name":f["name"],"path":f["path"]}) }
}
/// The names of the folders above each path, the least that tells them apart.
fn parents(paths: &[&str]) -> Vec<String> {
    let above = |path: &str, depth: usize| {
        let parts: Vec<_> = path.split(['/', '\\']).filter(|p| !p.is_empty()).rev().skip(1).take(depth).collect();
        parts.into_iter().rev().collect::<Vec<_>>().join("/")
    };
    let mut depth = 1;
    loop {
        let names: Vec<_> = paths.iter().map(|p| above(p, depth)).collect();
        if names.iter().collect::<HashSet<_>>().len() == paths.len() || depth == 16 {
            return names;
        }
        depth += 1;
    }
}

impl State {
    pub fn set_chats(&mut self, chats: V) {
        self.merge_listed(&chats);
        self.chats = chats;
        self.regroup();
    }
    pub fn set_folders(&mut self, folders: V) {
        self.folders = folders;
        self.regroup();
    }
    fn regroup(&mut self) {
        let mut groups: Vec<_> =
            list(&self.folders).iter().map(|f| Group { folder: f.clone(), ..Default::default() }).collect();
        let place: HashMap<_, _> =
            groups.iter().enumerate().map(|(i, g)| (text(&g.folder["id"]).to_owned(), i)).collect();
        let mut loose = Group::default();
        let mut of = HashMap::new();
        for (at, c) in list(&self.chats).iter().enumerate() {
            let group = place.get(text(&c["folder"]["id"])).copied();
            of.insert(text(&c["id"]).to_owned(), group.unwrap_or(groups.len()));
            match group {
                Some(i) => groups[i].chats.push(at),
                None => loose.chats.push(at),
            }
        }
        let mut names: HashMap<&str, Vec<usize>> = HashMap::new();
        for (i, f) in list(&self.folders).iter().enumerate() {
            names.entry(text(&f["name"])).or_default().push(i);
        }
        for same in names.into_values().filter(|same| same.len() > 1) {
            let paths: Vec<_> = same.iter().map(|i| key(&list(&self.folders)[*i])).collect();
            for (i, parent) in same.iter().zip(parents(&paths)) {
                groups[*i].parent = parent;
            }
        }
        // the folders and the chats come in two answers: between them a chat's folder may not be known yet
        if !loose.chats.is_empty() && !self.folders.is_null() {
            groups.push(loose);
        }
        for group in &mut groups {
            group.chats.sort_by_key(|&at| !self.pinned(text(&self.chats[at]["id"])));
        }
        (self.groups.list, self.groups.of) = (groups, of);
        if matches!(self.modal.as_deref(), Some("project-options" | "remove-project"))
            && self.selected_project().is_none()
        {
            self.modal = None;
        }
        self.place_draft();
    }
    /// A chat that has not begun is in a project of the list.
    fn place_draft(&mut self) {
        let c = &self.chat;
        let begun = !c.id.is_empty() || !c.turns.is_empty() || c.streaming || self.waits(false);
        if begun || self.chats.is_null() || self.folders.is_null() || self.folder(&c.folder["id"]).is_some() {
            return;
        }
        let folder = self.default_folder();
        if folder["id"] != self.chat.folder["id"] {
            self.set_draft_folder(folder);
        }
    }
    fn folder(&self, id: &V) -> Option<&V> {
        list(&self.folders).iter().find(|f| !id.is_null() && f["id"] == *id)
    }
    /// Where a new chat goes: the open chat's project, else the one of the newest chat, else the first.
    fn default_folder(&self) -> V {
        if self.folders.is_null() {
            return self.chat.folder.clone();
        }
        let newest = || list(&self.chats).iter().find_map(|c| self.folder(&c["folder"]["id"]));
        kept(self.folder(&self.chat.folder["id"]).or_else(newest).or(list(&self.folders).first()).unwrap_or(&V::Null))
    }
    fn set_draft_folder(&mut self, folder: V) {
        self.reset_project();
        self.chat.folder = folder;
        if matches!(self.panel, Panel::Files | Panel::Changes) {
            self.refresh_panel();
        }
    }
    /// An empty chat in `folder`. The chat that was open goes on in the Agent.
    fn begin_chat(&mut self, folder: V) {
        self.opening = None;
        self.leave();
        self.clear_chat();
        self.show_draft(&V::Null);
        self.set_draft_folder(folder);
        if self.page == Page::Chat && !self.chat.folder.is_null() {
            self.focus = Some("message");
        }
    }
    pub(crate) fn new_chat(&mut self) {
        let folder = self.default_folder();
        self.begin_chat(folder);
    }
    pub fn new_chat_in(&mut self, id: &str) {
        let Some(folder) = self.folder(&json!(id)).map(kept) else { return };
        self.go(Page::Chat);
        self.begin_chat(folder);
    }
    /// Choose the project of the chat that is about to begin; what is typed stays.
    pub fn choose_project(&mut self, id: &str) {
        self.modal = None;
        self.focus = Some("message");
        if !self.chat.id.is_empty() || self.chat.streaming || self.chat.folder["id"] == id {
            return;
        }
        if let Some(folder) = self.folder(&json!(id)).map(kept) {
            self.set_draft_folder(folder);
        }
    }
    /// Open the folder at `path` as a project, with a new chat in it.
    pub fn add_project(&mut self, path: String) {
        self.post("/a/v1/folders", json!({"path":path}), |s, v| {
            let mut folders = list(&s.folders).to_vec();
            if !folders.iter().any(|f| f["id"] == v["id"]) {
                folders.insert(0, v.clone());
            }
            s.set_folders(V::Array(folders));
            if s.chat.id.is_empty() && !s.chat.streaming {
                s.go(Page::Chat);
                s.choose_project(text(&v["id"]));
            } else {
                s.new_chat_in(text(&v["id"]));
            }
            s.unfold_for(&v);
            s.load_chats();
        });
    }

    pub fn groups(&self) -> &[Group] {
        &self.groups.list
    }
    /// The project of a menu or a dialog.
    pub fn selected_project(&self) -> Option<&Group> {
        self.groups.list.iter().find(|g| !g.folder.is_null() && g.folder["id"] == self.groups.selected.as_str())
    }
    /// How many chats a project has, and how many of them run now.
    pub fn project_chats(&self, group: &Group) -> (usize, usize) {
        let runs = |at: &&usize| self.live.get(text(&self.chats[**at]["id"])).is_some_and(|l| l.running);
        let running = group.chats.iter().filter(runs).count();
        (group.chats.len(), running)
    }
    /// What a chat's row says besides its title.
    pub fn chat_mark(&self, id: &str) -> Option<Mark> {
        self.live.get(id).and_then(|l| l.mark()).or_else(|| match self.jobs_of(id).len() {
            0 => None,
            n => Some(Mark::Commands(n)),
        })
    }
    /// What the chats of each project say together; one that waits for the user comes first.
    pub fn project_marks(&self) -> Vec<Option<Mark>> {
        let mut marks = vec![None; self.groups.list.len()];
        for id in self.live.keys() {
            if let Some(slot) = self.groups.of.get(id).and_then(|g| marks.get_mut(*g)) {
                *slot = match (self.chat_mark(id), *slot) {
                    (Some(Mark::Commands(a)), Some(Mark::Commands(b))) => Some(Mark::Commands(a + b)),
                    (a, b) => a.max(b),
                };
            }
        }
        marks
    }
    /// The sidebar's rows: an open project shows its newest chats, and whichever is open or running.
    pub fn sidebar_rows(&self) -> Vec<Row> {
        let mut rows = vec![];
        for (group, g) in self.groups.list.iter().enumerate() {
            let open = !g.chats.is_empty() && !self.groups.folded.contains(key(&g.folder));
            rows.push(Row::Project { group, open });
            if !open {
                continue;
            }
            let start = rows.len();
            let long = g.chats.len() > SHOWN + 1;
            let whole = !long || self.groups.whole.contains(key(&g.folder));
            rows.extend(
                g.chats
                    .iter()
                    .enumerate()
                    .filter(|(i, at)| {
                        let id = text(&self.chats[**at]["id"]);
                        whole || *i < SHOWN || self.pinned(id) || id == self.chat.id || self.chat_mark(id).is_some()
                    })
                    .map(|(_, at)| Row::Chat { at: *at, last: false }),
            );
            let count = g.chats.len() - (rows.len() - start);
            if count > 0 {
                rows.push(Row::More { group, count });
            } else if long && whole {
                rows.push(Row::Less { group });
            } else if let Some(Row::Chat { last, .. }) = rows.last_mut() {
                *last = true;
            }
        }
        rows
    }
    pub fn toggle_whole(&mut self, group: usize) {
        let Some(path) = self.groups.list.get(group).map(|g| key(&g.folder).to_owned()) else { return };
        if !self.groups.whole.remove(&path) {
            self.groups.whole.insert(path);
        }
    }
    pub fn toggle_fold(&mut self, group: usize) {
        let Some(path) = self.groups.list.get(group).map(|g| key(&g.folder).to_owned()) else { return };
        if !self.groups.folded.remove(&path) {
            self.groups.folded.insert(path);
        }
        self.store_folds();
    }
    /// Show the chats of a folder's project.
    pub fn unfold_for(&mut self, folder: &V) {
        self.unfold(key(folder));
    }
    fn unfold(&mut self, path: &str) {
        if self.groups.folded.remove(path) {
            self.store_folds();
        }
    }
    fn store_folds(&mut self) {
        let folded = json!(self.groups.folded);
        self.store_choice("folded", folded);
    }
    pub(crate) fn load_folds(&mut self, saved: &V) {
        self.groups.folded = list(saved).iter().map(|p| text(p).to_owned()).collect();
    }

    pub fn open_project_menu(&mut self, id: &str) {
        self.groups.selected = id.into();
        if self.selected_project().is_some() {
            self.menu = false;
            self.modal = Some("project-options".into());
        }
    }
    pub fn project_action(&mut self, remove: bool) {
        if self.modal.as_deref() != Some("project-options") {
            return;
        }
        if remove {
            self.modal = Some("remove-project".into());
        } else {
            let id = self.groups.selected.clone();
            self.modal = None;
            self.new_chat_in(&id);
        }
    }
    /// Remove the selected project. The Agent stops and deletes its chats; the files in the folder stay.
    pub fn confirm_remove_project(&mut self) {
        if self.modal.as_deref() != Some("remove-project") {
            return;
        }
        self.modal = None;
        let Some(g) = self.selected_project() else { return };
        let (id, path) = (text(&g.folder["id"]).to_owned(), key(&g.folder).to_owned());
        let route = format!("/a/v1/folders/{}", encode(&id));
        self.request("agent:request", json!(["DELETE", route]), move |s, r| match r {
            Ok(v) => {
                let gone: HashSet<_> = list(&v["chats"]).iter().map(|c| text(c).to_owned()).collect();
                s.folders = list(&s.folders).iter().filter(|f| f["id"] != id.as_str()).cloned().collect();
                s.unfold(&path);
                s.groups.whole.remove(&path);
                s.forget_chats(|c| gone.contains(c));
                s.load_chats();
            }
            Err(e) => {
                s.error = e;
                // some of its chats may be gone: the list says which
                let had: HashSet<_> = s
                    .groups
                    .list
                    .iter()
                    .filter(|g| g.folder["id"] == id.as_str())
                    .flat_map(|g| &g.chats)
                    .map(|at| text(&s.chats[*at]["id"]).to_owned())
                    .collect();
                s.get("/a/v1/chats", move |s, v| {
                    let left: HashSet<_> = list(&v["chats"]).iter().map(|c| text(&c["id"]).to_owned()).collect();
                    s.forget_chats(|c| had.contains(c) && !left.contains(c));
                    s.set_chats(v["chats"].clone());
                });
            }
        });
    }
    pub fn pinned(&self, id: &str) -> bool {
        self.choice("pinned")[id] == true
    }

    pub fn toggle_pin(&mut self) {
        if self.modal.as_deref() != Some("chat-options") {
            return;
        }
        let id = text(&self.data("selected-chat")["id"]).to_owned();
        self.modal = None;
        if id.is_empty() || !self.groups.of.contains_key(&id) {
            return;
        }
        let mut pins = self.choice("pinned").as_object().cloned().unwrap_or_default();
        if pins.remove(&id).is_none() {
            pins.insert(id, V::Bool(true));
        }
        self.store_choice("pinned", V::Object(pins));
        self.regroup();
    }

    /// Chats the Agent deleted: nothing of them stays here, and an open one makes room for a new chat.
    pub(crate) fn forget_chats(&mut self, gone: impl Fn(&str) -> bool) {
        if let Some(mut pins) = self.choice("pinned").as_object().cloned() {
            let before = pins.len();
            pins.retain(|id, _| !gone(id));
            if pins.len() != before {
                self.store_choice("pinned", V::Object(pins));
            }
        }
        self.live.retain(|id, _| !gone(id));
        if self.opening.as_ref().is_some_and(|o| gone(o.id())) {
            self.opening = None;
        }
        self.forget_drafts(&gone);
        if gone(&self.chat.id) {
            self.new_chat();
        }
        self.due.retain(|id, _| !gone(id));
        self.returned.retain(|id, _| !gone(id));
        self.forget_jobs_of(&gone);
        self.set_chats(list(&self.chats).iter().filter(|c| !gone(text(&c["id"]))).cloned().collect());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(n: &str) -> V {
        json!({"id":format!("f-{n}"),"name":n,"path":format!("/work/{n}")})
    }
    fn chat(id: &str, f: &V) -> V {
        json!({"id":id,"title":id,"folder":f})
    }
    /// Projects a (chats 0 to 8, newest first), b (one chat) and c (none).
    fn listed() -> State {
        let mut s = State::default();
        s.page = Page::Chat;
        s.set_folders(json!([folder("a"), folder("b"), folder("c")]));
        let mut chats: Vec<_> = (0..9).map(|n| chat(&n.to_string(), &folder("a"))).collect();
        chats.insert(3, chat("solo", &folder("b")));
        s.set_chats(V::Array(chats));
        s
    }
    fn reply(s: &mut State, value: V) {
        let id = s.outbox.pop().unwrap()["id"].clone();
        s.receive(json!({"id":id,"reply":{"ok":true,"value":value}}));
    }
    fn status(s: &mut State, id: &str, seq: u64, streaming: bool, waiting: bool) {
        s.agent_event(&json!({"type":"status","chat":id,"seq":seq,"streaming":streaming,"waiting":waiting}));
        s.outbox.clear();
    }
    /// The rows in words.
    fn rows(s: &State) -> Vec<String> {
        let name = |g: usize| s.groups()[g].folder["name"].as_str().unwrap_or("none").to_owned();
        s.sidebar_rows()
            .into_iter()
            .map(|row| match row {
                Row::Project { group, open } => format!("{}{}", name(group), if open { ":" } else { "" }),
                Row::Chat { at, .. } => text(&s.chats[at]["id"]).to_owned(),
                Row::More { count, .. } => format!("{count} more"),
                Row::Less { .. } => "less".into(),
            })
            .collect()
    }

    #[test]
    fn pins_stay_in_their_project_survive_restart_and_leave_with_the_chat() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("composer.json");
        let mut s = listed();
        s.load_composer(file.clone());
        s.open_chat_menu("8");
        s.toggle_pin();
        assert_eq!(rows(&s)[..4], ["a:", "8", "0", "1"]);
        let mut later = State::default();
        later.load_composer(file);
        later.set_folders(s.folders);
        later.set_chats(s.chats);
        assert_eq!(rows(&later)[..4], ["a:", "8", "0", "1"]);
        later.open_chat_menu("8");
        later.toggle_pin();
        assert_eq!(rows(&later)[..4], ["a:", "0", "1", "2"]);
        later.open_chat_menu("8");
        later.toggle_pin();
        later.forget_chats(|id| id == "8");
        assert!(!later.pinned("8"));
    }

    #[test]
    fn a_project_shows_its_newest_chats_and_the_ones_that_matter() {
        let mut s = listed();
        assert_eq!(rows(&s), ["a:", "0", "1", "2", "3", "4", "4 more", "b:", "solo", "c"]);
        s.chat.id = "8".into();
        status(&mut s, "6", 1, true, false);
        assert_eq!(rows(&s)[..9], ["a:", "0", "1", "2", "3", "4", "6", "8", "2 more"]);
        s.toggle_whole(0);
        assert_eq!(rows(&s)[8..11], ["7", "8", "less"]);
        s.toggle_whole(0);
        status(&mut s, "6", 2, false, false);
        assert_eq!(rows(&s)[7], "3 more");
        // one more than it shows is not worth a row that hides it
        s.set_chats((0..6).map(|n| chat(&n.to_string(), &folder("a"))).collect());
        assert_eq!(rows(&s), ["a:", "0", "1", "2", "3", "4", "5", "b", "c"]);
    }
    #[test]
    fn chats_without_a_folder_are_kept_together_at_the_end() {
        let mut s = listed();
        let mut chats = list(&s.chats).to_vec();
        chats.push(chat("old", &V::Null));
        s.set_chats(V::Array(chats));
        assert_eq!(rows(&s)[8..], ["solo", "c", "none:", "old"]);
        s.toggle_fold(3);
        assert_eq!(rows(&s)[10..], ["none"]);
        // the chats are never shown as such only because the folders are still on their way
        let mut s = State::default();
        s.set_chats(json!([chat("0", &folder("a"))]));
        assert!(rows(&s).is_empty());
        s.set_folders(json!([folder("a")]));
        assert_eq!(rows(&s), ["a:", "0"]);
    }
    #[test]
    fn the_latest_event_or_list_says_what_a_chat_does() {
        let mut s = listed();
        status(&mut s, "0", 5, true, true);
        status(&mut s, "0", 4, true, false);
        assert_eq!(s.chat_mark("0"), Some(Mark::Waiting));
        // an older list changes nothing, a newer one does
        let list_at = |seq: u64, waiting: bool| {
            let mut c = chat("0", &folder("a"));
            c["seq"] = json!(seq);
            c["streaming"] = json!(true);
            c["waiting"] = json!(waiting);
            json!([c, chat("solo", &folder("b"))])
        };
        s.set_chats(list_at(3, false));
        assert_eq!(s.chat_mark("0"), Some(Mark::Waiting));
        s.set_chats(list_at(6, false));
        assert_eq!(s.chat_mark("0"), Some(Mark::Running));
        // text events carry it too, for a chat that is not open
        s.agent_event(
            &json!({"type":"turns","chat":"solo","seq":1,"from":0,"len":0,"turns":[],"streaming":true,"waiting":true}),
        );
        assert_eq!(s.project_marks(), [Some(Mark::Running), Some(Mark::Waiting), None]);
        status(&mut s, "solo", 2, false, false);
        assert_eq!(s.project_marks(), [Some(Mark::Running), None, None]);
    }
    #[test]
    fn folding_is_remembered_and_a_sent_or_opened_chat_unfolds() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("composer.json");
        let mut s = State::default();
        s.load_composer(file.clone());
        let filled = listed();
        s.set_folders(filled.folders.clone());
        s.set_chats(filled.chats.clone());
        s.toggle_fold(0);
        s.toggle_sidebar();
        let mut again = State::default();
        again.load_composer(file.clone());
        assert!(again.side_off);
        // the folder has another id after it was opened anew
        let mut moved = folder("a");
        moved["id"] = json!("f-new");
        again.set_folders(json!([moved, folder("b")]));
        again.set_chats(json!([chat("0", &moved), chat("solo", &folder("b"))]));
        assert_eq!(rows(&again), ["a", "b:", "solo"]);
        again.outbox.clear();
        again.open_chat("0".into());
        reply(&mut again, json!({"id":"0","folder":moved,"turns":[]}));
        assert_eq!(rows(&again), ["a:", "0", "b:", "solo"]);
        let mut last = State::default();
        last.load_composer(file);
        assert!(last.groups.folded.is_empty());
    }
    #[test]
    fn a_new_chat_goes_to_the_open_chats_project() {
        let mut s = listed();
        // at the start: where the newest chat is
        assert_eq!(s.chat.folder["id"], "f-a");
        s.chat = Default::default();
        s.chat.id = "solo".into();
        s.chat.folder = folder("b");
        s.open_chat(String::new());
        assert_eq!((s.chat.id.as_str(), &s.chat.folder), ("", &folder("b")));
        assert_eq!(s.focus, Some("message"));
        s.new_chat_in("f-c");
        assert_eq!(s.chat.folder, folder("c"));
        s.open_chat(String::new());
        assert_eq!(s.chat.folder["id"], "f-c", "it stays there");
        // another project, with what is typed
        s.fields.insert("message", "draft".into());
        s.choose_project("f-a");
        assert_eq!((s.field("message"), &s.chat.folder["id"]), ("draft", &json!("f-a")));
        // without any chat, the first project; without any project, none
        let mut s = State::default();
        s.set_chats(json!([]));
        s.set_folders(json!([folder("b"), folder("a")]));
        assert_eq!(s.chat.folder["id"], "f-b");
        s.set_folders(json!([]));
        assert!(s.chat.folder.is_null());
    }
    #[test]
    fn a_folder_added_from_the_sidebar_leaves_the_open_chat_where_it_is() {
        let mut s = listed();
        s.chat.id = "0".into();
        s.chat.folder = folder("a");
        s.chat.streaming = true;
        s.outbox.clear();
        s.add_project("/work/new".into());
        assert_eq!(s.outbox.last().unwrap()["args"], json!(["POST","/a/v1/folders",{"path":"/work/new"}]));
        reply(&mut s, folder("new"));
        assert!(s.outbox.iter().all(|r| r["args"][0] == "GET"), "{:?}", s.outbox);
        assert_eq!((s.chat.id.as_str(), &s.chat.folder["id"]), ("", &json!("f-new")));
        assert_eq!(rows(&s)[0], "new", "shown before the lists are read again");
        // in a new chat the typed text stays
        s.fields.insert("message", "draft".into());
        s.outbox.clear();
        s.add_project("/work/b".into());
        reply(&mut s, folder("b"));
        assert_eq!((s.field("message"), &s.chat.folder["id"]), ("draft", &json!("f-b")));
        assert_eq!(list(&s.folders).iter().filter(|f| f["id"] == "f-b").count(), 1);
    }
    fn remove(s: &mut State, id: &str) {
        s.open_project_menu(id);
        s.project_action(true);
        s.outbox.clear();
        s.confirm_remove_project();
        s.confirm_remove_project();
        assert_eq!(s.outbox.len(), 1, "asked once");
        assert_eq!(s.outbox[0]["args"], json!(["DELETE", format!("/a/v1/folders/{id}")]));
    }
    #[test]
    fn removing_the_open_project_leaves_a_new_chat_in_another() {
        let mut s = listed();
        s.chat.id = "0".into();
        s.chat.folder = folder("a");
        s.toggle_fold(0);
        status(&mut s, "1", 3, true, false);
        status(&mut s, "solo", 3, true, false);
        remove(&mut s, "f-a");
        reply(&mut s, json!({"chats":["0","1","2","3","4","5","6","7","8"]}));
        assert_eq!(rows(&s), ["b:", "solo", "c"]);
        assert_eq!((s.chat.id.as_str(), &s.chat.folder["id"]), ("", &json!("f-b")));
        assert!(s.chat_mark("1").is_none() && s.chat_mark("solo").is_some());
        assert!(s.groups.folded.is_empty());
        // the end of its reply arrives after it: nothing of the chat comes back
        status(&mut s, "1", 4, false, false);
        assert!(!s.groups.of.contains_key("1"));
        // a project that is not open leaves the open chat alone
        s.chat.id = "solo".into();
        s.chat.folder = folder("b");
        remove(&mut s, "f-c");
        reply(&mut s, json!({"chats":[]}));
        assert_eq!((s.chat.id.as_str(), rows(&s).len()), ("solo", 2));
        // a question about a project that is gone goes with it
        s.open_project_menu("f-b");
        s.project_action(true);
        let folders = s.folders.clone();
        s.set_folders(json!([]));
        assert!(s.modal.is_none());
        s.set_folders(folders);
        // the last one leaves the first-run screen, and from another page the keyboard stays there
        s.page = Page::Models;
        s.focus = None;
        remove(&mut s, "f-b");
        reply(&mut s, json!({"chats":["solo"]}));
        assert!(rows(&s).is_empty() && s.chat.id.is_empty() && s.chat.folder.is_null());
        assert_eq!((s.page, s.focus), (Page::Models, None));
    }
    /// The open chat streams; another is due and a message to it was refused.
    fn with_something_waiting(s: &mut State) {
        s.chat.id = "0".into();
        s.chat.folder = folder("a");
        s.chat.streaming = true;
        s.due.insert("1".into(), "m".into());
        s.returned.insert("1".into(), vec![json!({"text":"later"})]);
    }
    fn nothing_of_the_deleted_chats_waits(s: &State) {
        assert!(s.due.is_empty() && s.returned.is_empty());
    }
    #[test]
    fn a_deleted_chat_keeps_nothing_that_waits() {
        let mut s = listed();
        with_something_waiting(&mut s);
        s.forget_chats(|c| c == "1");
        nothing_of_the_deleted_chats_waits(&s);
        s.forget_chats(|c| c == "0");
        assert!(s.chat.id.is_empty() && !s.waits(false));
    }
    #[test]
    fn a_removed_project_keeps_nothing_that_waits_in_its_chats() {
        let mut s = listed();
        with_something_waiting(&mut s);
        remove(&mut s, "f-a");
        reply(&mut s, json!({"chats":["0","1","2","3","4","5","6","7","8"]}));
        nothing_of_the_deleted_chats_waits(&s);
        assert!(s.chat.id.is_empty());
    }
    #[test]
    fn a_removal_that_fails_keeps_the_project_with_what_is_left() {
        let mut s = listed();
        s.chat.id = "0".into();
        s.chat.folder = folder("a");
        remove(&mut s, "f-a");
        let id = s.outbox.pop().unwrap()["id"].clone();
        s.receive(json!({"id":id,"reply":{"ok":false,"error":"1 of 9 chats could not be deleted"}}));
        assert!(s.error.contains("1 of 9"));
        assert_eq!(s.outbox.last().unwrap()["args"], json!(["GET", "/a/v1/chats"]));
        reply(&mut s, json!({"chats":[chat("5", &folder("a")), chat("solo", &folder("b"))]}));
        assert_eq!(rows(&s), ["a:", "5", "b:", "solo", "c"]);
        assert_eq!((s.chat.id.as_str(), &s.chat.folder["id"]), ("", &json!("f-a")), "the open chat is gone");
        assert!(s.error.contains("1 of 9"), "still said");
        // a chat the list does not have for another reason (it was never saved) stays open
        s.chat.id = "unsaved".into();
        remove(&mut s, "f-c");
        let id = s.outbox.pop().unwrap()["id"].clone();
        s.receive(json!({"id":id,"reply":{"ok":false,"error":"no"}}));
        reply(&mut s, json!({"chats":[]}));
        assert_eq!(s.chat.id, "unsaved");
    }
    #[test]
    fn projects_of_one_name_say_the_folder_they_are_in() {
        let mut s = State::default();
        let named = |path: &str| json!({"id":path,"name":path.rsplit(['/', '\\']).next(),"path":path});
        s.set_folders(json!([
            named("/w/shop/web"),
            named("/w/admin/web"),
            named("/w/api"),
            named(r"C:\one\src\app"),
            named(r"C:\two\src\app")
        ]));
        let parents: Vec<_> = s.groups().iter().map(|g| g.parent.as_str()).collect();
        assert_eq!(parents, ["shop", "admin", "", "one/src", "two/src"]);
    }
}

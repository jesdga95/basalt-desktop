//! Commands that go on in the background of a chat: what the Agent says of them, what the user does with them, reading
//! what they print, and the question before quitting ends them.
use crate::state::*;
use serde_json::{Value as V, json};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// How a chat calls the whole output of a command, as the model does.
const OUTPUT: &str = "output:";
/// How much of an output the panel shows: its end.
const SHOWN: usize = 1 << 20;
/// How often an open output is read again while its command prints.
const AGAIN: Duration = Duration::from_secs(1);
/// The question before quitting.
pub const QUIT: &str = "quit-jobs";

#[derive(Default)]
pub struct Jobs {
    /// What runs in the background, by chat, the oldest first. A chat with nothing running is not in it.
    chats: HashMap<String, Vec<V>>,
    /// When the open output was last asked for, and how much the command had printed.
    read: Option<(Instant, u64)>,
    /// Counts the answers, so that the panel takes each one once.
    answers: u64,
    /// The restart that waits for the answer to the question before quitting.
    restart: bool,
}

/// A running time as a clock shows it: 0:07, 2:14, 1:02:14.
pub fn clock(seconds: u64) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// How long a command has run, with its time limit when it has one: "2:14 of 10:00".
pub fn ran(job: &V, now: u64) -> String {
    let ran = clock(now.saturating_sub(job["started"].as_u64().unwrap_or(now)) / 1000);
    match job["limit"].as_u64() {
        Some(limit) => format!("{ran} of {}", clock(limit)),
        None => ran,
    }
}

/// Milliseconds since the epoch, as the Agent on this computer counts them.
pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

impl State {
    /// What runs in the background of a chat.
    pub fn jobs_of(&self, chat: &str) -> &[V] {
        self.jobs.chats.get(chat).map_or(&[], Vec::as_slice)
    }

    /// The command of the open chat that goes by `name`, while it runs.
    pub fn job(&self, name: &str) -> Option<&V> {
        self.jobs_of(&self.chat.id).iter().find(|j| j["id"] == name)
    }

    /// Everything that runs in the background, the open chat's first.
    pub fn all_jobs(&self) -> Vec<&V> {
        let mut chats: Vec<_> = self.jobs.chats.iter().collect();
        chats.sort_by_key(|(id, _)| (**id != self.chat.id, (*id).clone()));
        chats.into_iter().flat_map(|(_, jobs)| jobs).collect()
    }

    /// The Agent's list of a chat, which replaces the one before.
    pub(crate) fn set_jobs(&mut self, chat: &str, jobs: &V) {
        let jobs = list(jobs).to_vec();
        let before = self.jobs_of(chat).len();
        let ended = jobs.len() < before;
        if jobs.is_empty() {
            self.jobs.chats.remove(chat);
        } else {
            self.jobs.chats.insert(chat.into(), jobs);
        }
        if chat == self.chat.id {
            self.read_output_again();
            // a build leaves files; the end of a reply looks for them by itself
            if ended && !self.chat.streaming && matches!(self.panel, Panel::Files | Panel::Changes) {
                self.refresh_panel();
            }
        }
        if self.modal.as_deref() == Some(QUIT) && self.jobs.chats.is_empty() {
            // the last one ended by itself: nothing is left to ask
            self.quit_with_jobs();
        }
    }

    /// The list of chats names a chat's commands and no more: what is known of one that still runs stays.
    pub(crate) fn set_jobs_listed(&mut self, chat: &str, names: &V) {
        let known = self.jobs_of(chat);
        let jobs: Vec<V> =
            list(names).iter().map(|n| known.iter().find(|j| j["id"] == n["id"]).unwrap_or(n).clone()).collect();
        self.set_jobs(chat, &V::Array(jobs));
    }

    /// The Agent is a new one, or the app missed events: the next list says what runs.
    pub(crate) fn forget_jobs(&mut self) {
        self.jobs.chats.clear();
    }

    /// The Agent ends the commands of a deleted chat.
    pub(crate) fn forget_jobs_of(&mut self, gone: &impl Fn(&str) -> bool) {
        self.jobs.chats.retain(|chat, _| !gone(chat));
    }

    fn act_on_job(&mut self, which: V, action: &str) {
        let mut body = which;
        body["action"] = json!(action);
        let route = format!("/a/v1/chats/{}/jobs", encode(&self.chat.id));
        self.post(&route, body, |_, _| {});
    }

    /// Stop a command that runs in the background of the open chat.
    pub fn stop_job(&mut self, id: &str) {
        for j in self.jobs.chats.get_mut(&self.chat.id).into_iter().flatten().filter(|j| j["id"] == id) {
            // said at once: a command may take two seconds to leave
            j["stopping"] = json!(true);
        }
        self.act_on_job(json!({"id":id}), "stop");
    }

    /// Stop only the command the reply waits for (it goes on with what was printed), or let the reply go on without it.
    pub fn release_command(&mut self, call: &str, stop: bool) {
        self.act_on_job(json!({"call":call}), if stop { "stop" } else { "background" });
    }

    /// Show all a command printed in the panel, up to now. It follows the command while that runs.
    pub fn open_output(&mut self, name: &str) {
        let name = name.trim_start_matches(OUTPUT);
        if self.page != Page::Chat {
            self.go(Page::Chat);
        }
        self.panel = Panel::Files;
        self.chat.panel_chosen = true;
        self.clear_project_item("viewer");
        self.cache.remove("view-source");
        self.fields.insert("view-path", format!("{OUTPUT}{name}"));
        self.project.viewer_generation += 1;
        self.jobs.read = None;
        self.read_output(name.to_owned());
    }

    /// The name of the output the panel shows.
    pub fn open_output_name(&self) -> Option<&str> {
        self.field("view-path").strip_prefix(OUTPUT)
    }

    fn read_output(&mut self, name: String) {
        let printed = self.job(&name).map_or(0, |j| j["bytes"].as_u64().unwrap_or_default());
        self.jobs.read = Some((Instant::now(), printed));
        let chat = self.chat.id.clone();
        let route = format!("/a/v1/chats/{}/output/{}?last={SHOWN}", encode(&chat), encode(&name));
        self.request("agent:request", json!(["GET", route]), move |s, r| {
            if s.chat.id != chat || s.open_output_name() != Some(&name) {
                return;
            }
            s.jobs.answers += 1;
            let mut v = r.unwrap_or_else(|e| json!({"error":e}));
            v["answer"] = json!(s.jobs.answers);
            s.cache.insert("viewer".into(), v);
        });
    }

    /// An open output is read again when its command printed more: at most every second, and once at its end.
    fn read_output_again(&mut self) {
        let (Some(name), Some((at, printed))) = (self.open_output_name(), self.jobs.read) else { return };
        let more = match self.job(name) {
            Some(j) => j["bytes"].as_u64().unwrap_or_default() > printed && at.elapsed() >= AGAIN,
            None => printed != u64::MAX,
        };
        if more {
            let (name, ended) = (name.to_owned(), self.job(name).is_none());
            self.read_output(name);
            if ended {
                self.jobs.read = Some((Instant::now(), u64::MAX));
            }
        }
    }

    /// Whether the app may end now. With commands in the background it asks first, once.
    pub fn may_quit(&mut self) -> bool {
        if self.jobs.chats.is_empty() {
            return true;
        }
        if !self.page.shell() {
            self.go(Page::Chat);
        }
        self.jobs.restart = false;
        self.modal = Some(QUIT.into());
        false
    }

    /// The same question before the restart that installs an update. True when there is nothing to ask.
    pub(crate) fn may_restart(&mut self) -> bool {
        let free = self.may_quit();
        self.jobs.restart = !free;
        free
    }

    pub fn restarts_after_jobs(&self) -> bool {
        self.jobs.restart
    }

    /// Stop them and quit: the Agent ends everything it started when it closes.
    pub fn quit_with_jobs(&mut self) {
        self.modal = None;
        self.jobs.chats.clear();
        if std::mem::take(&mut self.jobs.restart) {
            self.restart_updated();
        } else {
            self.quit = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(id: &str, bytes: u64) -> V {
        json!({"id":id,"command":"npm run dev","started":1_000,"bytes":bytes,"tail":"ready"})
    }
    fn open() -> State {
        let mut s = State::default();
        s.page = Page::Chat;
        s.chat.id = "a".into();
        s
    }
    fn routes(s: &State) -> Vec<String> {
        s.outbox.iter().map(|r| format!("{} {}", text(&r["args"][0]), text(&r["args"][1]))).collect()
    }

    #[test]
    fn times_read_like_a_clock_and_name_the_limit() {
        assert_eq!([7, 134, 3734].map(clock), ["0:07", "2:14", "1:02:14"]);
        assert_eq!(ran(&job("run-1", 0), 135_000), "2:14");
        assert_eq!(ran(&json!({"started":0,"limit":600}), 134_000), "2:14 of 10:00");
        assert_eq!(ran(&json!({"started":9_000}), 1_000), "0:00", "a clock that was set back");
    }

    #[test]
    fn a_stop_shows_at_once_and_the_next_list_wins() {
        let mut s = open();
        s.set_jobs("a", &json!([job("run-1", 0), job("run-2", 0)]));
        s.stop_job("run-2");
        assert_eq!(s.job("run-2").unwrap()["stopping"], true);
        assert!(s.job("run-1").unwrap()["stopping"].is_null());
        assert_eq!(s.outbox[0]["args"], json!(["POST","/a/v1/chats/a/jobs",{"id":"run-2","action":"stop"}]));
        s.set_jobs("a", &json!([job("run-1", 0)]));
        assert!(s.job("run-2").is_none() && s.job("run-1").is_some());
        s.release_command("call_1", false);
        assert_eq!(s.outbox[1]["args"][2], json!({"call":"call_1","action":"background"}));
    }

    #[test]
    fn an_open_output_follows_its_command_to_the_end_and_no_further() {
        let mut s = open();
        s.set_jobs("a", &json!([job("run-1", 10)]));
        s.open_output("run-1");
        assert_eq!(routes(&s), [format!("GET /a/v1/chats/a/output/run-1?last={SHOWN}")]);
        assert_eq!(s.panel, Panel::Files);
        s.receive(json!({"id":s.outbox[0]["id"],"reply":{"ok":true,"value":{"text":"one"}}}));
        assert_eq!(s.data("viewer")["text"], "one");
        s.outbox.clear();
        // nothing new, then something new too soon after the last look
        s.set_jobs("a", &json!([job("run-1", 10)]));
        s.set_jobs("a", &json!([job("run-1", 20)]));
        assert!(s.outbox.is_empty());
        s.jobs.read = Some((Instant::now() - AGAIN, 10));
        s.set_jobs("a", &json!([job("run-1", 20)]));
        assert_eq!(s.outbox.len(), 1);
        // the end is read once, however soon it comes
        s.set_jobs("a", &json!([]));
        s.set_jobs("a", &json!([]));
        assert_eq!(s.outbox.len(), 2);
        // another file is open by now: a late answer does not replace it
        let late = s.outbox[1]["id"].clone();
        s.fields.insert("view-path", "a.rs".into());
        s.receive(json!({"id":late,"reply":{"ok":true,"value":{"text":"late"}}}));
        assert_eq!(s.data("viewer")["text"], "one");
    }

    #[test]
    fn the_list_of_chats_keeps_the_time_and_output_of_a_running_command() {
        let mut s = open();
        s.set_jobs("a", &json!([job("run", 5), job("over", 5)]));
        let names = json!([{"id":"run","command":"npm run dev"},{"id":"new","command":"make"}]);
        s.merge_listed(&json!([{"id":"a","seq":9,"streaming":false,"waiting":false,"jobs":names}]));
        let jobs = s.jobs_of("a");
        assert_eq!(jobs[0], job("run", 5));
        assert_eq!(jobs[1]["id"], "new");
        assert_eq!(jobs.len(), 2, "one that ended goes");
    }

    #[test]
    fn quitting_asks_once_when_something_runs_in_any_chat() {
        let mut s = open();
        assert!(s.may_quit() && s.modal.is_none());
        s.set_jobs("b", &json!([job("run-1", 0)]));
        assert!(!s.may_quit());
        assert!(!s.may_quit(), "a second try does not get around the question");
        assert_eq!(s.modal.as_deref(), Some(QUIT));
        assert_eq!(s.all_jobs().len(), 1);
        s.modal = None;
        assert!(!s.quit, "cancelled");
        s.may_quit();
        s.quit_with_jobs();
        assert!(s.quit && s.modal.is_none() && s.may_quit());
        // it ends by itself while the question is open
        let mut s = open();
        s.set_jobs("a", &json!([job("run-1", 0)]));
        s.may_quit();
        s.set_jobs("a", &json!([]));
        assert!(s.quit);
    }

    #[test]
    fn a_restart_for_an_update_asks_too_and_then_restarts() {
        let mut s = open();
        s.receive(json!({"event":"update","data":{"state":"ready","version":"1.1.0"}}));
        s.set_jobs("a", &json!([job("run-1", 0)]));
        s.restart_updated();
        assert_eq!(s.modal.as_deref(), Some(QUIT));
        assert!(s.restarts_after_jobs() && s.outbox.is_empty());
        s.quit_with_jobs();
        assert_eq!(s.outbox.iter().filter(|r| r["channel"] == "update:restart").count(), 1);
        assert!(!s.quit, "the answer to the restart quits");
    }
}

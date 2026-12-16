//! Remove Basalt: one dialog with two switches (models, chats), its progress in the same card, then the result. The
//! service host does the removal (host/uninstall.rs); this holds what the dialog shows and the words it uses.
use crate::state::*;
use serde_json::{Value as V, json};
use std::path::Path;

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    #[default]
    Closed,
    /// The two switches, Cancel and Remove.
    Form,
    /// Switches locked, the footer shows the step and the bar.
    Running,
    /// What was removed, what stays, the OS's last step and Quit.
    Done,
}

#[derive(Default)]
pub struct Uninstall {
    pub phase: Phase,
    pub models: bool,
    pub chats: bool,
    /// From `remove:plan`: `{machines[{id,name,kind,reachable,os,root,parts,model_dirs}], app{bytes,chats,chats_dir},
    /// last_step}`. Null while it loads.
    pub plan: V,
    /// The running step: `{step, done, total}`.
    pub progress: V,
    /// From `remove:run`: `{freed, problems[{kind,machine,name,...}]}`, added up over tries.
    pub result: V,
    /// What has been freed in earlier tries.
    freed_before: f64,
    pub copied: bool,
}

impl Uninstall {
    /// Once removal starts, the app talks to no Manager or Agent except through the removal.
    pub fn locked(&self) -> bool {
        matches!(self.phase, Phase::Running | Phase::Done)
    }
}

const PARTS: [&str; 3] = ["engine", "caches", "manager"];

fn and_list(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

fn remote(m: &V) -> bool {
    m["kind"] != "local"
}

/// The paired machines' names besides this computer.
pub fn boxes(machines: &V) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for m in list(machines).iter().filter(|m| remote(m)) {
        let name = text(&m["name"]).to_owned();
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

/// "this computer and jay": where Basalt is removed from.
pub fn places(machines: &V) -> String {
    let mut all = vec!["this computer".to_owned()];
    all.extend(boxes(machines));
    and_list(&all)
}

/// The dialog's one sentence.
pub fn summary(machines: &V) -> String {
    format!("Removes the engine, NVIDIA libraries, caches, the Manager and Basalt's app data, on {}.", places(machines))
}

/// The models Basalt downloaded, on every machine it reached.
pub fn models_bytes(plan: &V) -> f64 {
    list(&plan["machines"]).iter().map(|m| number(&m["parts"]["models"])).sum()
}

pub fn chats_bytes(plan: &V) -> f64 {
    number(&plan["app"]["chats"])
}

/// What removing frees with these switches.
pub fn frees(plan: &V, models: bool, chats: bool) -> f64 {
    let machines: f64 =
        list(&plan["machines"]).iter().map(|m| PARTS.iter().map(|p| number(&m["parts"][p])).sum::<f64>()).sum();
    machines
        + number(&plan["app"]["bytes"])
        + if models { models_bytes(plan) } else { 0. }
        + if chats { chats_bytes(plan) } else { 0. }
}

/// "12.4 of 95.3 GB": both in the total's unit, one decimal for GB.
pub fn progress_text(done: f64, total: f64) -> String {
    if total >= 1e9 {
        format!("{:.1} of {:.1} GB", done / 1e9, total / 1e9)
    } else {
        format!("{:.0} of {:.0} MB", done / 1e6, total / 1e6)
    }
}

/// The bar's fill, from the same two numbers as the text.
pub fn fraction(done: f64, total: f64) -> f32 {
    if total <= 0. { 0. } else { (done / total).clamp(0., 1.) as f32 }
}

fn dirs_text(m: &V, here: bool, filter: impl Fn(&V) -> bool) -> Option<String> {
    let paths: Vec<String> =
        list(&m["model_dirs"]).iter().filter(|d| filter(d)).map(|d| text(&d["path"]).to_owned()).collect();
    if paths.is_empty() {
        return None;
    }
    let paths = and_list(&paths);
    Some(if here { paths } else { format!("{paths} on {}", text(&m["name"])) })
}

/// Where models stay: all of them without "remove models", or those Basalt did not download with it. Chats that
/// stay get their own sentence.
pub fn kept_line(plan: &V, models: bool, chats: bool) -> String {
    let machines = list(&plan["machines"]);
    let at: Vec<String> = machines
        .iter()
        .filter(|m| m["reachable"] == true)
        .filter_map(|m| dirs_text(m, !remote(m), |d| !models || d["others"] == true))
        .collect();
    let mut line = match (models, at.is_empty()) {
        (false, false) => format!("Models are still in {}.", and_list(&at)),
        (true, false) => format!("Models Basalt did not download are still in {}.", and_list(&at)),
        (true, true) => "Models were removed too.".into(),
        (false, true) => String::new(),
    };
    if !chats && chats_bytes(plan) > 0. {
        line = format!("{line} Chats are still in {}.", text(&plan["app"]["chats_dir"])).trim_start().to_owned();
    }
    line
}

fn part_words(part: &str) -> &'static str {
    match part {
        "engine" => "engine files",
        "caches" => "cache files",
        "models" => "model files",
        "chats" => "chats",
        _ => "Basalt files",
    }
}

/// One line per kind of problem: boxes that did not answer, files a program holds open, anything else.
pub fn problem_lines(result: &V) -> Vec<String> {
    let problems = list(&result["problems"]);
    let names = |kind: &str| -> Vec<String> {
        let mut v: Vec<String> = Vec::new();
        for p in problems.iter().filter(|p| p["kind"] == kind) {
            let name = text(&p["name"]).to_owned();
            if !v.contains(&name) {
                v.push(name);
            }
        }
        v
    };
    let mut lines = Vec::new();
    let away = names("unreachable");
    if !away.is_empty() {
        let verb = if away.len() == 1 { "did" } else { "do" };
        lines.push(format!("{} {verb} not answer, so Basalt is still installed there.", and_list(&away)));
    }
    if let Some(p) = problems.iter().find(|p| p["kind"] == "in_use") {
        let words = part_words(text(&p["part"]));
        let place = if p["remote"] == true { format!(" on {}", text(&p["name"])) } else { String::new() };
        lines.push(match p["program"].as_str() {
            Some(program) => format!("{program} (process {}) has {words} open{place}, so they stay.", p["pid"]),
            None => format!("Some {words}{place} are in use, so they stay."),
        });
    }
    if let Some(p) = problems.iter().find(|p| p["kind"] == "failed") {
        let place = if p["remote"] == true { format!(" on {}", text(&p["name"])) } else { String::new() };
        lines.push(format!("Some {}{place} could not be removed: {}", part_words(text(&p["part"])), text(&p["error"])));
    }
    lines
}

/// Quote for sh, unless the path starts with ~/ and holds nothing a shell would read.
fn sh(path: &str) -> String {
    if path.starts_with("~/") && path.chars().all(|c| c.is_ascii_alphanumeric() || "~/._-".contains(c)) {
        path.to_owned()
    } else {
        format!("'{}'", path.replace('\'', "'\\''"))
    }
}

/// The commands that remove Basalt from a box by hand: the Manager's autostart, its programs and its data folder
/// (keeping the models folder unless `models`). `os` and `root` are what the box said before; unknown gives both.
pub fn commands(os: &str, root: &str, models: bool) -> String {
    let linux = || {
        let root = sh(if root.is_empty() { "~/.local/share/basalt-manager" } else { root });
        let data = if models {
            format!("rm -rf {root}")
        } else {
            format!("find {root} -mindepth 1 -maxdepth 1 ! -name models -exec rm -rf {{}} +")
        };
        format!(
            "systemctl --user disable --now basalt-manager.service\nrm -f ~/.config/systemd/user/basalt-manager.service\nsystemctl --user daemon-reload\n{data}"
        )
    };
    let windows = || {
        let root = if root.is_empty() {
            r#""$env:LOCALAPPDATA\Basalt\Manager""#.to_owned()
        } else {
            format!("'{}'", root.replace('\'', "''"))
        };
        let data = if models {
            "Remove-Item -Recurse -Force $d".to_owned()
        } else {
            "Get-ChildItem $d -Exclude models | Remove-Item -Recurse -Force".to_owned()
        };
        format!(
            "Stop-ScheduledTask -TaskName 'Basalt Manager' -ErrorAction SilentlyContinue\nUnregister-ScheduledTask -TaskName 'Basalt Manager' -Confirm:$false -ErrorAction SilentlyContinue\n$d = {root}\nGet-Process | Where-Object {{ $_.Path -like \"$d\\*\" }} | Stop-Process -Force\n{data}"
        )
    };
    match os {
        "linux" => linux(),
        "windows" => windows(),
        _ => format!("# Linux\n{}\n\n# Windows (PowerShell)\n{}", linux(), windows()),
    }
}

/// The commands for every box that did not answer, each under its name.
pub fn copy_text(result: &V, models: bool) -> String {
    list(&result["problems"])
        .iter()
        .filter(|p| p["kind"] == "unreachable")
        .map(|p| format!("# {}\n{}", text(&p["name"]), commands(text(&p["os"]), text(&p["root"]), models)))
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// The OS's own last step for the app itself, from where it runs: the app ships as a disk image with Basalt.app on
/// macOS, a single .exe on Windows and a tar.gz holding one program on Linux.
pub fn last_step(os: &str, exe: &Path) -> String {
    let name = exe.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let folder = exe.parent().map(|p| p.display().to_string()).unwrap_or_default();
    if os == "macos"
        && let Some(app) = exe.ancestors().find(|p| p.extension().is_some_and(|e| e == "app"))
    {
        let title = app.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let place = app.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned());
        return format!("After you quit, drag {title} from {} to the Trash.", place.unwrap_or_default());
    }
    format!("After you quit, delete {name} in {folder}.")
}

impl State {
    pub fn open_uninstall(&mut self) {
        self.uninstall = Uninstall { phase: Phase::Form, ..Default::default() };
        self.modal = Some("uninstall".into());
        self.error.clear();
        self.call("remove:plan", json!([]), |s, v| s.uninstall.plan = v);
    }
    pub fn close_uninstall(&mut self) {
        if self.uninstall.phase == Phase::Form {
            self.uninstall.phase = Phase::Closed;
            self.modal = None;
        }
    }
    pub fn toggle_uninstall(&mut self, chats: bool) {
        if self.uninstall.phase != Phase::Form {
            return;
        }
        let u = &mut self.uninstall;
        if chats { u.chats = !u.chats } else { u.models = !u.models }
    }
    /// The plan's machines this try runs on: all at first, then the ones that had a problem.
    fn run_uninstall(&mut self, only: V) {
        let u = &mut self.uninstall;
        u.phase = Phase::Running;
        u.progress = json!({"step":"", "done":0, "total":0});
        u.copied = false;
        let args = json!({"models":u.models, "chats":u.chats, "only":only, "plan":u.plan});
        self.request("remove:run", json!([args]), |s, r| {
            let u = &mut s.uninstall;
            let freed = u.freed_before;
            u.result = r.unwrap_or_else(|e| json!({"freed":0, "problems":[{"kind":"failed","part":"","error":e}]}));
            u.freed_before = freed + number(&u.result["freed"]);
            u.phase = Phase::Done;
        });
    }
    pub fn start_uninstall(&mut self) {
        if self.uninstall.phase == Phase::Form && !self.uninstall.plan.is_null() {
            self.run_uninstall(V::Null);
        }
    }
    pub fn retry_uninstall(&mut self) {
        if self.uninstall.phase != Phase::Done {
            return;
        }
        let mut ids: Vec<V> = Vec::new();
        for p in list(&self.uninstall.result["problems"]) {
            if !ids.contains(&p["machine"]) {
                ids.push(p["machine"].clone());
            }
        }
        self.run_uninstall(json!(ids));
    }
    /// Everything freed over every try.
    pub fn uninstall_freed(&self) -> f64 {
        self.uninstall.freed_before
    }
    /// Quit: the app's own data and saved tokens go, then the app ends.
    pub fn quit_uninstall(&mut self) {
        if self.uninstall.phase != Phase::Done {
            return;
        }
        let chats = self.uninstall.chats;
        self.request("remove:quit", json!([{"chats":chats}]), |s, _| s.quit = true);
    }
    pub(crate) fn uninstall_progress(&mut self, v: &V) {
        if self.uninstall.phase == Phase::Running {
            self.uninstall.progress = v.clone();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan() -> V {
        json!({
            "machines": [
                {"id":"l","name":"desk","kind":"local","reachable":true,
                 "parts":{"engine":1.0e9,"caches":1.9e9,"models":52.9e9,"manager":0.05e9},
                 "model_dirs":[{"path":"D:\\Models","own":false,"others":true}]},
                {"id":"b","name":"jay","kind":"ssh","reachable":true,
                 "parts":{"engine":2.0e9,"caches":2.5e9,"models":34.4e9,"manager":0.013e9},
                 "model_dirs":[{"path":"/home/jay/.local/share/basalt-manager/models","own":true,"others":false}]}
            ],
            "app": {"bytes": 47.4e6, "chats": 84e6, "chats_dir": "/home/me/.local/share/Basalt GPUI/chats"},
        })
    }

    #[test]
    fn the_sentence_names_every_paired_box_once() {
        let m = json!([{"kind":"local","name":"desk"},{"kind":"ssh","name":"jay"},{"kind":"lan","name":"lab"},
                       {"kind":"lan","name":"jay"}]);
        assert_eq!(places(&m), "this computer, jay and lab");
        assert!(summary(&m).ends_with("Basalt's app data, on this computer, jay and lab."));
        assert_eq!(places(&json!([{"kind":"local","name":"desk"}])), "this computer");
        assert_eq!(places(&json!([{"kind":"ssh","name":"jay"}])), "this computer and jay");
    }

    #[test]
    fn each_switch_adds_its_own_size_to_what_is_freed() {
        let p = plan();
        let base = 1.0e9 + 1.9e9 + 0.05e9 + 2.0e9 + 2.5e9 + 0.013e9 + 47.4e6;
        assert!((frees(&p, false, false) - base).abs() < 1.);
        assert!((frees(&p, true, false) - base - 87.3e9).abs() < 1.);
        assert!((frees(&p, false, true) - base - 84e6).abs() < 1.);
        assert_eq!(bytes(models_bytes(&p)), "87.3 GB");
        assert_eq!(bytes(chats_bytes(&p)), "84 MB");
    }

    #[test]
    fn the_bar_and_the_text_come_from_one_number() {
        assert_eq!(progress_text(12.44e9, 95.31e9), "12.4 of 95.3 GB");
        assert_eq!(progress_text(120e6, 450e6), "120 of 450 MB");
        assert_eq!(fraction(25., 100.), 0.25);
        assert_eq!(fraction(5., 0.), 0.);
        assert_eq!(fraction(200., 100.), 1.);
    }

    #[test]
    fn done_says_where_models_and_chats_stay() {
        let p = plan();
        assert_eq!(
            kept_line(&p, false, true),
            "Models are still in D:\\Models and /home/jay/.local/share/basalt-manager/models on jay."
        );
        // with models removed, a picked folder still holds what Basalt did not download
        assert_eq!(kept_line(&p, true, true), "Models Basalt did not download are still in D:\\Models.");
        assert_eq!(
            kept_line(&p, true, false),
            "Models Basalt did not download are still in D:\\Models. Chats are still in /home/me/.local/share/Basalt GPUI/chats."
        );
        let mut q = p.clone();
        q["machines"][0]["model_dirs"][0]["others"] = json!(false);
        assert_eq!(kept_line(&q, true, true), "Models were removed too.");
    }

    #[test]
    fn problems_are_one_line_each() {
        let r = json!({"problems":[{"kind":"unreachable","machine":"b","name":"jay","os":"linux","root":""}]});
        assert_eq!(problem_lines(&r), ["jay did not answer, so Basalt is still installed there."]);
        let r = json!({"problems":[{"kind":"in_use","machine":"l","name":"desk","part":"engine","program":"basalt.exe","pid":8124}]});
        assert_eq!(problem_lines(&r), ["basalt.exe (process 8124) has engine files open, so they stay."]);
        let r = json!({"problems":[{"kind":"in_use","machine":"b","name":"jay","remote":true,"part":"caches"}]});
        assert_eq!(problem_lines(&r), ["Some cache files on jay are in use, so they stay."]);
        let r = json!({"problems":[{"kind":"unreachable","name":"a"},{"kind":"unreachable","name":"b"}]});
        assert_eq!(problem_lines(&r), ["a and b do not answer, so Basalt is still installed there."]);
    }

    #[test]
    fn the_commands_keep_the_models_folder_unless_asked() {
        let keep = commands("linux", "", false);
        assert!(keep.contains("systemctl --user disable --now basalt-manager.service"));
        assert!(keep.contains("find ~/.local/share/basalt-manager -mindepth 1 -maxdepth 1 ! -name models"));
        assert!(
            !keep.contains("rm -rf ~/.local/share/basalt-manager\n")
                && !keep.ends_with("rm -rf ~/.local/share/basalt-manager")
        );
        assert!(commands("linux", "/data/my box", true).ends_with("rm -rf '/data/my box'"));
        let win = commands("windows", "", false);
        assert!(win.contains("Unregister-ScheduledTask -TaskName 'Basalt Manager'"));
        assert!(win.contains("Get-ChildItem $d -Exclude models"));
        let both = commands("", "", true);
        assert!(both.starts_with("# Linux\n") && both.contains("# Windows (PowerShell)\n"));
        let r = json!({"problems":[{"kind":"unreachable","name":"jay","os":"linux","root":"/home/jay/.local/share/basalt-manager"}]});
        assert!(copy_text(&r, true).starts_with("# jay\nsystemctl"));
    }

    #[test]
    fn the_last_step_follows_how_the_app_ships() {
        assert_eq!(
            last_step("macos", Path::new("/Applications/Basalt.app/Contents/MacOS/Basalt")),
            "After you quit, drag Basalt from Applications to the Trash."
        );
        assert_eq!(
            last_step("linux", Path::new("/home/me/Apps/basalt-desktop")),
            "After you quit, delete basalt-desktop in /home/me/Apps."
        );
    }

    #[test]
    fn the_dialog_locks_while_it_runs_and_only_retries_what_failed() {
        let mut s = State::default();
        s.open_uninstall();
        assert_eq!(s.modal.as_deref(), Some("uninstall"));
        assert_eq!(s.outbox.last().unwrap()["channel"], "remove:plan");
        let id = s.outbox.last().unwrap()["id"].clone();
        s.outbox.clear();
        s.start_uninstall();
        assert!(s.outbox.is_empty(), "no removal before the plan");
        s.receive(json!({"id":id,"reply":{"ok":true,"value":plan()}}));
        s.toggle_uninstall(false);
        assert!(s.uninstall.models && !s.uninstall.chats);
        s.start_uninstall();
        let run = s.outbox.pop().unwrap();
        assert_eq!(run["channel"], "remove:run");
        assert_eq!(run["args"][0]["models"], true);
        assert!(run["args"][0]["only"].is_null());
        // locked: switches, closing and every other request
        s.toggle_uninstall(true);
        s.close_uninstall();
        assert!(!s.uninstall.chats && s.modal.as_deref() == Some("uninstall"));
        s.get("/m/v1/settings", |_, _| {});
        assert!(s.outbox.is_empty());
        s.receive(json!({"event":"remove:progress","data":{"step":"Clearing the caches","done":5,"total":10}}));
        assert_eq!(s.uninstall.progress["done"], 5);
        let problems = json!([{"kind":"unreachable","machine":"b","name":"jay"}]);
        s.receive(json!({"id":run["id"],"reply":{"ok":true,"value":{"freed":4e9,"problems":problems}}}));
        assert_eq!(s.uninstall.phase, Phase::Done);
        s.retry_uninstall();
        let again = s.outbox.pop().unwrap();
        assert_eq!(again["args"][0]["only"], json!(["b"]));
        s.receive(json!({"id":again["id"],"reply":{"ok":true,"value":{"freed":1e9,"problems":[]}}}));
        assert_eq!(s.uninstall_freed(), 5e9);
        assert!(problem_lines(&s.uninstall.result).is_empty());
        s.quit_uninstall();
        let quit = s.outbox.pop().unwrap();
        assert_eq!(quit["channel"], "remove:quit");
        s.receive(json!({"id":quit["id"],"reply":{"ok":true,"value":null}}));
        assert!(s.quit);
    }
}

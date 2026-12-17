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
    /// last_step{title,path}}`. Null while it loads.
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

/// "this computer and box": where Basalt is removed from.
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

/// A Done row for something that stays: its title, its icon and one path per line.
#[derive(Debug, PartialEq)]
pub struct Kept {
    pub title: &'static str,
    pub icon: &'static str,
    pub paths: Vec<String>,
}

/// What stays: the models (all of them without "remove models", or those Basalt did not download with it), one path
/// per folder as "<path> on <box>" or just the path here, and the chats when they stay.
pub fn kept(plan: &V, models: bool, chats: bool) -> Vec<Kept> {
    let mut rows = Vec::new();
    let mut paths = Vec::new();
    for m in list(&plan["machines"]).iter().filter(|m| m["reachable"] == true) {
        for d in list(&m["model_dirs"]).iter().filter(|d| !models || d["others"] == true) {
            let path = text(&d["path"]);
            paths.push(if remote(m) { format!("{path} on {}", text(&m["name"])) } else { path.to_owned() });
        }
    }
    if !paths.is_empty() {
        let title = if models { "Other models kept" } else { "Models kept" };
        rows.push(Kept { title, icon: "cube", paths });
    }
    if !chats && chats_bytes(plan) > 0. {
        rows.push(Kept { title: "Chats kept", icon: "file", paths: vec![text(&plan["app"]["chats_dir"]).to_owned()] });
    }
    rows
}

/// Done's title never says Basalt is gone while a machine still has it.
pub fn done_title(result: &V) -> String {
    let problems = list(&result["problems"]);
    if problems.is_empty() {
        return "Basalt is removed".into();
    }
    if problems.iter().all(|p| p["remote"] == true) {
        let mut names: Vec<String> = Vec::new();
        for p in problems {
            let name = text(&p["name"]).to_owned();
            if !names.contains(&name) {
                names.push(name);
            }
        }
        return format!("Removed, except on {}", and_list(&names));
    }
    if problems.iter().all(|p| p["kind"] == "in_use") {
        return "Removed, except files in use".into();
    }
    "Not fully removed".into()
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

/// A Done row for a problem: what happened, one quiet line on why, and whether the commands to remove it by hand
/// apply (boxes that did not answer).
#[derive(Debug, PartialEq)]
pub struct Problem {
    pub title: String,
    pub detail: String,
    pub commands: bool,
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// One row per kind of problem: boxes that did not answer, files a program holds open, anything else.
pub fn problems(result: &V) -> Vec<Problem> {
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
    let mut rows = Vec::new();
    let away = names("unreachable");
    if !away.is_empty() {
        rows.push(Problem {
            title: format!("{} did not answer", and_list(&away)),
            detail: "Basalt is still installed there".into(),
            commands: true,
        });
    }
    let place = |p: &V| if p["remote"] == true { format!(" on {}", text(&p["name"])) } else { String::new() };
    if let Some(p) = problems.iter().find(|p| p["kind"] == "in_use") {
        rows.push(Problem {
            title: format!("{} in use{}", capital(part_words(text(&p["part"]))), place(p)),
            detail: match p["program"].as_str() {
                Some(program) => format!("{program} (process {}) has them open", p["pid"]),
                None => "A program has them open".into(),
            },
            commands: false,
        });
    }
    if let Some(p) = problems.iter().find(|p| p["kind"] == "failed") {
        rows.push(Problem {
            title: format!("{} not removed{}", capital(part_words(text(&p["part"]))), place(p)),
            detail: text(&p["error"]).to_owned(),
            commands: false,
        });
    }
    rows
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

/// The last step depends on whether the app is installed or portable.
pub fn last_step(os: &str, exe: &Path) -> V {
    let name = exe.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let folder = exe.parent().map(|p| p.display().to_string()).unwrap_or_default();
    if os == "windows" && exe.parent().is_some_and(|dir| dir.ends_with("current") && dir.join("sq.version").is_file()) {
        return json!({"title":"Uninstall Basalt from Settings → Apps → Installed apps","path":""});
    }
    if os == "macos"
        && let Some(app) = exe.ancestors().find(|p| p.extension().is_some_and(|e| e == "app"))
    {
        let title = app.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let place = app.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned());
        let title = format!("Drag {title} from {} to the Trash", place.unwrap_or_default());
        return json!({"title": title, "path": ""});
    }
    json!({"title": format!("Delete {name}"), "path": folder})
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

    #[test]
    fn installed_windows_build_uses_the_os_uninstaller() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("current");
        std::fs::create_dir(&dir).unwrap();
        let exe = dir.join("Basalt.exe");
        assert_eq!(last_step("windows", &exe)["title"], "Delete Basalt.exe");
        std::fs::write(dir.join("sq.version"), []).unwrap();
        assert_eq!(last_step("windows", &exe)["path"], "");
    }

    fn plan() -> V {
        json!({
            "machines": [
                {"id":"l","name":"desk","kind":"local","reachable":true,
                 "parts":{"engine":1.0e9,"caches":1.9e9,"models":52.9e9,"manager":0.05e9},
                 "model_dirs":[{"path":"D:\\Models","own":false,"others":true}]},
                {"id":"b","name":"box","kind":"ssh","reachable":true,
                 "parts":{"engine":2.0e9,"caches":2.5e9,"models":34.4e9,"manager":0.013e9},
                 "model_dirs":[{"path":"/home/user/.local/share/basalt-manager/models","own":true,"others":false}]}
            ],
            "app": {"bytes": 47.4e6, "chats": 84e6, "chats_dir": "/home/me/.local/share/Basalt Desktop/chats"},
        })
    }

    #[test]
    fn the_sentence_names_every_paired_box_once() {
        let m = json!([{"kind":"local","name":"desk"},{"kind":"ssh","name":"box"},{"kind":"lan","name":"lab"},
                       {"kind":"lan","name":"box"}]);
        assert_eq!(places(&m), "this computer, box and lab");
        assert!(summary(&m).ends_with("Basalt's app data, on this computer, box and lab."));
        assert_eq!(places(&json!([{"kind":"local","name":"desk"}])), "this computer");
        assert_eq!(places(&json!([{"kind":"ssh","name":"box"}])), "this computer and box");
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
    fn done_lists_each_kept_thing_with_its_paths() {
        let p = plan();
        let models = |paths: &[&str]| Kept {
            title: "Models kept",
            icon: "cube",
            paths: paths.iter().map(|p| p.to_string()).collect(),
        };
        let chats = Kept {
            title: "Chats kept",
            icon: "file",
            paths: vec!["/home/me/.local/share/Basalt Desktop/chats".into()],
        };
        assert_eq!(
            kept(&p, false, true),
            [models(&["D:\\Models", "/home/user/.local/share/basalt-manager/models on box"])]
        );
        // with models removed, a picked folder still holds what Basalt did not download
        let others = Kept { title: "Other models kept", icon: "cube", paths: vec!["D:\\Models".into()] };
        assert_eq!(kept(&p, true, false), [others, chats]);
        let mut q = p.clone();
        q["machines"][0]["model_dirs"][0]["others"] = json!(false);
        assert_eq!(kept(&q, true, true), []);
        // a box that did not answer the plan has no paths to show
        q["machines"][1]["reachable"] = json!(false);
        assert_eq!(kept(&q, false, true), [models(&["D:\\Models"])]);
    }

    #[test]
    fn the_title_never_says_removed_while_a_machine_has_it() {
        assert_eq!(done_title(&json!({"problems":[]})), "Basalt is removed");
        let away = json!({"problems":[{"kind":"unreachable","machine":"b","name":"box","remote":true}]});
        assert_eq!(done_title(&away), "Removed, except on box");
        let two = json!({"problems":[{"kind":"unreachable","name":"box","remote":true},
                                     {"kind":"in_use","name":"lab","remote":true,"part":"caches"},
                                     {"kind":"failed","name":"box","remote":true,"part":"engine","error":"x"}]});
        assert_eq!(done_title(&two), "Removed, except on box and lab");
        let here = json!({"problems":[{"kind":"in_use","machine":"l","name":"desk","remote":false,"part":"engine"}]});
        assert_eq!(done_title(&here), "Removed, except files in use");
        let failed = json!({"problems":[{"kind":"failed","machine":"","name":"","part":"","error":"denied"}]});
        assert_eq!(done_title(&failed), "Not fully removed");
    }

    #[test]
    fn problems_are_one_row_each() {
        let row =
            |title: &str, detail: &str, commands| Problem { title: title.into(), detail: detail.into(), commands };
        let r = json!({"problems":[{"kind":"unreachable","machine":"b","name":"box","os":"linux","root":""}]});
        assert_eq!(problems(&r), [row("box did not answer", "Basalt is still installed there", true)]);
        let r = json!({"problems":[{"kind":"in_use","machine":"l","name":"desk","part":"engine","program":"basalt.exe","pid":8124}]});
        assert_eq!(problems(&r), [row("Engine files in use", "basalt.exe (process 8124) has them open", false)]);
        let r = json!({"problems":[{"kind":"in_use","machine":"b","name":"box","remote":true,"part":"caches"}]});
        assert_eq!(problems(&r), [row("Cache files in use on box", "A program has them open", false)]);
        let r = json!({"problems":[{"kind":"unreachable","name":"a"},{"kind":"unreachable","name":"b"},
                                   {"kind":"failed","name":"","part":"","error":"Access is denied."}]});
        assert_eq!(
            problems(&r),
            [
                row("a and b did not answer", "Basalt is still installed there", true),
                row("Basalt files not removed", "Access is denied.", false)
            ]
        );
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
        let r = json!({"problems":[{"kind":"unreachable","name":"box","os":"linux","root":"/home/user/.local/share/basalt-manager"}]});
        assert!(copy_text(&r, true).starts_with("# box\nsystemctl"));
    }

    #[test]
    fn the_last_step_follows_how_the_app_ships() {
        assert_eq!(
            last_step("macos", Path::new("/Applications/Basalt.app/Contents/MacOS/Basalt")),
            json!({"title":"Drag Basalt from Applications to the Trash","path":""})
        );
        assert_eq!(
            last_step("linux", Path::new("/home/me/Apps/basalt-desktop")),
            json!({"title":"Delete basalt-desktop","path":"/home/me/Apps"})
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
        let away = json!([{"kind":"unreachable","machine":"b","name":"box","remote":true}]);
        s.receive(json!({"id":run["id"],"reply":{"ok":true,"value":{"freed":4e9,"problems":away}}}));
        assert_eq!(s.uninstall.phase, Phase::Done);
        assert_eq!(done_title(&s.uninstall.result), "Removed, except on box");
        s.retry_uninstall();
        let again = s.outbox.pop().unwrap();
        assert_eq!(again["args"][0]["only"], json!(["b"]));
        s.receive(json!({"id":again["id"],"reply":{"ok":true,"value":{"freed":1e9,"problems":[]}}}));
        assert_eq!(s.uninstall_freed(), 5e9);
        assert!(problems(&s.uninstall.result).is_empty());
        assert_eq!(done_title(&s.uninstall.result), "Basalt is removed");
        s.quit_uninstall();
        let quit = s.outbox.pop().unwrap();
        assert_eq!(quit["channel"], "remove:quit");
        s.receive(json!({"id":quit["id"],"reply":{"ok":true,"value":null}}));
        assert!(s.quit);
    }
}

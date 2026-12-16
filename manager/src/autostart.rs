//! The autostart the app sets up when it installs the Manager over SSH (desktop/src/host/ssh.rs), taken away when
//! Basalt is removed: the systemd user unit on Linux, the "Basalt Manager" scheduled task on Windows. macOS has none.
//! Only an autostart that runs a Manager from this data folder is touched.
use std::path::{Path, PathBuf};
use std::process::Command;

const UNIT: &str = "basalt-manager.service";
const TASK: &str = "Basalt Manager";

/// What starts this Manager at login.
#[derive(Debug, PartialEq)]
pub enum Autostart {
    /// The unit file, in `systemd/user` of the config folder.
    Unit(PathBuf),
    Task,
}

/// The autostart that runs a Manager from `root`, if there is one.
pub fn find(root: &Path) -> Option<Autostart> {
    if cfg!(windows) {
        let out = Command::new("schtasks").args(["/Query", "/TN", TASK, "/XML"]).output().ok()?;
        let xml = String::from_utf8_lossy(&out.stdout);
        return (out.status.success() && runs_from(&task_command(&xml)?, root)).then_some(Autostart::Task);
    }
    let home = PathBuf::from(std::env::var_os("HOME")?);
    let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".config"));
    linux_unit(&config, &home, root).map(Autostart::Unit)
}

/// The user unit in `config` when its `ExecStart` runs a program inside `root` (`%h` is `home`).
pub fn linux_unit(config: &Path, home: &Path, root: &Path) -> Option<PathBuf> {
    let unit = config.join("systemd").join("user").join(UNIT);
    let text = std::fs::read_to_string(&unit).ok()?;
    let exec = text.lines().find_map(|l| l.trim().strip_prefix("ExecStart="))?;
    let program = exec.split_whitespace().next()?.replace("%h", &home.to_string_lossy());
    runs_from(&program, root).then_some(unit)
}

/// The program a scheduled task's XML runs.
pub fn task_command(xml: &str) -> Option<String> {
    let start = xml.find("<Command>")? + "<Command>".len();
    let end = start + xml[start..].find("</Command>")?;
    Some(xml[start..end].trim().trim_matches('"').to_string())
}

/// Whether `program` lies inside `root` (case-insensitively on Windows).
fn runs_from(program: &str, root: &Path) -> bool {
    let program = Path::new(program);
    let program = program
        .parent()
        .and_then(|p| p.canonicalize().ok())
        .map_or(program.to_path_buf(), |p| p.join(program.file_name().unwrap_or_default()));
    let root = root.canonicalize().unwrap_or(root.to_path_buf());
    if cfg!(windows) {
        let lower = |p: &Path| p.to_string_lossy().trim_start_matches(r"\\?\").to_lowercase();
        let (p, r) = (lower(&program), lower(&root));
        return p.starts_with(&r) && p[r.len()..].starts_with('\\');
    }
    program.starts_with(&root)
}

/// `systemctl --user <args>`, answering whether it succeeded.
pub fn systemctl(args: &[&str]) -> bool {
    Command::new("systemctl").arg("--user").args(args).output().is_ok_and(|o| o.status.success())
}

/// Take the autostart away; `systemctl` runs the user manager's commands. The running Manager keeps running until it
/// ends itself.
pub fn remove(a: &Autostart, systemctl: &dyn Fn(&[&str]) -> bool) -> Result<(), String> {
    match a {
        Autostart::Unit(unit) => {
            // disable takes the wants link away; without a user bus, it goes by hand
            if !systemctl(&["disable", UNIT]) {
                let wants = unit.with_file_name("default.target.wants").join(UNIT);
                if std::fs::symlink_metadata(&wants).is_ok_and(|m| m.file_type().is_symlink()) {
                    std::fs::remove_file(&wants).map_err(|e| format!("{}: {e}", wants.display()))?;
                }
            }
            std::fs::remove_file(unit).map_err(|e| format!("{}: {e}", unit.display()))?;
            systemctl(&["daemon-reload"]);
            Ok(())
        }
        Autostart::Task => {
            let out =
                Command::new("schtasks").args(["/Delete", "/TN", TASK, "/F"]).output().map_err(|e| e.to_string())?;
            out.status.success().then_some(()).ok_or_else(|| String::from_utf8_lossy(&out.stderr).trim().to_string())
        }
    }
}

/// Windows keeps a running program's file: once this Manager has ended, a detached shell deletes its executable and
/// the data folder if nothing else is left in it.
pub fn delete_after_exit(exe: &Path, root: &Path) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let line =
            format!("/c ping -n 3 127.0.0.1 >nul & del /f /q \"{}\" & rmdir \"{}\"", exe.display(), root.display());
        // CREATE_NO_WINDOW | DETACHED_PROCESS
        let _ = Command::new("cmd.exe").raw_arg(line).creation_flags(0x0800_0000 | 0x0000_0008).spawn();
    }
    #[cfg(not(windows))]
    let _ = (exe, root);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn unit(config: &Path, exec: &str) {
        let dir = config.join("systemd/user");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(UNIT), format!("[Unit]\nDescription=Basalt Manager\n\n[Service]\nExecStart={exec}\n"))
            .unwrap();
    }

    #[test]
    fn only_the_unit_that_runs_this_data_folder_is_ours() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join("home");
        let config = home.join(".config");
        let root = home.join(".local/share/basalt-manager");
        std::fs::create_dir_all(root.join("bin")).unwrap();
        unit(&config, "%h/.local/share/basalt-manager/bin/basalt-manager serve");
        assert_eq!(linux_unit(&config, &home, &root), Some(config.join("systemd/user").join(UNIT)));
        // a Manager with another data folder (a test, or --data-dir) leaves the unit alone
        let other = t.path().join("elsewhere");
        std::fs::create_dir_all(&other).unwrap();
        assert_eq!(linux_unit(&config, &home, &other), None);
        unit(&config, "/opt/other/basalt-manager serve");
        assert_eq!(linux_unit(&config, &home, &root), None);
        assert_eq!(linux_unit(&t.path().join("none"), &home, &root), None);
    }

    #[test]
    fn removing_the_unit_disables_it_then_deletes_its_file() {
        let t = tempfile::tempdir().unwrap();
        let config = t.path().join("config");
        unit(&config, "/x/basalt-manager serve");
        let dir = config.join("systemd/user");
        let wants = dir.join("default.target.wants");
        std::fs::create_dir_all(&wants).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.join(UNIT), wants.join(UNIT)).unwrap();
        // a stand-in for systemctl: no user manager is touched by the test
        let calls = RefCell::new(Vec::new());
        let offline = |args: &[&str]| {
            calls.borrow_mut().push(args.join(" "));
            false
        };
        remove(&Autostart::Unit(dir.join(UNIT)), &offline).unwrap();
        assert_eq!(*calls.borrow(), ["disable basalt-manager.service", "daemon-reload"]);
        assert!(!dir.join(UNIT).exists());
        assert!(std::fs::symlink_metadata(wants.join(UNIT)).is_err(), "the wants link goes by hand");
    }

    #[test]
    fn the_task_command_is_read_from_its_xml() {
        let xml = r#"<Task><Actions Context="Author"><Exec><Command>C:\Users\a\AppData\Local\Basalt\Manager\basalt-manager.exe</Command><Arguments>serve</Arguments></Exec></Actions></Task>"#;
        assert_eq!(task_command(xml).as_deref(), Some(r"C:\Users\a\AppData\Local\Basalt\Manager\basalt-manager.exe"));
        assert_eq!(task_command("<Task/>"), None);
    }
}

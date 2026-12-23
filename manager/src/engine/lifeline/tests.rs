use super::*;

fn p(pid: u32, parent: u32, start: u64, user: &str, cmd: &[&str]) -> Proc {
    Proc {
        pid,
        parent: Some(parent),
        start,
        user: Some(user.into()),
        name: Path::new(cmd[0]).file_name().unwrap().to_os_string(),
        exe: None,
        cmd: cmd.iter().map(OsString::from).collect(),
    }
}

const ENGINES: &str = "/home/u/.local/share/basalt-manager/engines";
const PY: &str = "/home/u/.local/share/basalt-manager/engines/v0.8.0/.venv/bin/python";
const BIN: &str = "/home/u/.local/share/basalt-manager/engines/v0.8.0/bin/basalt";

/// init, a user's service manager and a shell, as every case has them.
fn base() -> Vec<Proc> {
    vec![
        p(1, 0, 10, "0", &["/sbin/init"]),
        p(900, 1, 20, "1000", &["/usr/lib/systemd/systemd", "--user"]),
        p(950, 900, 30, "1000", &["/bin/bash"]),
    ]
}

/// The Python server (`basalt serve` became it) and its engine under it.
fn engine(procs: &mut Vec<Proc>, parent: u32, start: u64, user: &str) {
    procs.push(p(
        2000,
        parent,
        start,
        user,
        &[PY, "-m", "serve.server", "--engine-bin", BIN, "--config", "/d/basalt_config.json"],
    ));
    procs.push(p(2001, 2000, start + 2, user, &[BIN, "--serve", "--model", "/m/a.basalt"]));
}

fn roots(procs: &[Proc], engines: &str, user: Option<&str>) -> Vec<u32> {
    stale_roots(procs, Path::new(engines), user).iter().map(|p| p.pid).collect()
}

#[test]
fn an_orphaned_engine_of_this_install_and_user_is_stale_once() {
    let mut procs = base();
    engine(&mut procs, 900, 100, "1000");
    assert_eq!(roots(&procs, ENGINES, Some("1000")), [2000]);
    assert_eq!(tree(&procs, 2000), [(2000, 100), (2001, 102)]);
}

#[test]
fn an_engine_under_a_live_manager_is_not_stale() {
    let mut procs = base();
    procs.push(p(1500, 950, 50, "1000", &["/opt/basalt/basalt-manager", "serve"]));
    engine(&mut procs, 1500, 100, "1000");
    assert!(roots(&procs, ENGINES, Some("1000")).is_empty());
    // also when a wrapper that does not exec stands between them
    let mut procs = base();
    procs.push(p(1500, 950, 50, "1000", &["C:\\Basalt\\basalt-manager.exe", "serve"]));
    procs[3].name = "basalt-manager.exe".into();
    procs.push(p(1600, 1500, 60, "1000", &["/bin/sh", "-c", "wrapper"]));
    engine(&mut procs, 1600, 100, "1000");
    assert!(roots(&procs, ENGINES, Some("1000")).is_empty());
}

#[test]
fn a_manager_that_took_the_dead_parents_pid_does_not_adopt_the_engine() {
    let mut procs = base();
    engine(&mut procs, 1500, 100, "1000");
    procs.push(p(1500, 950, 500, "1000", &["/opt/basalt/basalt-manager", "serve"]));
    assert_eq!(roots(&procs, ENGINES, Some("1000")), [2000]);
}

#[test]
fn other_installs_users_and_programs_are_left_alone() {
    let mut procs = base();
    engine(&mut procs, 900, 100, "1000");
    // another install's engines folder
    assert!(roots(&procs, "/srv/other/basalt-manager/engines", Some("1000")).is_empty());
    // the same folder, another user
    assert!(roots(&procs, ENGINES, Some("1001")).is_empty());
    // no user known: nothing
    assert!(roots(&procs, ENGINES, None).is_empty());
    // a tool of this install that does not serve, run by hand
    let mut procs = base();
    procs.push(p(3000, 950, 100, "1000", &[BIN, "bench", "--model", "/m/a.basalt"]));
    assert!(roots(&procs, ENGINES, Some("1000")).is_empty());
    // a folder that merely starts with the same letters
    let mut procs = base();
    procs.push(p(3000, 950, 100, "1000", &["/home/u/.local/share/basalt-manager/engines2/bin/basalt", "serve"]));
    assert!(roots(&procs, ENGINES, Some("1000")).is_empty());
}

#[test]
fn an_engine_whose_server_died_is_stale_itself() {
    let mut procs = base();
    procs.push(p(2001, 900, 102, "1000", &[BIN, "--serve", "--model", "/m/a.basalt"]));
    assert_eq!(roots(&procs, ENGINES, Some("1000")), [2001]);
}

#[test]
fn a_program_path_in_the_engines_folder_counts_like_its_command() {
    let mut procs = base();
    let mut root = p(2000, 900, 100, "1000", &["basalt.exe", "serve", "--config", "c"]);
    root.exe = Some(PathBuf::from(BIN));
    procs.push(root);
    assert_eq!(roots(&procs, ENGINES, Some("1000")), [2000]);
}

#[test]
fn the_tree_follows_every_process_group_and_skips_reused_pids() {
    let mut procs = base();
    engine(&mut procs, 900, 100, "1000");
    procs.push(p(2002, 2001, 103, "1000", &["/x/helper"]));
    // claims 2000 as parent but started before it: its real parent died and 2000 was reused
    procs.push(p(2003, 2000, 90, "1000", &["/x/old"]));
    assert_eq!(tree(&procs, 2000), [(2000, 100), (2001, 102), (2002, 103)]);
    assert!(tree(&procs, 4242).is_empty());
}

/// The processes of the end-to-end tests below are this test binary again, in a role named by BASALT_LIFELINE_ROLE.
#[cfg(target_os = "linux")]
mod processes {
    use super::*;
    use std::os::unix::process::CommandExt as _;
    use std::sync::atomic::{AtomicI32, Ordering};

    const ROLE_ARGS: [&str; 5] =
        ["engine::lifeline::tests::processes::role", "--exact", "--ignored", "--nocapture", "--test-threads=1"];

    fn role_cmd(role: &str, dir: &Path) -> std::process::Command {
        let mut c = std::process::Command::new(std::env::current_exe().unwrap());
        c.args(ROLE_ARGS)
            .env("BASALT_LIFELINE_ROLE", role)
            .env("BASALT_LIFELINE_DIR", dir)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null());
        c
    }

    fn sleep_forever() -> ! {
        loop {
            std::thread::sleep(Duration::from_secs(3600));
        }
    }

    static WORKER: AtomicI32 = AtomicI32::new(0);

    extern "C" fn on_term(_: libc::c_int) {
        // SAFETY: kill and _exit are async-signal-safe.
        unsafe {
            libc::kill(WORKER.load(Ordering::SeqCst), libc::SIGKILL);
            libc::_exit(0);
        }
    }

    /// Not a test: the body of a process the tests below start. Its processes never return, so none waits.
    #[test]
    #[ignore]
    #[allow(clippy::zombie_processes)]
    fn role() {
        let args: Vec<String> = std::env::args().collect();
        if let Some(i) = args.iter().position(|a| a == "engine-watch") {
            watch(args[i + 1].parse().unwrap());
            return;
        }
        let Ok(role) = std::env::var("BASALT_LIFELINE_ROLE") else { return };
        let dir = PathBuf::from(std::env::var("BASALT_LIFELINE_DIR").unwrap());
        match role.as_str() {
            // a Manager: starts the engine the lifeline's way, or plainly with a watcher beside it as on macOS
            "manager" | "manager-watch" => {
                let rt = tokio::runtime::Runtime::new().unwrap();
                let server = tokio::process::Command::from(role_cmd(
                    if role == "manager" { "server" } else { "server-plain" },
                    &dir,
                ));
                let h = rt.handle().clone();
                let _kept: Box<dyn std::any::Any> = if role == "manager" {
                    // from a thread that ends at once: the death signal must not follow it
                    let (child, guard) =
                        std::thread::spawn(move || h.block_on(async { spawn(server) })).join().unwrap().unwrap();
                    std::fs::write(dir.join("root"), child.id().unwrap().to_string()).unwrap();
                    Box::new((child, guard))
                } else {
                    let _rt = h.enter();
                    let mut server = server;
                    server.process_group(0);
                    let child = server.spawn().unwrap();
                    let pid = child.id().unwrap();
                    let pipe = watcher(&std::env::current_exe().unwrap(), &ROLE_ARGS, pid).unwrap();
                    std::fs::write(dir.join("root"), pid.to_string()).unwrap();
                    Box::new((child, pipe))
                };
                sleep_forever();
            }
            // the engine's server: starts a worker in its own process group, as the real one starts its engine (with
            // a death signal, as on Linux, or without one); on SIGTERM ends it and exits
            "server" | "server-plain" => {
                let mut w = role_cmd("worker", &dir);
                w.process_group(0);
                if role == "server" {
                    // SAFETY: prctl only, between fork and exec.
                    unsafe {
                        w.pre_exec(|| {
                            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL as libc::c_ulong, 0, 0, 0);
                            Ok(())
                        });
                    }
                }
                let worker = w.spawn().unwrap();
                WORKER.store(worker.id() as i32, Ordering::SeqCst);
                // SAFETY: the handler only calls async-signal-safe functions.
                unsafe {
                    libc::signal(libc::SIGTERM, on_term as *const () as libc::sighandler_t);
                }
                std::fs::write(dir.join("worker"), worker.id().to_string()).unwrap();
                sleep_forever();
            }
            "worker" => sleep_forever(),
            _ => {}
        }
    }

    /// Gone: no such process, or a zombie waiting for its new parent to collect it.
    fn gone(pid: u32) -> bool {
        match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
            Ok(s) => s.rsplit_once(") ").is_some_and(|(_, rest)| rest.starts_with('Z')),
            Err(_) => true,
        }
    }

    fn read_pid(dir: &Path, name: &str) -> u32 {
        for _ in 0..200 {
            if let Some(pid) = std::fs::read_to_string(dir.join(name)).ok().and_then(|s| s.trim().parse().ok()) {
                return pid;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("{name} did not start");
    }

    fn all_gone_within(pids: &[u32], limit: Duration) -> bool {
        let end = Instant::now() + limit;
        loop {
            if pids.iter().all(|p| gone(*p)) {
                return true;
            }
            if Instant::now() >= end {
                return false;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn kill_all(pids: &[u32]) {
        for p in pids {
            if !gone(*p) {
                // SAFETY: a pid this test started.
                unsafe { libc::kill(*p as i32, libc::SIGKILL) };
            }
        }
    }

    fn manager_dies(role: &str, limit: Duration) {
        let dir = tempfile::tempdir().unwrap();
        let mut manager = role_cmd(role, dir.path()).spawn().unwrap();
        let (root, worker) = (read_pid(dir.path(), "root"), read_pid(dir.path(), "worker"));
        // the thread that started the engine is long gone, the engine is not
        std::thread::sleep(Duration::from_millis(500));
        let alive = !gone(root) && !gone(worker);
        // SAFETY: getpgid on a pid this test started.
        let group = unsafe { libc::getpgid(root as i32) };
        manager.kill().unwrap();
        manager.wait().unwrap();
        let down = all_gone_within(&[root, worker], limit);
        kill_all(&[root, worker]);
        assert!(alive, "the engine ended before its Manager");
        assert_eq!(group, root as i32, "the engine is not in a process group of its own");
        assert!(down, "the engine tree outlived its Manager");
    }

    #[test]
    fn sigkill_of_the_manager_takes_the_engine_tree_down() {
        manager_dies("manager", Duration::from_secs(2));
    }

    /// The macOS path, run here: the watcher stops a tree whose processes have no death signal at all.
    #[test]
    fn the_watcher_takes_the_engine_tree_down_when_its_manager_dies() {
        manager_dies("manager-watch", Duration::from_secs(5));
    }

    #[test]
    fn a_stale_engine_of_this_install_is_stopped_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let script = |engines: &Path| {
            let bin = engines.join("v1").join("bin");
            std::fs::create_dir_all(&bin).unwrap();
            let s = bin.join("basalt");
            std::fs::write(&s, "trap 'kill $c; exit 0' TERM\nsleep 1000 & c=$!\nwait\n").unwrap();
            s
        };
        let (ours, other) = (dir.path().join("a").join("engines"), dir.path().join("b").join("engines"));
        let (ours_bin, other_bin) = (script(&ours), script(&other));
        // started and left behind: the shell that started each one exits, so nothing that started it is left
        let orphan = |bin: &Path, verb: &str| -> u32 {
            let out = std::process::Command::new("/bin/sh")
                .args(["-c", "/bin/sh \"$0\" \"$1\" --config c >/dev/null 2>&1 & echo $!"])
                .arg(bin)
                .arg(verb)
                .output()
                .unwrap();
            String::from_utf8(out.stdout).unwrap().trim().parse().unwrap()
        };
        let stale = orphan(&ours_bin, "serve");
        let bench = orphan(&ours_bin, "bench");
        let foreign = orphan(&other_bin, "serve");
        // each stand-in is up once it has started its own child
        let child_of = |pid: u32| {
            let end = Instant::now() + Duration::from_secs(10);
            loop {
                let child = tree(&snapshot(), pid).get(1).map(|c| c.0);
                if child.is_some() || Instant::now() >= end {
                    return child;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        let child = child_of(stale);
        let others = [child_of(bench), child_of(foreign)];

        let lines = reap_stale(&ours);
        let down = all_gone_within(&[stale], Duration::from_secs(2)) && child.is_none_or(gone);
        let kept = !gone(bench) && !gone(foreign);
        let now = snapshot();
        for p in [stale, bench, foreign] {
            kill_all(&tree(&now, p).iter().map(|t| t.0).collect::<Vec<_>>());
        }
        assert!(child.is_some(), "the stand-in engine had no child");
        assert!(others.iter().all(Option::is_some), "the stand-ins that must stay had no child: {others:?}");
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].starts_with("stopped"), "{lines:?}");
        assert!(down, "the stale engine or its child still runs");
        assert!(kept, "a process that is not this install's engine server was stopped");
    }
}

#[cfg(windows)]
#[tokio::test]
async fn closing_the_engine_job_stops_its_process() {
    let mut cmd = crate::engine::command("ping.exe");
    cmd.args(["-t", "127.0.0.1"]).stdout(std::process::Stdio::null()).kill_on_drop(true);
    let (mut child, guard) = spawn(cmd).unwrap();
    assert!(child.try_wait().unwrap().is_none());
    drop(guard);
    tokio::time::timeout(Duration::from_secs(5), child.wait()).await.unwrap().unwrap();
}

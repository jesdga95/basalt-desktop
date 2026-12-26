//! Remove Basalt (uninstall.rs holds the dialog): ask each paired Manager what removing frees, then remove Basalt from
//! the paired boxes first while their Managers still answer, then this computer's Manager, the chats when asked, and
//! the app's data except what it needs until Quit. Quit takes the saved tokens and the rest of the app's data.
use super::*;
use crate::state::number;
use basalt_common::remove::{self, Roots};
use futures_util::future::join_all;
use std::path::Path;

const PLAN_WAIT: Duration = Duration::from_secs(8);

/// The sentence for a step of this computer's Manager.
fn local_step(part: &str) -> &'static str {
    match part {
        "stop" => "Stopping the engine",
        "engine" => "Removing the engine and NVIDIA libraries",
        "caches" => "Clearing the caches",
        "models" => "Deleting the models on this computer",
        _ => "Removing the Manager and app data",
    }
}

/// The parts a machine frees with these switches.
fn planned(m: &V, models: bool) -> f64 {
    ["engine", "caches", "manager"].iter().map(|p| number(&m["parts"][p])).sum::<f64>()
        + if models { number(&m["parts"]["models"]) } else { 0. }
}

/// The app's data folder, less the chats when they stay.
fn app_roots(profile: &Path, keep_chats: bool) -> Roots {
    let roots = Roots::default().root(profile);
    if keep_chats { roots.keep(&profile.join("chats")) } else { roots }
}

struct Run<'a> {
    host: &'a Host,
    done: f64,
    total: f64,
    step: String,
    problems: Vec<V>,
}

impl Run<'_> {
    async fn report(&mut self, step: &str) {
        self.step = step.into();
        let _ = push(&self.host.out, "remove:progress", json!({"step":step,"done":self.done,"total":self.total})).await;
    }
    fn problem(&mut self, p: V) {
        let same = |q: &&V| q["machine"] == p["machine"] && q["kind"] == p["kind"];
        if !self.problems.iter().any(|q| same(&q)) {
            self.problems.push(p);
        }
    }
    /// Remove Basalt through one Manager, following its progress until it is done.
    async fn manager(&mut self, m: &V, models: bool) {
        let here = m["kind"] == "local";
        let id = text(&m["id"]);
        let name = text(&m["name"]).to_owned();
        let unreachable =
            json!({"kind":"unreachable","machine":id,"name":name,"os":m["os"],"root":m["root"],"remote":!here});
        let planned = planned(m, models);
        if !here {
            self.report(&format!("Removing Basalt from {name}")).await;
        }
        let link = tokio::time::timeout(PLAN_WAIT, self.host.link(id)).await;
        let Ok(Ok(c)) = link else { return self.problem(unreachable) };
        let start = c.call("POST", "/m/v1/remove", &json!({"models":models})).await;
        if start.as_ref().is_err_and(|e| !e.to_string().contains("already being removed")) {
            return self.problem(unreachable);
        }
        let (base, mut total, mut misses) = (self.done, planned, 0);
        let st = loop {
            match tokio::time::timeout(Duration::from_secs(5), c.call("GET", "/m/v1/remove", &V::Null)).await {
                Ok(Ok(st)) => {
                    misses = 0;
                    if st["total"].as_f64().is_some_and(|t| t > 0.) && number(&st["total"]) != total {
                        self.total += number(&st["total"]) - total;
                        total = number(&st["total"]);
                    }
                    self.done = base + number(&st["freed"]);
                    let step = if here { local_step(text(&st["part"])).to_owned() } else { self.step.clone() };
                    self.report(&step).await;
                    if st["state"] == "done" {
                        break st;
                    }
                }
                _ => {
                    misses += 1;
                    if misses == 3 {
                        return self.problem(unreachable);
                    }
                }
            }
            sleep(Duration::from_millis(200)).await;
        };
        self.host.connections.lock().await.remove(id);
        for l in list(&st["left"]) {
            let mut p = json!({"machine":id,"name":name,"remote":!here,"part":l["part"],"error":l["error"]});
            p["kind"] = json!(if l["in_use"] == true { "in_use" } else { "failed" });
            if let Some(first) = l["programs"].get(0) {
                p["program"] = first[0].clone();
                p["pid"] = first[1].clone();
            }
            self.problem(p);
        }
    }
    /// Delete `path` inside the app's data folder, counting what it frees.
    async fn local_files(&mut self, roots: Roots, path: PathBuf, part: &str) {
        let freed = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let (seen, p) = (freed.clone(), path.clone());
        let job = tokio::task::spawn_blocking(move || {
            remove::delete(&roots, &p, &mut |b| {
                seen.fetch_add(b, std::sync::atomic::Ordering::Relaxed);
            })
        });
        let base = self.done;
        tokio::pin!(job);
        let out = loop {
            tokio::select! {
                out = &mut job => break out,
                _ = sleep(Duration::from_millis(200)) => {
                    self.done = base + freed.load(std::sync::atomic::Ordering::Relaxed) as f64;
                    let step = self.step.clone();
                    self.report(&step).await;
                }
            }
        };
        let out = out.unwrap_or_else(|e| remove::Outcome {
            freed: 0,
            left: vec![remove::Left { path, bytes: 0, error: e.to_string(), in_use: false }],
        });
        self.done = base + out.freed as f64;
        if let Some(l) = out.left.first() {
            let kind = if l.in_use { "in_use" } else { "failed" };
            self.problem(json!({"kind":kind,"machine":"","name":"","part":part,"error":l.error}));
        }
    }
}

impl Host {
    /// What removing frees on each paired machine (asked of its Manager) and here, where models and chats are, and the
    /// OS's last step for the app itself.
    pub async fn removal_plan(&self) -> Result<V> {
        let machines = self.store.lock().await.doc["machines"].clone();
        let mut seen = Vec::new();
        let mut unique = Vec::new();
        // a box paired twice (say on the LAN and over SSH) is one Manager
        let mut rows = list(&machines).to_vec();
        rows.sort_by_key(|m| m["kind"] != "local");
        for m in rows {
            if !seen.contains(&m["fingerprint"]) {
                seen.push(m["fingerprint"].clone());
                unique.push(m);
            }
        }
        let asks = unique.iter().map(|m| async move {
            let mut row = json!({"id":m["id"],"name":m["name"],"kind":m["kind"],"reachable":false});
            if m["needsPairing"] == true {
                return row;
            }
            let ask = async { self.link(text(&m["id"])).await?.call("GET", "/m/v1/remove/plan", &V::Null).await };
            if let Ok(Ok(p)) = tokio::time::timeout(PLAN_WAIT, ask).await {
                row["reachable"] = json!(true);
                for k in ["os", "root", "parts", "model_dirs"] {
                    row[k] = p[k].clone();
                }
            }
            row
        });
        let rows = join_all(asks).await;
        let profile = self.profile.clone();
        let (app, chats) = tokio::task::spawn_blocking(move || {
            let chats = remove::disk_use(&profile.join("chats"));
            (remove::disk_use(&profile).saturating_sub(chats), chats)
        })
        .await?;
        let exe = super::Updates::executable().unwrap_or_default();
        Ok(json!({
            "machines": rows,
            "app": {"bytes": app, "chats": chats, "chats_dir": self.profile.join("chats")},
            "last_step": crate::uninstall::last_step(std::env::consts::OS, &exe),
        }))
    }

    /// Remove Basalt: `{models, chats, plan, only}` where `only` lists the machines to try again ("" is this app).
    /// Progress goes out as `remove:progress`; the answer is `{freed, problems}`.
    pub async fn removal_run(&self, a: &V) -> Result<V> {
        self.removing.store(true, std::sync::atomic::Ordering::SeqCst);
        let (models, chats) = (a["models"] == true, a["chats"] == true);
        let only = a["only"].as_array();
        let wanted = |m: &V| only.is_none_or(|ids| ids.contains(&m["id"]));
        let machines: Vec<V> = list(&a["plan"]["machines"]).iter().filter(|m| wanted(m)).cloned().collect();
        let (remote, here): (Vec<V>, Vec<V>) = machines.into_iter().partition(|m| m["kind"] != "local");
        let app = number(&a["plan"]["app"]["bytes"]) + if chats { number(&a["plan"]["app"]["chats"]) } else { 0. };
        let total = remote.iter().chain(&here).map(|m| planned(m, models)).sum::<f64>() + app;
        let mut run = Run { host: self, done: 0., total, step: String::new(), problems: Vec::new() };
        for m in &remote {
            run.manager(m, models).await;
        }
        // the Agent holds the chats and its folder: it ends before either goes. This computer's Manager stays until its
        // own removal has stopped the engine and finished.
        self.stop_agent().await;
        if chats {
            run.report("Removing chats").await;
            run.local_files(app_roots(&self.profile, false), self.profile.join("chats"), "chats").await;
        }
        for m in &here {
            run.report(local_step("stop")).await;
            run.manager(m, models).await;
        }
        self.stop_children().await;
        run.report(local_step("manager")).await;
        // paired-machines.json stays for Try again until Quit; the chats stay unless asked
        let roots = app_roots(&self.profile, !chats);
        for entry in std::fs::read_dir(&self.profile).into_iter().flatten().flatten() {
            let name = entry.file_name();
            if name != "paired-machines.json" && name != "machines.json" && name != "chats" {
                run.local_files(roots.clone(), entry.path(), "manager").await;
            }
        }
        run.report(&run.step.clone()).await;
        Ok(json!({"freed": run.done, "problems": run.problems}))
    }

    /// Quit after removing: the saved device tokens, the Linux menu entry and the app's data folder go (the chats stay
    /// unless removed).
    pub async fn removal_quit(&self, a: &V) -> Result<V> {
        self.removing.store(true, std::sync::atomic::Ordering::SeqCst);
        self.stop_children().await;
        self.store.lock().await.forget_all()?;
        let roots = app_roots(&self.profile, a["chats"] != true);
        let profile = self.profile.clone();
        let out = tokio::task::spawn_blocking(move || remove::delete(&roots, &profile, &mut |_| {})).await?;
        #[cfg(target_os = "linux")]
        crate::launcher::remove_at_uninstall()?;
        match out.left.first() {
            Some(l) => bail!("{}: {}", l.path.display(), l.error),
            None => Ok(V::Null),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[derive(Default)]
    struct Memory(std::sync::Mutex<HashMap<String, String>>);
    impl Vault for Memory {
        fn put(&self, id: &str, token: &str) -> Result<()> {
            self.0.lock().unwrap().insert(id.into(), token.into());
            Ok(())
        }
        fn get(&self, id: &str) -> Result<String> {
            self.0.lock().unwrap().get(id).cloned().context("none")
        }
        fn remove(&self, id: &str) -> Result<()> {
            self.0.lock().unwrap().remove(id);
            Ok(())
        }
    }

    fn host(profile: &Path) -> (Host, async_channel::Receiver<V>) {
        host_with(profile, Default::default())
    }

    fn host_with(profile: &Path, local_manager: process::LocalManager) -> (Host, async_channel::Receiver<V>) {
        basalt_common::fetch::install_tls_provider();
        let (out, events) = async_channel::unbounded();
        let store = vault::Store::new(profile, Box::<Memory>::default()).unwrap();
        let host = Host {
            this: Default::default(),
            upgrades: Default::default(),
            upgraded: Default::default(),
            updates: Default::default(),
            out,
            name: "test".into(),
            profile: profile.into(),
            agent: Mutex::default(),
            local: Mutex::default(),
            local_manager,
            store: Mutex::new(store),
            connections: Mutex::default(),
            removing: Default::default(),
            other_instance_alive: Box::new(|| false),
            instance_id: super::instance_id(),
        };
        (host, events)
    }

    fn profile(base: &Path) -> PathBuf {
        let p = base.join("Basalt Desktop");
        for d in ["agent/docs", "chats", "bin/linux-x64/abc"] {
            fs::create_dir_all(p.join(d)).unwrap();
        }
        fs::write(p.join("agent/settings.json"), "{}").unwrap();
        fs::write(p.join("chats/c_1.json"), vec![b'x'; 9000]).unwrap();
        fs::write(p.join("bin/linux-x64/abc/basalt-agent"), vec![0u8; 20_000]).unwrap();
        fs::write(p.join("composer.json"), "{}").unwrap();
        fs::write(p.join("paired-machines.json"), r#"{"machines":[],"current":null}"#).unwrap();
        p
    }

    #[tokio::test]
    async fn this_apps_data_goes_but_the_chats_stay_unless_asked() {
        let t = tempfile::tempdir().unwrap();
        let p = profile(t.path());
        let (host, events) = host(&p);
        let plan = host.removal_plan().await.unwrap();
        assert!(number(&plan["app"]["chats"]) >= 9000.);
        assert!(number(&plan["app"]["bytes"]) >= 20_000.);
        let r = host.removal_run(&json!({"models":true,"chats":false,"plan":plan})).await.unwrap();
        assert_eq!(r["problems"], json!([]));
        assert!(number(&r["freed"]) >= 20_000.);
        let mut left: Vec<String> =
            fs::read_dir(&p).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        assert_eq!(left, ["chats", "paired-machines.json"]);
        let steps: Vec<V> = std::iter::from_fn(|| events.try_recv().ok()).collect();
        assert!(steps.iter().all(|e| e["event"] == "remove:progress"));
        assert_eq!(steps.last().unwrap()["data"]["step"], "Removing the Manager and app data");
        // nothing reconnects once removal started
        assert!(host.connection("x").await.is_err());
        host.removal_quit(&json!({"chats":false})).await.unwrap();
        assert_eq!(fs::read_dir(&p).unwrap().count(), 1);
        assert!(p.join("chats/c_1.json").exists());
    }

    #[tokio::test]
    async fn chats_go_when_asked_and_quit_leaves_nothing() {
        let t = tempfile::tempdir().unwrap();
        let p = profile(t.path());
        let outside = t.path().join("projects");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("main.rs"), "fn main() {}").unwrap();
        let (host, _events) = host(&p);
        let plan = host.removal_plan().await.unwrap();
        let r = host.removal_run(&json!({"models":false,"chats":true,"plan":plan})).await.unwrap();
        assert_eq!(r["problems"], json!([]));
        assert!(!p.join("chats").exists());
        host.removal_quit(&json!({"chats":true})).await.unwrap();
        assert!(!p.exists());
        assert!(outside.join("main.rs").exists());
    }

    #[tokio::test]
    async fn a_box_that_does_not_answer_is_a_problem_with_its_name() {
        let t = tempfile::tempdir().unwrap();
        let p = profile(t.path());
        let (host, _events) = host(&p);
        // nothing listens on this port
        let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let m = json!({"name":"box","kind":"lan","host":"127.0.0.1","port":free,"fingerprint":"ab".repeat(32),
                       "token":"t"});
        let m = host.store.lock().await.add(m).unwrap();
        let plan = host.removal_plan().await.unwrap();
        assert_eq!(plan["machines"][0]["reachable"], false);
        let r = host.removal_run(&json!({"models":false,"chats":false,"plan":plan})).await.unwrap();
        assert_eq!(r["problems"][0]["kind"], "unreachable");
        assert_eq!(r["problems"][0]["machine"], m["id"]);
        assert_eq!(r["problems"][0]["name"], "box");
        host.removal_quit(&json!({"chats":false})).await.unwrap();
        assert!(host.store.lock().await.token(text(&m["id"])).is_err(), "the token left the keychain");
    }

    /// A Manager the app starts itself, on a free loopback port with its own data folder holding an engine, NVIDIA
    /// libraries, caches and a model.
    fn own_manager(base: &Path) -> (process::LocalManager, PathBuf) {
        let data = base.join("manager");
        let files = [
            ("engines/v9.0.1/bin/basalt", 30_000),
            ("cuda/13.1.0.3/libcublas.so.13", 40_000),
            ("cache/conversations/c.bin", 5_000),
            ("models/keep.basalt", 100),
        ];
        for (f, n) in files {
            fs::create_dir_all(data.join(f).parent().unwrap()).unwrap();
            fs::write(data.join(f), vec![1u8; n]).unwrap();
        }
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let settings = json!({"port":port,"lan":false,"name":"Test box",
                              "model_dirs":[{"path":data.join("models"),"writable":true}]});
        fs::write(data.join("manager.json"), settings.to_string()).unwrap();
        (process::LocalManager { port, options: vec!["--data-dir".into(), data.clone().into()] }, data)
    }

    async fn pair_here(host: &Host) -> V {
        host.pair_local().await.unwrap()
    }

    async fn answers(host: &Host) -> bool {
        let probe = Remote::new(json!({"host":"127.0.0.1","port":host.local_manager.port})).unwrap();
        probe.call("GET", "/m/v1/hello", &V::Null).await.is_ok()
    }

    /// The Manager the app starts for this computer is the one bundled in it, so it is as new as the app. Dev builds
    /// of 0.1.0 are older than every build that carries a higher workspace version.
    #[tokio::test]
    async fn the_bundled_local_manager_is_this_build_and_newer_than_the_0_1_0_dev_builds() {
        let t = tempfile::tempdir().unwrap();
        let p = profile(t.path());
        let (manager, _data) = own_manager(t.path());
        let (host, _events) = host_with(&p, manager);
        host.local().await.unwrap();
        let probe = Remote::new(json!({"host":"127.0.0.1","port":host.local_manager.port})).unwrap();
        let hello = probe.call("GET", "/m/v1/hello", &V::Null).await.unwrap();
        host.stop_children().await;
        let version = semver::Version::parse(text(&hello["version"])).unwrap();
        assert_eq!(version.to_string(), env!("CARGO_PKG_VERSION"));
        assert!(version > semver::Version::new(0, 1, 0), "{version}");
    }

    #[tokio::test]
    async fn quitting_ends_the_manager_this_run_started() {
        let t = tempfile::tempdir().unwrap();
        let p = profile(t.path());
        let (manager, _data) = own_manager(t.path());
        let (host, _events) = host_with(&p, manager);
        pair_here(&host).await;
        assert!(host.local.lock().await.is_some() && answers(&host).await);
        host.stop_local().await;
        assert!(host.local.lock().await.is_none() && !answers(&host).await);
    }

    /// Velopack renames the installation folder to update. On Windows a process whose working directory is inside it
    /// blocks that, so neither the Manager nor the Agent may inherit the app's directory.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn the_manager_and_agent_run_in_the_data_folder() {
        let t = tempfile::tempdir().unwrap();
        let p = profile(t.path());
        let (manager, _data) = own_manager(t.path());
        let (host, _events) = host_with(&p, manager);
        pair_here(&host).await;
        host.agent_request(&json!(["GET", "/a/v1/hello", null, false])).await.unwrap();
        let cwd = |pid: u32| fs::read_link(format!("/proc/{pid}/cwd")).unwrap();
        let (m, a) = (
            host.local.lock().await.as_ref().unwrap().id().unwrap(),
            host.agent.lock().await.as_ref().unwrap().child.id().unwrap(),
        );
        assert_eq!(cwd(m).canonicalize().unwrap(), p.canonicalize().unwrap());
        assert_eq!(cwd(a).canonicalize().unwrap(), p.canonicalize().unwrap());
        host.stop_local().await;
    }

    #[tokio::test]
    async fn quitting_leaves_a_manager_it_did_not_start_running() {
        let t = tempfile::tempdir().unwrap();
        let p = profile(t.path());
        let (manager, _data) = own_manager(t.path());
        let second_manager = process::LocalManager { port: manager.port, options: manager.options.clone() };
        let (mut first, _events) = host_with(&p, manager);
        pair_here(&first).await;
        assert!(first.local.lock().await.is_some() && answers(&first).await);
        // The second launch finds the Manager running and does not own it:
        // quitting here must not stop the engine for the first instance.
        let (second, _events) = host_with(&p, second_manager);
        pair_here(&second).await;
        assert!(second.local.lock().await.is_none() && answers(&second).await);
        // The first instance is still running and owns the Manager, so
        // quitting here leaves it alone.
        second.stop_local().await;
        assert!(answers(&first).await);
        // Once it is the last instance, quitting stops the Manager, whether
        // or not it started it: the owner may have been killed instead.
        first.other_instance_alive = Box::new(|| false);
        first.stop_local().await;
        assert!(first.local.lock().await.is_none() && !answers(&first).await);
    }

    #[tokio::test]
    async fn quitting_with_another_instance_open_detaches_instead_of_killing_the_manager() {
        let t = tempfile::tempdir().unwrap();
        let p = profile(t.path());
        let (manager, _data) = own_manager(t.path());
        let (mut host, _events) = host_with(&p, manager);
        pair_here(&host).await;
        assert!(host.local.lock().await.is_some() && answers(&host).await);
        // Another instance is open: quitting detaches the child handle (dropping
        // it would kill the Manager) and leaves it running for that instance.
        host.other_instance_alive = Box::new(|| true);
        host.stop_local().await;
        assert!(host.local.lock().await.is_none() && answers(&host).await);
        // As the last instance, quitting stops it, even without the child handle.
        host.other_instance_alive = Box::new(|| false);
        host.stop_local().await;
        assert!(!answers(&host).await);
    }

    #[tokio::test]
    async fn quitting_both_instances_at_once_still_stops_the_manager() {
        let t = tempfile::tempdir().unwrap();
        let p = profile(t.path());
        let (manager, _data) = own_manager(t.path());
        let second_manager = process::LocalManager { port: manager.port, options: manager.options.clone() };
        let (mut first, _events) = host_with(&p, manager);
        pair_here(&first).await;
        let (second, _events) = host_with(&p, second_manager);
        pair_here(&second).await;
        assert!(answers(&second).await);
        // The owner quits first and releases ownership, so the second
        // instance knows it is the last one even while the owner's
        // process is still exiting.
        first.other_instance_alive = Box::new(|| true);
        first.stop_local().await;
        assert!(answers(&second).await);
        second.stop_local().await;
        assert!(!answers(&second).await);
    }

    #[tokio::test]
    async fn quitting_the_last_instance_stops_a_manager_its_owner_was_killed_with() {
        let t = tempfile::tempdir().unwrap();
        let p = profile(t.path());
        let (manager, _data) = own_manager(t.path());
        let second_manager = process::LocalManager { port: manager.port, options: manager.options.clone() };
        let (first, _events) = host_with(&p, manager);
        pair_here(&first).await;
        assert!(answers(&first).await);
        let (second, _events) = host_with(&p, second_manager);
        pair_here(&second).await;
        // The owner was killed, not quit: it never ran stop_local, so its
        // child handle is gone and its owner file stays behind, naming a
        // dead instance. The last instance to quit must stop the Manager.
        std::mem::forget(first.local.lock().await.take().unwrap());
        std::fs::write(p.join("manager-owner"), format!("999999:{}", first.instance_id)).unwrap();
        second.stop_local().await;
        assert!(!answers(&second).await);
    }

    #[tokio::test]
    async fn cancelling_a_local_pairing_does_not_leave_a_device() {
        struct Locked(bool);
        impl Vault for Locked {
            fn prepare(&self) -> Result<()> {
                ensure!(self.0, Keychain::Locked);
                Ok(())
            }
            fn put(&self, _: &str, _: &str) -> Result<()> {
                Err(Keychain::Locked.into())
            }
            fn get(&self, _: &str) -> Result<String> {
                unreachable!()
            }
            fn remove(&self, _: &str) -> Result<()> {
                unreachable!()
            }
        }
        let t = tempfile::tempdir().unwrap();
        let p = profile(t.path());
        let (manager, data) = own_manager(t.path());
        let (host, _events) = host_with(&p, manager);
        let file = data.join("devices.json");
        for unlocked in [false, true] {
            *host.store.lock().await = vault::Store::new(&p, Box::new(Locked(unlocked))).unwrap();
            let error = host.call("pair:local", &json!([])).await.unwrap_err();
            assert_eq!(error.to_string(), KEYRING_LOCKED);
            assert!(host.store.lock().await.current().is_null());
            if unlocked {
                assert_eq!(serde_json::from_slice::<V>(&fs::read(&file).unwrap()).unwrap(), json!([]));
            } else {
                assert!(!file.exists());
            }
        }
        *host.store.lock().await = vault::Store::new(&p, Box::<Memory>::default()).unwrap();
        host.call("pair:local", &json!([])).await.unwrap();
        assert_eq!(list(&serde_json::from_slice::<V>(&fs::read(&file).unwrap()).unwrap()).len(), 1);
        host.stop_children().await;
    }

    #[tokio::test]
    async fn this_computer_pairs_again_after_its_own_pairing_is_revoked() {
        let t = tempfile::tempdir().unwrap();
        let p = profile(t.path());
        let (manager, _data) = own_manager(t.path());
        let (host, _events) = host_with(&p, manager);
        let old = pair_here(&host).await;
        let device = format!("/m/v1/devices/{}", text(&old["device"]));
        host.call("manager:request", &json!(["DELETE", device, null])).await.unwrap();
        let e = host.call("manager:request", &json!(["GET", "/m/v1/devices", null])).await.unwrap_err();
        assert_eq!(e.to_string(), PAIR_AGAIN);
        // the next start opens it as a machine that needs pairing
        assert_eq!(host.call("machines:current", &json!([])).await.unwrap()["needsPairing"], true);
        let new = pair_here(&host).await;
        assert_ne!(new["device"], old["device"]);
        assert_eq!(list(&host.call("machines:list", &json!([])).await.unwrap()).len(), 1);
        host.call("manager:request", &json!(["GET", "/m/v1/devices", null])).await.unwrap();
        host.stop_children().await;
    }

    fn left_in(data: &Path) -> Vec<String> {
        let mut left: Vec<String> =
            fs::read_dir(data).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        left
    }

    #[tokio::test]
    async fn the_manager_this_app_started_removes_basalt_after_the_agent_and_chats() {
        let t = tempfile::tempdir().unwrap();
        let p = profile(t.path());
        let (local_manager, data) = own_manager(t.path());
        let (host, events) = host_with(&p, local_manager);
        let m = pair_here(&host).await;
        host.agent_request(&json!(["GET", "/a/v1/hello", null, false])).await.unwrap();
        assert!(host.agent.lock().await.is_some() && host.local.lock().await.is_some());
        let plan = host.removal_plan().await.unwrap();
        assert_eq!(plan["machines"][0]["reachable"], true);
        // when the chats go, the Agent has ended and this computer's Manager still runs
        let watch = async {
            loop {
                let e = events.recv().await.unwrap();
                if e["data"]["step"] == "Removing chats" {
                    let manager = host.local.lock().await.as_mut().map(|c| c.try_wait().unwrap().is_none());
                    return (host.agent.lock().await.is_none(), manager);
                }
            }
        };
        let args = json!({"models":false,"chats":true,"plan":plan});
        let (r, seen) = tokio::join!(host.removal_run(&args), tokio::time::timeout(Duration::from_secs(60), watch));
        let r = r.unwrap();
        assert_eq!(seen.unwrap(), (true, Some(true)));
        assert_eq!(r["problems"], json!([]), "{r}");
        assert_eq!(left_in(&data), ["models"]);
        assert!(data.join("models/keep.basalt").exists());
        assert!(!p.join("chats").exists());
        assert!(host.local.lock().await.is_none() && host.agent.lock().await.is_none());
        assert!(!host.connections.lock().await.contains_key(text(&m["id"])));
    }

    #[tokio::test]
    async fn try_again_starts_this_computers_manager_again() {
        let t = tempfile::tempdir().unwrap();
        let p = profile(t.path());
        let (local_manager, data) = own_manager(t.path());
        let (host, _events) = host_with(&p, local_manager);
        let m = pair_here(&host).await;
        let plan = host.removal_plan().await.unwrap();
        // the Manager ends on its own after the app connected to it: the first try finds nobody answering
        host.local.lock().await.as_mut().unwrap().kill().await.unwrap();
        let r = host.removal_run(&json!({"models":false,"chats":false,"plan":plan})).await.unwrap();
        assert_eq!(r["problems"][0]["kind"], "unreachable");
        assert_eq!(r["problems"][0]["machine"], m["id"]);
        assert!(data.join("engines").exists());
        let r = host.removal_run(&json!({"models":false,"chats":false,"plan":plan,"only":[m["id"]]})).await.unwrap();
        assert_eq!(r["problems"], json!([]), "{r}");
        assert_eq!(left_in(&data), ["models"]);
        assert!(host.local.lock().await.is_none());
    }
}

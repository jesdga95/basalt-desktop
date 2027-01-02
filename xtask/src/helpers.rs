// Builds every helper the bundle needs from the current tree, so a staged Manager is never older than the app.
use super::*;

const MUSL: &str = "x86_64-unknown-linux-musl";
const SOURCES: &str = "sources.json";

struct Job {
    platform: &'static str,
    triple: &'static str,
    zig: bool,
}

/// The Managers to cross build on this host, besides the host's own. Every host builds the static Linux x64 Manager
/// (natively on Linux x64, with zig elsewhere). A Mac builds both Mac Managers.
fn jobs() -> Result<Vec<Job>> {
    let linux = Job { platform: "linux-x64", triple: MUSL, zig: host()? != "linux-x64" };
    let mut jobs = vec![linux];
    if env::consts::OS == "macos" {
        jobs.push(Job { platform: "macos-arm64", triple: "aarch64-apple-darwin", zig: false });
        jobs.push(Job { platform: "macos-x64", triple: "x86_64-apple-darwin", zig: false });
    }
    Ok(jobs)
}

fn succeeds(cmd: &mut Command) -> bool {
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}

fn has_target(triple: &str) -> bool {
    let rustc = env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let Ok(out) = Command::new(rustc).args(["--print", "sysroot"]).output() else { return false };
    Path::new(String::from_utf8_lossy(&out.stdout).trim()).join("lib/rustlib").join(triple).join("lib").is_dir()
}

fn has_zig() -> bool {
    succeeds(Command::new("zig").arg("version")) || succeeds(Command::new("python3").args(["-m", "ziglang", "version"]))
}

/// Fails before any build when a tool or Rust target the bundle needs is missing, naming how to install it.
fn require_tools(jobs: &[Job]) -> Result<()> {
    let mut commands = Vec::new();
    let zig = jobs.iter().any(|j| j.zig);
    if zig && !has_zig() {
        commands.push(match env::consts::OS {
            "macos" => "brew install zig cmake".to_string(),
            "windows" => "winget install zig.zig Kitware.CMake".to_string(),
            _ => "pip install ziglang   # or install zig from https://ziglang.org/download".to_string(),
        });
    }
    if zig && !succeeds(cargo("zigbuild").arg("--help")) {
        commands.push("cargo install cargo-zigbuild".to_string());
    }
    let missing: Vec<_> = jobs.iter().map(|j| j.triple).filter(|t| !has_target(t)).collect();
    if !missing.is_empty() {
        commands.push(format!("rustup target add {}", missing.join(" ")));
    }
    if !commands.is_empty() {
        bail!(
            "Staging builds every Manager from the current tree and needs tools that are missing here. Install them \
             and run it again:\n  {}\n(docs/building.md lists the requirements.)",
            commands.join("\n  ")
        );
    }
    Ok(())
}

fn install(source: &Path, dest: &Path) -> Result<()> {
    fs::create_dir_all(dest.parent().unwrap())?;
    // Replace atomically so a running copy is never modified.
    let tmp = dest.with_extension("new");
    fs::copy(source, &tmp).with_context(|| format!("Copy {}", source.display()))?;
    fs::rename(tmp, dest)?;
    Ok(())
}

fn cross(job: &Job, target: &Path) -> Result<PathBuf> {
    let mut cmd = if job.zig { cargo("zigbuild") } else { cargo("build") };
    cmd.args(["--release", "-p", "basalt-manager", "--target", job.triple]);
    if job.triple == MUSL && !job.zig && env::var_os("CC_x86_64_unknown_linux_musl").is_none() {
        // The target is static, so any gcc can compile its C dependencies; musl-gcc is used when present.
        cmd.env(
            "CC_x86_64_unknown_linux_musl",
            if succeeds(Command::new("musl-gcc").arg("--version")) { "musl-gcc" } else { "gcc" },
        );
    }
    run(&mut cmd)?;
    // No cross build targets Windows, so the file has no suffix, whatever the host.
    Ok(target.join(job.triple).join("release/basalt-manager"))
}

/// Digest of everything a Manager is built from, as the working tree has it now.
fn source_digest() -> Result<String> {
    let out = Command::new("git")
        .args(["ls-files", "-z", "--cached", "--others", "--exclude-standard", "--"])
        .args(["manager", "common", "Cargo.toml", "Cargo.lock"])
        .output()
        .context("Starting git")?;
    ensure!(out.status.success(), "git ls-files failed");
    let mut files: Vec<_> = out.stdout.split(|b| *b == 0).filter(|f| !f.is_empty()).collect();
    files.sort();
    let mut hash = Sha256::new();
    for file in files {
        let path = Path::new(std::str::from_utf8(file)?);
        // A file deleted from the tree but still indexed is not part of the sources.
        if let Ok(bytes) = fs::read(path) {
            hash.update((file.len() as u64).to_le_bytes());
            hash.update(file);
            hash.update(Sha256::digest(&bytes));
        }
    }
    Ok(hex::encode(hash.finalize()))
}

fn read_sources(root: &Path) -> Manifest {
    fs::read(root.join(SOURCES)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// Writes the checksums of everything in the bundle. `built` platforms get the current sources as their stamp; the
/// others keep the stamp they had, since this host did not build them.
fn write_bundle(root: &Path, built: &[&str]) -> Result<()> {
    manifest(root)?;
    let current = source_digest()?;
    let mut stamps = read_sources(root);
    for platform in built {
        stamps.insert((*platform).into(), current.clone());
    }
    fs::write(root.join(SOURCES), serde_json::to_string_pretty(&stamps)? + "\n")?;
    Ok(())
}

/// The CI path: the artifacts of one revision were extracted into the bundle, so everything present is current.
pub fn stamp_all(root: &Path) -> Result<()> {
    let platforms: Vec<_> = fs::read_dir(root)?
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    write_bundle(root, &platforms.iter().map(String::as_str).collect::<Vec<_>>())
}

pub fn stage(target: &Path, root: &Path) -> Result<()> {
    let jobs = jobs()?;
    require_tools(&jobs)?;
    let platform = host()?;
    let app = app_target()?;
    let mac = env::consts::OS == "macos";
    // Mac Managers come from the per-architecture builds and the Linux x64 one is always the static build, so the
    // host build supplies a Manager only on other hosts.
    let host_manager = !mac && platform != "linux-x64";
    let mut host_build = cargo("build");
    host_build.args(["--release", "-p", "basalt-agent"]);
    if host_manager {
        host_build.args(["-p", "basalt-manager"]);
    }
    run(&mut host_build)?;
    install(
        &target.join("release").join(format!("basalt-agent{EXE}")),
        &root.join(&platform).join(format!("basalt-agent{EXE}")),
    )?;
    // An app for the other Mac processor embeds that processor's Agent too.
    if let Some(triple) = app {
        run(cargo("build").args(["--release", "-p", "basalt-agent", "--target", triple]))?;
        install(&target.join(triple).join("release/basalt-agent"), &root.join("macos-arm64/basalt-agent"))?;
    }
    let mut built = Vec::new();
    if host_manager {
        let name = format!("basalt-manager{EXE}");
        install(&target.join("release").join(&name), &root.join(&platform).join(name))?;
        built.push(platform.as_str());
    }
    for job in &jobs {
        let binary = cross(job, target)?;
        install(&binary, &root.join(job.platform).join("basalt-manager"))?;
        built.push(job.platform);
    }
    write_bundle(root, &built)
}

/// Fails when a Manager this host builds was staged from other sources than the current ones. Others are only
/// reported, since they come from another machine.
pub fn check_fresh(root: &Path) -> Result<()> {
    let current = source_digest()?;
    let stamps = read_sources(root);
    let mut mine: Vec<String> = jobs()?.into_iter().map(|j| j.platform.to_string()).collect();
    if env::consts::OS == "windows" || host()? == "linux-arm64" {
        mine.push(host()?);
    }
    for platform in fs::read_dir(root)?.filter_map(|e| e.ok()).filter(|e| e.path().is_dir()) {
        let platform = platform.file_name().to_string_lossy().into_owned();
        if stamps.get(&platform) == Some(&current) {
            continue;
        }
        if mine.contains(&platform) {
            bail!("The staged {platform} Manager is older than the sources. Run cargo xtask stage.");
        }
        println!(
            "Warning: the staged {platform} Manager was not built from the current sources; stage it on its own platform."
        );
    }
    Ok(())
}

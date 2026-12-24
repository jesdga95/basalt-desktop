use super::*;
use memchr::memmem;
use std::process::Stdio;

pub fn build(target: &Path, dist: bool) -> Result<PathBuf> {
    helpers::check_fresh(Path::new(BUNDLE))?;
    let cross = app_target()?;
    let mut command = cargo("build");
    command.args(["-p", DESKTOP]);
    if dist {
        command.args(["--profile", "desktop"]);
    }
    if let Some(triple) = cross {
        command.args(["--target", triple]);
    }
    run(&mut command)?;
    let profile = if dist { "desktop" } else { "debug" };
    let dir = target.join(profile);
    let binary = match cross {
        // A cross build lands in its own folder; the bundle stays where every later step looks for it.
        Some(triple) => target.join(triple).join(profile).join(format!("{DESKTOP}{EXE}")),
        None => dir.join(format!("{DESKTOP}{EXE}")),
    };
    let output = target.join("dist");
    if dist {
        fs::create_dir_all(&output)?;
    }
    let package = output.join(format!("Basalt-{}", app_platform()?));
    match env::consts::OS {
        "macos" => {
            let bundle = dir.join("Basalt.app");
            let contents = bundle.join("Contents");
            let exe = contents.join("MacOS/Basalt");
            fs::create_dir_all(contents.join("MacOS"))?;
            fs::create_dir_all(contents.join("Resources"))?;
            // Replace the executable atomically so rebuilding cannot modify a running process.
            fs::copy(binary, exe.with_extension("new"))?;
            fs::rename(exe.with_extension("new"), &exe)?;
            fs::copy("desktop/assets/app-icon/icon.icns", contents.join("Resources/Basalt.icns"))?;
            for notice in ["LICENSE", "THIRD_PARTY_LICENSES"] {
                fs::copy(notice, contents.join("Resources").join(notice))?;
            }
            fs::write(
                contents.join("Info.plist"),
                include_str!("Info.plist").replace("@VERSION@", env!("CARGO_PKG_VERSION")),
            )?;
            run(Command::new("codesign").args(["--force", "--sign", "-"]).arg(&bundle))?;
            if dist {
                run(Command::new("hdiutil")
                    .args(["create", "-ov", "-format", "UDZO", "-volname", "Basalt", "-srcfolder"])
                    .arg(bundle)
                    .arg(package.with_extension("dmg")))?;
            }
            Ok(exe)
        }
        "linux" => {
            if dist {
                run(Command::new("tar")
                    .arg("-czf")
                    .arg(package.with_extension("tar.gz"))
                    .arg("-C")
                    .arg(&dir)
                    .arg(DESKTOP))?;
            }
            Ok(binary)
        }
        "windows" => {
            if dist {
                fs::copy(&binary, package.with_extension("exe"))?;
            }
            Ok(binary)
        }
        other => bail!("Unsupported desktop OS {other}"),
    }
}

pub fn verify(target: &Path, root: &Path, launch: bool) -> Result<()> {
    let dir = target.join("desktop");
    let bundle = dir.join("Basalt.app");
    let mac = cfg!(target_os = "macos");
    let file = if mac { bundle.join("Contents/MacOS/Basalt") } else { dir.join(format!("{DESKTOP}{EXE}")) };
    let binary = fs::read(&file).with_context(|| format!("Read {}", file.display()))?;
    let sums = read_manifest(root)?;
    let local = app_platform()?;
    // Verify every Manager actually staged in the bundle, plus this host's Agent. Deriving the platform list from
    // the bundle leaves a full release unchanged and lets a partial bundle (the Windows and Linux Managers the Ada
    // workflow stages) verify without the Managers it does not carry.
    let mut required: Vec<String> = fs::read_dir(root)?
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    required.sort();
    for (platform, kind) in required.iter().map(|p| (p.as_str(), "manager")).chain([(local.as_str(), "agent")]) {
        let suffix = if platform.starts_with("windows-") { ".exe" } else { "" };
        let key = format!("{platform}/basalt-{kind}{suffix}");
        let bytes = fs::read(root.join(&key)).with_context(|| format!("Read {key}"))?;
        ensure!(sums.get(&key) == Some(&digest(&bytes)), "Checksum mismatch for {key}");
        ensure!(!bytes.is_empty() && memmem::find(&binary, &bytes).is_some(), "Missing embedded {key}");
        println!("Verified embedded {key}");
    }
    if mac {
        check_arch(&file, if local == "macos-arm64" { "arm64" } else { "x86_64" })?;
        check_bundle(&bundle)?;
        let libraries = Command::new("otool").arg("-L").arg(&file).output()?;
        ensure!(
            libraries.status.success() && !forbidden(&String::from_utf8_lossy(&libraries.stdout)),
            "Unexpected runtime dependency"
        );
        run(Command::new("codesign").args(["--verify", "--strict"]).arg(&bundle))?;
    }
    if cfg!(target_os = "linux") {
        check_linux_libraries(&file)?;
    }
    if launch {
        ensure!(mac, "Isolated bundle launch requires macOS");
        ensure!(app_target()?.is_none(), "This host cannot launch the {local} app it built; run it on that processor");
        smoke_test(&bundle)?;
    }
    println!("Verified {}", file.display());
    Ok(())
}

/// Shared libraries every desktop Linux install has. Anything else must be linked statically or loaded at runtime with
/// a clear failure, since users install nothing besides the app.
const LINUX_LIBRARIES: &[&str] =
    &["libc.so.6", "libm.so.6", "libgcc_s.so.1", "ld-linux-x86-64.so.2", "ld-linux-aarch64.so.1", "libxcb.so.1"];

fn check_linux_libraries(file: &Path) -> Result<()> {
    let out = Command::new("readelf").arg("-d").arg(file).output().context("Starting readelf")?;
    ensure!(out.status.success(), "readelf failed on {}", file.display());
    let text = String::from_utf8_lossy(&out.stdout);
    for name in text.lines().filter(|l| l.contains("(NEEDED)")).filter_map(|l| l.split('[').nth(1)?.split(']').next()) {
        ensure!(
            LINUX_LIBRARIES.contains(&name),
            "{name} is not on a stock desktop. Link it statically (scripts/xkb-static.sh and BASALT_XKB_STATIC for \
             libxkbcommon) or load it at runtime."
        );
    }
    println!("Verified the shared libraries of {}", file.display());
    Ok(())
}

/// The executable must be for the processor the package is named for (a universal one is not what is built).
fn check_arch(file: &Path, expected: &str) -> Result<()> {
    let out = Command::new("lipo").arg("-archs").arg(file).output().context("Starting lipo")?;
    ensure!(out.status.success(), "lipo failed on {}", file.display());
    let archs = String::from_utf8_lossy(&out.stdout);
    ensure!(archs.trim() == expected, "{} is {}, not {expected}", file.display(), archs.trim());
    println!("Verified {expected} for {}", file.display());
    Ok(())
}

fn forbidden(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    ["electron", "chromium", "libnode", "node.framework", ".asar"].iter().any(|pattern| lower.contains(pattern))
}

fn check_bundle(path: &Path) -> Result<()> {
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        ensure!(!forbidden(&entry.file_name().to_string_lossy()), "Unexpected runtime in {}", path.display());
        if entry.file_type()?.is_dir() {
            check_bundle(&entry.path())?;
        }
    }
    Ok(())
}

fn smoke_test(bundle: &Path) -> Result<()> {
    use std::{collections::HashSet, thread::sleep, time::Duration};
    let temp = tempfile::tempdir()?;
    let app = temp.path().join("Basalt.app");
    run(Command::new("ditto").arg(bundle).arg(&app))?;
    let path = "/usr/bin:/bin";
    for name in ["node", "electron"] {
        ensure!(!env::split_paths(path).any(|part| part.join(name).exists()), "Unexpected runtime on test PATH");
    }
    let mut child = ChildGuard(
        Command::new(app.join("Contents/MacOS/Basalt"))
            .current_dir(temp.path())
            .env_clear()
            .env("HOME", temp.path())
            .env("TMPDIR", temp.path())
            .env("PATH", path)
            .env("BASALT_NATIVE_PROFILE", temp.path().join("profile"))
            .stdin(Stdio::null())
            .spawn()?,
    );
    for i in 0..32 {
        sleep(Duration::from_millis(250));
        ensure!(child.0.try_wait()?.is_none(), "The desktop exited during startup");
        let table = Command::new("ps").args(["-axo", "pid=,ppid=,comm="]).output()?;
        ensure!(table.status.success(), "Unable to inspect the desktop process");
        let table = String::from_utf8_lossy(&table.stdout);
        let rows: Vec<_> = table
            .lines()
            .filter_map(|line| {
                let mut fields = line.split_whitespace();
                Some((
                    fields.next()?.parse::<u32>().ok()?,
                    fields.next()?.parse::<u32>().ok()?,
                    fields.collect::<Vec<_>>().join(" "),
                ))
            })
            .collect();
        let mut ids = HashSet::from([child.0.id()]);
        let mut agent = false;
        loop {
            let count = ids.len();
            for (pid, parent, cmd) in &rows {
                if ids.contains(parent) {
                    let name = Path::new(cmd).file_name().unwrap_or_default().to_string_lossy();
                    ensure!(!forbidden(&name) && name != "node", "Unexpected process {name}");
                    ids.insert(*pid);
                    agent |= name == "basalt-agent";
                }
            }
            if ids.len() == count {
                break;
            }
        }
        if agent && i >= 14 {
            println!("Verified isolated startup with embedded Agent");
            return Ok(());
        }
    }
    bail!("The isolated app did not start its embedded Agent")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_nested_bundle_dependencies() {
        let dir = tempfile::tempdir().unwrap();
        let libs = dir.path().join("Frameworks");
        fs::create_dir(&libs).unwrap();
        fs::write(libs.join("Basalt"), []).unwrap();
        check_bundle(dir.path()).unwrap();
        fs::write(libs.join("Electron Framework"), []).unwrap();
        assert!(check_bundle(dir.path()).is_err());
    }
}

// Share the renderer's path data so both sets of controls use the same artwork.
fn main() {
    bundle();
    let source = "../src/renderer/dom.ts";
    println!("cargo:rerun-if-changed={source}");
    let dom = std::fs::read_to_string(source).unwrap();
    let paths = dom.split_once("const P = {").unwrap().1.split_once("\n};").unwrap().0;
    let mut icons = String::from("match path {\n");
    for line in paths.lines().map(str::trim).filter(|s| !s.is_empty() && !s.starts_with("//")) {
        let (name, path) = line.split_once(": '").expect("icon name and SVG path");
        let body = path.strip_suffix("',").unwrap().replace("currentColor", "white");
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="white" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round">{body}</svg>"#
        );
        icons.push_str(&format!("{name:?}=>Some({svg:?}),\n"));
    }
    // The dashboard card uses a separate 16-point icon set.
    let source = "../src/renderer/benchdialog.ts";
    println!("cargo:rerun-if-changed={source}");
    let card = std::fs::read_to_string(source).unwrap();
    let paths = card.split_once("const ICONS = {").unwrap().1.split_once("\n};").unwrap().0;
    for line in paths.lines().map(str::trim).filter(|s| !s.is_empty()) {
        let (name, svg) = line.split_once(": '").expect("card icon");
        let svg = svg.strip_suffix("',").unwrap().replace(
            "class=\"ic\"",
            r#"width="16" height="16" xmlns="http://www.w3.org/2000/svg" fill="none" stroke="white" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round""#,
        );
        icons.push_str(&format!("\"card-{name}\"=>Some({svg:?}),\n"));
    }
    let settings = "../src/renderer/views/settings.ts";
    println!("cargo:rerun-if-changed={settings}");
    let raw = std::fs::read_to_string(settings).unwrap();
    let supports = raw.split_once("const SUPPORT:").unwrap().1.lines().skip(1);
    for (name, line) in ["github", "kofi", "paypal"].into_iter().zip(supports) {
        let path = line.split('"').nth(7).expect("support link icon");
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="white" d="{path}"/></svg>"#
        );
        icons.push_str(&format!("\"support-{name}\"=>Some({svg:?}),\n"));
    }
    icons.push_str("_=>None}");
    std::fs::write(std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("icons.rs"), icons).unwrap();
}

fn bundle() {
    use sha2::{Digest, Sha256};
    use std::{env, fs, path::Path};
    let root = Path::new("../resources/bin");
    println!("cargo:rerun-if-changed={}", root.display());
    let sums: serde_json::Value = serde_json::from_slice(
        &fs::read(root.join("manifest.json"))
            .expect("Stage the Manager builds and run node tools/bin-manifest.mjs from the repo root"),
    )
    .expect("Invalid binary manifest");
    let os = env::var("CARGO_CFG_TARGET_OS").unwrap();
    let arch = match env::var("CARGO_CFG_TARGET_ARCH").unwrap().as_str() {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        _ => panic!("Unsupported processor"),
    };
    let local = format!("{os}-{arch}");
    let mut targets = vec!["linux-x64", "macos-arm64", "macos-x64"];
    for t in ["windows-x64", "linux-arm64"] {
        if t == local || root.join(t).exists() {
            targets.push(t);
        }
    }
    let mut entries = String::from("&[");
    for (target, kind) in targets.into_iter().map(|t| (t, "manager")).chain([(local.as_str(), "agent")]) {
        let suffix = if target.starts_with("windows") { ".exe" } else { "" };
        let key = format!("{target}/basalt-{kind}{suffix}");
        let path = root.join(&key).canonicalize().unwrap_or_else(|_| panic!("Missing bundled {key}"));
        let bytes = fs::read(&path).unwrap();
        let digest = hex::encode(Sha256::digest(&bytes));
        assert_eq!(sums[&key], digest, "Checksum mismatch for {key}");
        let valid = match target {
            "macos-arm64" => bytes.starts_with(&[207, 250, 237, 254, 12, 0, 0, 1]),
            "macos-x64" => bytes.starts_with(&[207, 250, 237, 254, 7, 0, 0, 1]),
            "linux-x64" | "linux-arm64" => {
                bytes.starts_with(b"\x7fELF\x02\x01")
                    && bytes.get(18..20) == Some(&[if target == "linux-x64" { 62 } else { 183 }, 0])
            }
            "windows-x64" => {
                bytes.starts_with(b"MZ")
                    && bytes
                        .get(60..64)
                        .map(|offset| u32::from_le_bytes(offset.try_into().unwrap()) as usize)
                        .and_then(|pos| bytes.get(pos..pos + 6))
                        == Some(b"PE\0\0\x64\x86")
            }
            _ => false,
        };
        assert!(valid, "Wrong target format for {key}");
        entries.push_str(&format!(
            "Asset{{target:{target:?},kind:{kind:?},sha:{digest:?},bytes:include_bytes!({path:?})}},"
        ));
    }
    entries.push(']');
    fs::write(Path::new(&env::var_os("OUT_DIR").unwrap()).join("bundle.rs"), entries).unwrap();
    println!("cargo:rustc-env=BASALT_TARGET={local}");
}

// Share the renderer's path data so both sets of controls use the same artwork.
fn main() {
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
    icons.push_str("_=>None}");
    std::fs::write(std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("icons.rs"), icons).unwrap();
}

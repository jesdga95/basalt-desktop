use basalt_desktop::state::{Page, Panel, State, list, text};
use serde_json::{Value, json};

pub fn fixture(dir: &std::path::Path) -> Value {
    serde_json::from_slice(&std::fs::read(dir.join("fixture.json")).unwrap()).unwrap()
}

pub fn load(s: &mut State, f: &Value, scene: &str) {
    let a = &f["answers"];
    s.machine = f["machine"].clone();
    s.machines = json!([s.machine]);
    s.connected = true;
    s.server = a["/m/v1/server"].clone();
    s.frame = f["frame"].clone();
    s.engine = a["/m/v1/engine"].clone();
    s.config = a["/m/v1/config"].clone();
    s.chats = a["/a/v1/chats"]["chats"].clone();
    s.folders = a["/a/v1/folders"]["folders"].clone();
    let c = &a["/a/v1/chats/demo"];
    s.chat.title = text(&c["title"]).into();
    s.chat.id = "demo".into();
    s.chat.folder = c["folder"].clone();
    s.chat.turns = list(&c["turns"]).to_vec();
    s.page = Page::Chat;
    s.cache.insert("git".into(), a["/a/v1/folders/demo/git"].clone());
    match scene {
        "recent" => (),
        "server" => s.menu = true,
        "clean" => s.panel = Panel::Changes,
        "tree" | "back" | "text" | "svg" | "svg-source" => {
            s.panel = Panel::Files;
            s.cache.insert("tree".into(), a["/a/v1/folders/demo/tree"].clone());
            if matches!(scene, "tree" | "back") {
                return;
            }
            let (path, suffix) = if scene == "text" { ("notes.txt", "") } else { ("colors.svg", "&bytes=true") };
            s.fields.insert("view-path", path.into());
            s.cache.insert("viewer".into(), a[format!("/a/v1/folders/demo/file?path={path}{suffix}")].clone());
            if scene == "svg-source" {
                s.cache.insert("view-source".into(), json!(true));
            }
        }
        "greeting" | "stream" | "reply" | "long" => {
            s.panel = Panel::Salty;
            s.focus = Some("salty");
            s.cache.insert("salty-suggestions".into(), a["/a/v1/salty/suggest"]["suggestions"].clone());
            if scene == "greeting" {
                return;
            }
            s.salty.id = "salty".into();
            s.salty.turns = list(&f[if scene == "long" { "long" } else { "exchange" }]).to_vec();
            s.salty.streaming = scene == "stream";
        }
        _ => panic!("Undefined scene {scene}"),
    }
}

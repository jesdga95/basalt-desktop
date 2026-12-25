use basalt_desktop::state::{Page, Panel, ServerTab, State, list, text};
use serde_json::{Value, json};

pub fn fixture(dir: &std::path::Path) -> Value {
    serde_json::from_slice(&std::fs::read(dir.join("fixture.json")).unwrap()).unwrap()
}

pub fn measurement(dir: &std::path::Path, width: impl std::fmt::Display, scene: &str) -> Value {
    let path = dir.join(format!("{width}-{scene}-electron.json"));
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_slice(&bytes).unwrap()
}

#[cfg(test)]
pub fn replay() -> (std::path::PathBuf, Vec<(u32, u32)>, Value) {
    let dir = std::path::PathBuf::from(std::env::var_os("PARITY_DIR").unwrap());
    let sizes = serde_json::from_str(&std::env::var("PARITY_SIZES").unwrap()).unwrap();
    let fixture = fixture(&dir);
    (dir, sizes, fixture)
}

pub fn warm_salty(s: &mut State, f: &Value) {
    s.salty = Default::default();
    s.greeting = Default::default();
    s.receive(json!({"event":"stream:message","data":{"type":"state","data":f["frame"]}}));
    let request = s.outbox.last().expect("The model should prime Salty before opening");
    assert_eq!(request["args"][1], "/a/v1/salty/suggest");
    s.receive(json!({"id":request["id"],"reply":{"ok":true,"value":f["answers"]["/a/v1/salty/suggest"]}}));
}

fn server_page(s: &mut State, f: &Value, scene: &str) {
    let key = if matches!(scene, "models-filter" | "models-empty") { "models-catalog" } else { scene };
    let page = &f["pages"][key];
    let a = &page["answers"];
    assert!(a.is_object(), "No fixture for {key}");
    s.page = if scene.starts_with("models-") { Page::Models } else { Page::Engine };
    s.panel = Panel::Closed;
    s.server = a["/m/v1/server"].clone();
    s.frame = page["frame"].clone();
    s.engine = a["/m/v1/engine"].clone();
    s.hardware = a["/m/v1/hardware"].clone();
    s.models = a["/m/v1/models"].clone();
    s.setup.choices = a["/m/v1/recommend"].clone();
    s.config = a["/m/v1/config"].clone();
    s.logs = list(&page["logs"]).iter().cloned().collect();
    for route in ["/m/v1/speeds", "/m/v1/engine/doctor", "/m/v1/engine/releases"] {
        s.cache.insert(route.into(), a[route].clone());
    }
    s.plans.answers = serde_json::from_value(page["fits"].clone()).unwrap();
    s.transfers.active.clear();
    if let Some(id) = page["transfer"]["id"].as_str() {
        s.transfers.active.insert(id.into(), page["transfer"].clone());
    }
    if matches!(scene, "models-storage" | "engine-config") {
        s.cache.extend(a.as_object().unwrap().clone());
    }
    if scene.starts_with("settings-") {
        s.page = Page::Settings;
        s.cache.extend(a.as_object().unwrap().clone());
        s.fields.insert("settings-draft", text(&s.config["text"]).into());
    }
    s.server_tab = match scene {
        "engine-versions" | "engine-download" => ServerTab::Versions,
        "engine-hardware" => ServerTab::Hardware,
        "engine-requests" => ServerTab::Requests,
        "engine-log" => ServerTab::Log,
        "models-storage" => ServerTab::Storage,
        "settings-api" => ServerTab::Api,
        "settings-support" => ServerTab::About,
        "settings-cache" | "engine-config" => {
            s.page = Page::Engine;
            s.discard_settings_draft();
            ServerTab::Config
        }
        _ => s.tab(),
    };
    if let Some(op) = scene.strip_prefix("engine-confirm-") {
        s.ask_engine(op)
    }
    if scene == "engine-doctor" {
        s.modal = Some("engine-checks".into())
    }
    if let Some(samples) = page["samples"].as_array() {
        for (i, f) in samples.iter().enumerate() {
            s.history.record(f, 1700000000 + i as i64);
        }
    }
    let search = match scene {
        "models-filter" => "gemma",
        "models-empty" => "gemmazzz",
        _ => "",
    };
    s.fields.insert("search", search.into());
    if !search.is_empty() {
        s.focus = Some("search");
    }
}

pub fn load(s: &mut State, f: &Value, scene: &str) {
    let a = &f["answers"];
    s.machine = f["machine"].clone();
    s.machines = f["machines"].clone();
    for (id, peek) in f["peeks"].as_object().unwrap() {
        s.cache.insert(format!("peek-{id}"), peek.clone());
    }
    s.connected = true;
    s.server = a["/m/v1/server"].clone();
    s.frame = f["frame"].clone();
    s.engine = a["/m/v1/engine"].clone();
    s.config = a["/m/v1/config"].clone();
    s.set_chats(a["/a/v1/chats"]["chats"].clone());
    s.set_folders(a["/a/v1/folders"]["folders"].clone());
    let c = &a["/a/v1/chats/demo"];
    s.chat.title = text(&c["title"]).into();
    s.chat.id = "demo".into();
    s.chat.folder = c["folder"].clone();
    s.chat.turns = list(&c["turns"]).to_vec();
    s.page = Page::Chat;
    s.cache.insert("git".into(), a["/a/v1/folders/demo/git"].clone());
    if scene.starts_with("model-dialog-") || scene.starts_with("fit-dialog-") {
        server_page(s, f, scene);
        s.page = Page::Models;
        let id = "Qwen4-35B-A3B";
        if scene.starts_with("fit-dialog-") {
            s.show_fit(id);
        } else {
            s.open_model(id);
            if !scene.ends_with("-loading") {
                let reply = s.plans.answers[id].clone();
                s.receive(json!({"id":s.outbox.last().unwrap()["id"],"reply":{"ok":true,"value":reply}}));
            }
            if scene.ends_with("-menu") {
                s.cache.insert("field-menu".into(), json!("kv"));
            }
        }
        return;
    }
    if scene.starts_with("agent-dialog") {
        s.frame = f["pages"][scene]["frame"].clone();
        s.cache.insert("/a/v1/settings".into(), a["/a/v1/settings"].clone());
        s.modal = Some("agent-settings".into());
        if scene.ends_with("-menu") {
            s.cache.insert("field-menu".into(), json!("command_timeout_s"));
        }
        return;
    }
    if scene == "revoke-device" {
        use basalt_desktop::preferences::Removal;
        s.page = Page::Settings;
        s.server_tab = ServerTab::Connections;
        let device = json!({"id":"sample","name":"MacBook-Pro.local"});
        s.cache.insert("/m/v1/devices".into(), json!([device]));
        s.ask_removal(Removal::Device(device));
        return;
    }
    if scene == "switch-dialog" {
        server_page(s, f, "engine-versions");
        s.switch_version("v0.7.1");
        return;
    }
    if scene == "engine-download" {
        server_page(s, f, scene);
        s.receive(json!({"event":"stream:message","data":f["pages"][scene]["transfer"]}));
        return;
    }
    if scene.starts_with("bench-") {
        server_page(s, f, "models-catalog");
        s.modal = Some(scene.to_owned());
        s.bench.result = f["benchmark"].clone();
        s.bench.result["steps"] = json!([
            {"id":"conv","label":"Conversation"},{"id":"struct","label":"Structured JSON"},
            {"id":"prose","label":"Prose"},{"id":"prefill","label":"Prefill (16K)"}
        ]);
        if scene == "bench-running" {
            s.bench.result["rows"]["prose"] = Value::Null;
            s.bench.result["rows"]["prefill"] = Value::Null;
        }
        return;
    }
    if (scene.starts_with("engine-") || scene.starts_with("models-") || scene.starts_with("settings-"))
        && !scene.ends_with("-active")
    {
        return server_page(s, f, scene);
    }
    match scene {
        "recent" | "chat-title" | "hover-new" | "hover-hide" | "hover-models" | "hover-engine" | "hover-chat"
        | "hover-dots" | "hover-settings" | "hover-machine" => (),
        "compact-sidebar" => s.panel = Panel::Salty,
        "answer-now" => {
            s.chat.streaming = true;
            s.chat.turns = vec![
                json!({"role":"user","content":"Can this model use both GPUs?"}),
                json!({"role":"assistant","content":"<think>Checking","usage":{"prompt":6202,"completion":20}}),
            ];
            s.cache.insert("/a/v1/hello".into(), json!({"compact_at":0.7}));
            s.frame["engine"]["max_context"] = json!(1_048_576);
        }
        "chat-end" | "chat-end-files" => {
            s.panel = if scene == "chat-end-files" { Panel::Files } else { Panel::Closed };
            s.chat.turns = long_chat();
        }
        "dual-submit" => {
            s.panel = Panel::Salty;
            s.fields.insert("message", "Explain this change".into());
            s.fields.insert("salty", "Check the engine".into());
        }
        "models-active" | "hover-current" => s.page = Page::Models,
        "engine-active" => s.page = Page::Engine,
        "hidden-sidebar" | "hover-expand" => s.side_off = true,
        "chat-menu" | "hover-rename" | "hover-delete" | "rename-chat" | "empty-name" | "delete-chat" => {
            s.open_chat_menu("demo");
            if matches!(scene, "rename-chat" | "empty-name" | "delete-chat") {
                s.chat_action(scene == "delete-chat");
                if scene == "empty-name" {
                    s.fields.insert("rename", " ".into());
                }
            }
        }
        "no-folder" | "selected-folder" | "compose" | "compose-lines" | "permissions" | "automatic" | "thinking" => {
            s.chat = Default::default();
            s.cache.remove("git");
            s.panel = Panel::Closed;
            if matches!(scene, "selected-folder" | "compose-lines") {
                s.chat.folder = c["folder"].clone();
                s.focus = Some("message");
            }
            if scene == "compose-lines" {
                s.fields.insert("message", "one\ntwo\nthree\nfour".into());
            }
            if scene == "automatic" {
                s.fields.insert("mode", "auto".into());
            }
            if matches!(scene, "permissions" | "automatic") {
                s.modal = Some("mode".into());
            }
            if scene == "thinking" {
                s.modal = Some("think".into());
            }
        }
        "files-no-folder" | "git-no-folder" | "empty-tree" | "no-repository" => {
            s.panel = if matches!(scene, "empty-tree" | "files-no-folder") { Panel::Files } else { Panel::Changes };
            s.cache.remove("git");
            if scene.ends_with("no-folder") {
                s.chat = Default::default();
            } else {
                s.cache.insert("tree".into(), json!({"entries":[]}));
                s.cache.insert("git-error".into(), json!("not a git repository"));
            }
        }
        "server" | "hover-server" | "hover-add" => {
            s.menu = true;
            s.cache.insert("git".into(), f["dirty"].clone());
        }
        "clean" | "branches" | "actions" | "history" | "revision" | "dirty" | "collapsed" => {
            s.panel = Panel::Changes;
            match scene {
                "branches" => {
                    s.branches();
                    s.cache.insert("branches".into(), a["/a/v1/folders/demo/git/branches"].clone());
                }
                "actions" => s.git_menu(),
                "history" | "revision" => {
                    s.project.changes.history = true;
                    let history = &a["/a/v1/folders/demo/git/commits"];
                    s.cache.insert("history".into(), history.clone());
                    if scene == "revision" {
                        let hash = text(&history["commits"][0]["hash"]);
                        s.revision(hash);
                        s.cache.insert("revision".into(), a[format!("/a/v1/folders/demo/git/commits/{hash}")].clone());
                    }
                }
                "dirty" | "collapsed" => {
                    s.cache.insert("git".into(), f["dirty"].clone());
                    let message = text(&a["/a/v1/folders/demo/git/message"]["message"]).to_owned();
                    s.project.changes.drafted = message.clone();
                    s.fields.insert("commit", message);
                    if scene == "dirty" {
                        s.toggle_diff("staged", "notes.txt");
                        s.cache.insert("diff/staged/notes.txt".into(), a["/a/v1/folders/demo/git/diff"].clone());
                    }
                }
                _ => (),
            }
        }
        "tree" | "back" | "expanded" | "modified" | "text" | "svg" | "svg-source" | "zoom" | "large" | "missing"
        | "html" | "html-source" | "raster" => {
            s.panel = Panel::Files;
            s.cache.insert("tree".into(), a["/a/v1/folders/demo/tree"].clone());
            let path = match scene {
                "tree" | "back" => return,
                "expanded" => {
                    s.toggle_dir("src".into());
                    s.cache.insert("tree/src".into(), a["/a/v1/folders/demo/tree?path=src&depth=1"].clone());
                    return;
                }
                "modified" => {
                    s.cache.insert("git".into(), f["dirty"].clone());
                    return;
                }
                "text" => "notes.txt",
                "raster" => "sample.png",
                "large" => "large.png",
                "missing" => "missing.txt",
                "html" | "html-source" => "demo.html",
                _ => "colors.svg",
            };
            s.open_file(path.into());
            let call = s.outbox.last().unwrap();
            let answer = &a[text(&call["args"][1])];
            assert!(!answer.is_null() || scene == "missing");
            s.receive(json!({"id":call["id"],"reply":{"ok":scene!="missing","value":answer,"error":"This file is unavailable."}}));
            if scene.ends_with("-source") {
                s.cache.insert("view-source".into(), json!(true));
            }
            if scene == "zoom" {
                s.modal = Some("file-zoom".into())
            }
        }
        "review-config" | "invalid-config" | "long-config" => {
            load(s, f, "config-entry");
            s.review(&basalt_desktop::entry::Suggestion::Entry(json!({"alias":"demo","context":8192})));
            let id = &s.outbox.last().unwrap()["id"];
            let mut diff = String::from(
                "--- current\n+++ new\n@@ -1,6 +1,7 @@\n     {\n       \"alias\": \"demo\",\n-      \"model\": \"/models/demo.basalt\"\n+      \"model\": \"/models/demo.basalt\",\n+      \"context\": 8192\n     }\n   ]\n }\n",
            );
            if scene == "long-config" {
                diff.push_str(&"@@ -10,2 +11,2 @@\n-      \"context\": 2048\n+      \"context\": 8192\n".repeat(20));
            }
            let problems = if scene == "invalid-config" {
                json!([{"at":"models[0].context","message":"Value exceeds the model limit."}])
            } else {
                json!([])
            };
            s.receive(json!({"id":id,"reply":{"ok":true,"value":{"diff":diff,"valid":scene!="invalid-config","problems":problems}}}));
        }
        "activity" | "folded" | "thought" | "tool-result" => {
            s.panel = Panel::Salty;
            s.focus = Some("salty");
            s.salty.id = "salty".into();
            s.salty.turns = list(&f["activity"]).to_vec();
            for at in [1, 5] {
                s.cache.insert(format!("thought/true/salty/{at}"), json!(0.4));
            }
            let key = "work/true/salty/1";
            if scene != "folded" {
                s.cache.insert(key.into(), json!(true));
            }
            if scene == "thought" {
                s.cache.insert(format!("{key}/0"), json!(true));
            }
            if scene == "tool-result" {
                s.cache.insert(format!("{key}/1"), json!(true));
            }
        }
        "greeting" | "stream" | "reply" | "long" | "config-entry" | "hover-config-entry" | "config-editor" => {
            warm_salty(s, f);
            s.panel = Panel::Salty;
            s.greet_salty();
            if scene == "greeting" {
                return;
            }
            s.salty.id = "salty".into();
            let turns = match scene {
                "long" => "long",
                "config-entry" | "hover-config-entry" => "entryReply",
                "config-editor" => "wholeReply",
                _ => "exchange",
            };
            s.salty.turns = list(&f[turns]).to_vec();
            s.salty.streaming = scene == "stream";
        }
        _ => panic!("Undefined scene {scene}"),
    }
}

pub fn long_chat() -> Vec<Value> {
    let mut turns = Vec::new();
    for n in 0..6 {
        turns.push(json!({"role":"user","content":format!("Check the illustration, pass {n}.")}));
        turns.push(json!({"role":"assistant","reasoning":"Checking the illustration.","content":
        "The pelican is gripping the handlebars. You can see it in `pelican-bicycle.svg` in the Files panel.\n\nWhat changed?\n\n- Extended the wing so the tip travels all the way to the grip and rests over the handlebar instead of stopping short of it.\n- Redrew the grip end on top of the wing with a small highlight to make the point of contact clear.\n- Added a contact shadow where the feathers wrap around the grip to give the wing depth.\n- Extended the warm rim light along the wing all the way to the handlebars.\n\nThe rest of the picture is unchanged, including the sunset, feather texture and asphalt. This is the final line."}));
    }
    turns
}

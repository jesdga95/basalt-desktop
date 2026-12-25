use super::*;

#[test]
fn source_addresses() {
    let ip = |s: &str| s.parse::<IpAddr>().unwrap();
    assert!(source_allowed(ip("127.0.0.1"), false));
    assert!(source_allowed(ip("::1"), false));
    assert!(!source_allowed(ip("192.168.1.5"), false));
    for a in [
        "192.168.1.5",
        "10.0.0.2",
        "172.16.4.4",
        "169.254.1.1",
        "100.100.1.1",
        "fd00::1",
        "fe80::1",
        "::ffff:192.168.1.5",
    ] {
        assert!(source_allowed(ip(a), true), "{a}");
    }
    for a in ["8.8.8.8", "100.200.1.1", "2001:db8::1", "::ffff:8.8.8.8"] {
        assert!(!source_allowed(ip(a), true), "{a}");
    }
}

/// A Manager's state in `dir` with one paired device, and that device's token.
pub(crate) fn app_for_test(dir: &std::path::Path) -> (Arc<App>, String) {
    basalt_common::fetch::install_tls_provider();
    let paths = Paths::new(dir.to_path_buf());
    let devices = Devices::load(&paths, "owner-secret".into()).unwrap();
    let (device, _) = devices.add("laptop").unwrap();
    let hub = Arc::new(Hub::default());
    let app = Arc::new(App {
        paths: paths.clone(),
        fingerprint: String::new(),
        settings: RwLock::new(Settings::default()),
        devices,
        pairing: Pairing::default(),
        hub: hub.clone(),
        sup: Supervisor::new(0, hub),
        downloads: Arc::new(Downloads::new(paths.downloaded())),
        http: basalt_common::fetch::client(),
        maintenance: Default::default(),
        switching: Default::default(),
        releases: Default::default(),
        setup: Default::default(),
        speeds: Default::default(),
        speeds_gate: Default::default(),
        hardware: Default::default(),
        removal: Default::default(),
    });
    (app, device)
}

/// A Manager on a loopback port with one paired device; returns its URL, the owner token and the device token.
pub(crate) async fn serve_for_test(dir: &std::path::Path) -> (String, String, String) {
    let (app, device) = app_for_test(dir);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let router = router(app).into_make_service_with_connect_info::<SocketAddr>();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    (url, "owner-secret".into(), device)
}

#[tokio::test]
async fn picking_a_folder_preserves_existing_files() {
    let dir = tempfile::tempdir().unwrap();
    let (url, owner, _) = serve_for_test(dir.path()).await;
    let file = dir.path().join(".basalt-write-check");
    std::fs::write(&file, "keep").unwrap();
    let r = basalt_common::fetch::client()
        .patch(format!("{url}/m/v1/settings"))
        .bearer_auth(owner)
        .json(&json!({"model_dir": dir.path()}))
        .send()
        .await
        .unwrap();
    assert!(r.status().is_success());
    assert_eq!(std::fs::read(file).unwrap(), b"keep");
}

#[test]
fn a_config_names_a_model_only_with_a_model_file() {
    assert!(!has_model(""));
    assert!(!has_model("{\"version\": 2, \"models\": []}"));
    assert!(!has_model("{\"models\": [{\"alias\": \"a\"}]}"));
    assert!(has_model("// c\n{\"models\": [{\"alias\": \"a\", \"model\": \"/m/a.basalt\"}]}"));
}

#[tokio::test]
async fn editing_an_active_version_copy_leaves_the_shared_config_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::new(dir.path().to_owned());
    let tag = "v9.0.1";
    let bin = source::engine_binary(&paths.engines().join(tag));
    std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
    std::fs::write(&bin, b"test").unwrap();
    install::activate(&paths, tag).unwrap();
    std::fs::write(paths.config(), "{}").unwrap();
    let copy = paths.version_config(tag);
    std::fs::write(&copy, r#"{"version":1}"#).unwrap();
    let (url, owner, _) = serve_for_test(dir.path()).await;
    let http = basalt_common::fetch::client();
    let url = format!("{url}/m/v1/config");
    let current: Value = http.get(&url).bearer_auth(&owner).send().await.unwrap().json().await.unwrap();
    assert_eq!(current["path"], json!(copy));
    let text = r#"{"version":2,"models":[]}"#;
    let r = http.put(url).bearer_auth(owner).json(&json!({"text":text})).send().await.unwrap();
    assert!(r.status().is_success());
    assert_eq!(std::fs::read_to_string(copy).unwrap().trim(), text);
    assert_eq!(std::fs::read_to_string(paths.config()).unwrap(), "{}");
}

#[tokio::test]
async fn a_config_write_based_on_a_file_that_has_since_changed_is_refused_and_the_change_stays() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::new(dir.path().to_owned());
    let first = "{\"version\":2,\"models\":[]}\n";
    std::fs::write(paths.config(), first).unwrap();
    let (url, owner, _) = serve_for_test(dir.path()).await;
    let http = basalt_common::fetch::client();
    let get = || async {
        let r = http.get(format!("{url}/m/v1/config")).bearer_auth(&owner).send().await.unwrap();
        r.json::<Value>().await.unwrap()
    };
    let put = |text: &str, revision: Option<&str>| {
        let mut body = json!({"text": text});
        if let Some(r) = revision {
            body["revision"] = json!(r);
        }
        http.put(format!("{url}/m/v1/config")).bearer_auth(&owner).json(&body).send()
    };
    let read = get().await;
    let stale = read["revision"].as_str().expect("a read names the file's revision").to_owned();
    // a hand edit that changes bytes only: the same JSON, one more space
    let by_hand = "{\"version\":2,\"models\":[]} \n";
    std::fs::write(paths.config(), by_hand).unwrap();
    let again = get().await;
    assert_ne!(again["revision"], read["revision"], "the revision is of the exact bytes");
    let r = put("{\"version\":2,\"models\":[],\"server\":{}}\n", Some(&stale)).await.unwrap();
    assert_eq!(r.status(), StatusCode::CONFLICT);
    assert_eq!(r.json::<Value>().await.unwrap()["error"], basalt_common::CONFIG_CHANGED);
    assert_eq!(std::fs::read_to_string(paths.config()).unwrap(), by_hand, "a refused write leaves the file alone");
    // based on what is there now
    let text = "{\"version\":2,\"models\":[],\"server\":{}}\n";
    let r = put(text, again["revision"].as_str()).await.unwrap();
    assert!(r.status().is_success());
    let wrote: Value = r.json().await.unwrap();
    assert_eq!(std::fs::read_to_string(paths.config()).unwrap(), text);
    assert_eq!(wrote["revision"], get().await["revision"], "a write answers with the new revision");
    // a check reads the same file the diff is against
    let check = http.post(format!("{url}/m/v1/config/check")).bearer_auth(&owner).json(&json!({"text": first}));
    assert_eq!(check.send().await.unwrap().json::<Value>().await.unwrap()["revision"], wrote["revision"]);
    // a caller that names no revision (an older Desktop) is written as before
    assert!(put(first, None).await.unwrap().status().is_success());
}

#[tokio::test]
async fn a_rollback_based_on_a_file_that_has_since_changed_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::new(dir.path().to_owned());
    std::fs::write(paths.config(), "{\"models\":[]}\n").unwrap();
    let (url, owner, _) = serve_for_test(dir.path()).await;
    let http = basalt_common::fetch::client();
    let call = |method: &str, route: &str, body: Value| {
        let url = format!("{url}/m/v1/config{route}");
        let r = if method == "PUT" { http.put(url) } else { http.post(url) };
        r.bearer_auth(&owner).json(&body).send()
    };
    let read: Value =
        http.get(format!("{url}/m/v1/config")).bearer_auth(&owner).send().await.unwrap().json().await.unwrap();
    let revision = read["revision"].clone();
    // one saved version to go back to
    call("PUT", "", json!({"text":"{\"models\":[],\"version\":2}\n","revision":revision})).await.unwrap();
    let history: Value =
        http.get(format!("{url}/m/v1/config/history")).bearer_auth(&owner).send().await.unwrap().json().await.unwrap();
    let id = history[0]["id"].clone();
    let at: Value =
        http.get(format!("{url}/m/v1/config")).bearer_auth(&owner).send().await.unwrap().json().await.unwrap();
    let viewed: Value = http
        .get(format!("{url}/m/v1/config/history/{}", id.as_str().unwrap()))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(viewed["revision"], at["revision"], "a viewed version names the revision its diff is against");
    std::fs::write(paths.config(), "{\"models\":[],\"by\":\"hand\"}\n").unwrap();
    let r = call("POST", "/rollback", json!({"id": id, "revision": at["revision"]})).await.unwrap();
    assert_eq!(r.status(), StatusCode::CONFLICT);
    assert_eq!(std::fs::read_to_string(paths.config()).unwrap(), "{\"models\":[],\"by\":\"hand\"}\n");
}

#[tokio::test]
async fn starting_with_no_model_in_the_config_says_a_model_is_needed() {
    let dir = tempfile::tempdir().unwrap();
    let (url, owner, _) = serve_for_test(dir.path()).await;
    let paths = Paths::new(dir.path().to_path_buf());
    let eng = paths.engines().join("v0.7.4");
    let bin = crate::engine::source::engine_binary(&eng);
    std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
    std::fs::write(&bin, "x").unwrap();
    crate::engine::install::activate(&paths, "v0.7.4").unwrap();
    let c = basalt_common::fetch::client();
    // no config file, then a config with no model
    for text in [None, Some("{\"version\": 2, \"models\": []}\n")] {
        if let Some(t) = text {
            std::fs::write(paths.config(), t).unwrap();
        }
        let r = c.post(format!("{url}/m/v1/server/start")).bearer_auth(&owner).send().await.unwrap();
        assert!(r.status().is_client_error());
        let v: Value = r.json().await.unwrap();
        assert_eq!(v["error"], NO_MODEL);
    }
}

#[tokio::test]
async fn a_refused_start_writes_its_reason_to_the_log() {
    let dir = tempfile::tempdir().unwrap();
    let (url, owner, _) = serve_for_test(dir.path()).await;
    let paths = Paths::new(dir.path().to_path_buf());
    let eng = paths.engines().join("v0.7.4");
    let bin = crate::engine::source::engine_binary(&eng);
    std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
    std::fs::write(&bin, "x").unwrap();
    crate::engine::install::activate(&paths, "v0.7.4").unwrap();
    std::fs::write(paths.config(), "{\"version\": 2, \"models\": []}\n").unwrap();
    let c = basalt_common::fetch::client();
    let r = c.post(format!("{url}/m/v1/server/start")).bearer_auth(&owner).send().await.unwrap();
    assert!(r.status().is_client_error());
    let logs: Value = c.get(format!("{url}/m/v1/logs")).bearer_auth(&owner).send().await.unwrap().json().await.unwrap();
    let said = logs.to_string();
    assert!(said.contains("the engine did not start") && said.contains(NO_MODEL), "the log says nothing: {said}");
}

#[tokio::test]
async fn the_engines_docs_are_listed_and_served_as_plain_pages() {
    let dir = tempfile::tempdir().unwrap();
    let (url, owner, _) = serve_for_test(dir.path()).await;
    let c = basalt_common::fetch::client();
    let get = |path: &str| c.get(format!("{url}/m/v1/engine/docs{path}")).bearer_auth(&owner).send();
    // no engine installed
    assert_eq!(get("").await.unwrap().status(), 404);
    // an installed engine with a docs folder, and a file outside it
    let paths = Paths::new(dir.path().to_path_buf());
    let eng = paths.engines().join("v0.7.4-dev");
    let bin = crate::engine::source::engine_binary(&eng);
    std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
    std::fs::write(&bin, "x").unwrap();
    crate::engine::install::activate(&paths, "v0.7.4-dev").unwrap();
    std::fs::create_dir_all(eng.join("docs/configuration")).unwrap();
    std::fs::write(eng.join("docs/configuration/kv.md"), "# KV\n\nint8\n").unwrap();
    std::fs::write(eng.join("docs/schema.json"), "{}").unwrap();
    std::fs::write(eng.join("secret.md"), "no").unwrap();

    let list: Value = get("").await.unwrap().json().await.unwrap();
    assert_eq!(list["tag"], "v0.7.4-dev");
    assert_eq!(list["pages"], json!([{"path": "configuration/kv.md", "size": 11}]));
    let stamp = list["stamp"].clone();
    let page: Value = get("/configuration/kv.md").await.unwrap().json().await.unwrap();
    assert_eq!(page, json!({"path": "configuration/kv.md", "content": "# KV\n\nint8\n"}));
    for no in ["/..%2Fsecret.md", "/%2e%2e/secret.md", "/schema.json", "/missing.md", "/community/x.md"] {
        assert!(get(no).await.unwrap().status().is_client_error(), "{no}");
    }
    // an edited page changes the stamp
    std::fs::write(eng.join("docs/configuration/kv.md"), "# KV\n\nint8, fp8\n").unwrap();
    let again: Value = get("").await.unwrap().json().await.unwrap();
    assert_ne!(again["stamp"], stamp);
    // a page over the cap fails the listing instead of being cut
    std::fs::write(eng.join("docs/big.md"), vec![b'x'; basalt_common::docs::MAX_FILE as usize + 1]).unwrap();
    assert_eq!(get("").await.unwrap().status(), 500);
    assert!(get("/big.md").await.unwrap().status().is_client_error());
    // docs need the same token as every other read
    let r = c.get(format!("{url}/m/v1/engine/docs")).send().await.unwrap();
    assert_eq!(r.status(), 401);
}

#[tokio::test]
async fn a_paired_device_reads_and_replaces_the_api_key() {
    let dir = tempfile::tempdir().unwrap();
    let (url, owner, device) = serve_for_test(dir.path()).await;
    let c = basalt_common::fetch::client();
    let get = |token: &str| c.get(format!("{url}/m/v1/share")).bearer_auth(token.to_string()).send();

    let from_owner: Value = get(&owner).await.unwrap().json().await.unwrap();
    let from_device: Value = get(&device).await.unwrap().json().await.unwrap();
    let key = from_device["key"].as_str().unwrap().to_string();
    assert!(!key.is_empty());
    assert_eq!(from_owner["key"], from_device["key"]);

    let r = c.post(format!("{url}/m/v1/share/key")).bearer_auth(&device).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let new: Value = r.json().await.unwrap();
    assert_ne!(new["key"].as_str().unwrap(), key);
    let again: Value = get(&device).await.unwrap().json().await.unwrap();
    assert_eq!(again["key"], new["key"]);

    assert_eq!(get("not-a-token").await.unwrap().status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn pairing_directly_stays_owner_only() {
    let dir = tempfile::tempdir().unwrap();
    let (url, owner, device) = serve_for_test(dir.path()).await;
    let c = basalt_common::fetch::client();
    let direct = |token: &str| {
        c.post(format!("{url}/m/v1/pair/direct")).bearer_auth(token.to_string()).json(&json!({"name": "x"})).send()
    };
    assert_eq!(direct(&device).await.unwrap().status(), StatusCode::UNAUTHORIZED);
    assert_eq!(direct(&owner).await.unwrap().status(), StatusCode::OK);
}

/// `POST /m/v1/models/fit` with a `file` plans that version of the model: the Flash-Next packs, whose names do not start
/// with the model's id, both on this server, each planned from its own file.
#[cfg(unix)]
#[tokio::test]
async fn a_fit_request_plans_the_version_it_names() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::new(dir.path().to_path_buf());
    let eng = paths.engines().join("v9.0.0");
    let bin = source::engine_binary(&eng);
    std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
    // a stand-in engine whose plan names the pack it was asked about
    std::fs::write(
        &bin,
        "#!/bin/sh\nfor a; do [ \"$prev\" = --model ] && m=\"$a\"; prev=\"$a\"; done\n\
         echo \"{\\\"error\\\":\\\"\\\",\\\"memory\\\":{\\\"verdict\\\":\\\"fits\\\",\\\"why\\\":\\\"\\\",\\\"pack\\\":\\\"$m\\\"}}\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    let catalog = json!({"models": [{"id": "Qwen3.8-Flash-Next", "pack": "https://huggingface.co/o/r",
        "packs": ["Qwen3.8-FN-UD-IQ1_S.basalt", "Qwen3.8-FN-Q8_0.basalt"]}]});
    std::fs::create_dir_all(eng.join("docs/models")).unwrap();
    std::fs::write(eng.join("docs/models/models.json"), catalog.to_string()).unwrap();
    install::activate(&paths, "v9.0.0").unwrap();
    let models = dir.path().join("packs");
    std::fs::create_dir_all(&models).unwrap();
    for f in ["Qwen3.8-FN-UD-IQ1_S.basalt", "Qwen3.8-FN-Q8_0.basalt"] {
        std::fs::write(models.join(f), b"x").unwrap();
    }
    let (url, owner, _) = serve_for_test(dir.path()).await;
    let http = basalt_common::fetch::client();
    let r = http.patch(format!("{url}/m/v1/settings")).bearer_auth(&owner).json(&json!({"model_dir": models}));
    assert!(r.send().await.unwrap().status().is_success());
    let listed: Value =
        http.get(format!("{url}/m/v1/models")).bearer_auth(&owner).send().await.unwrap().json().await.unwrap();
    let ids: Vec<&Value> = listed["local"].as_array().unwrap().iter().map(|p| &p["model"]).collect();
    assert_eq!(ids, [&json!("Qwen3.8-Flash-Next"), &json!("Qwen3.8-Flash-Next")], "both packs attach to the model");
    for file in ["Qwen3.8-FN-Q8_0.basalt", "Qwen3.8-FN-UD-IQ1_S.basalt"] {
        let body = json!({"model": "Qwen3.8-Flash-Next", "file": file, "entry": {}});
        let r = http.post(format!("{url}/m/v1/models/fit")).bearer_auth(&owner).json(&body).send().await.unwrap();
        assert!(r.status().is_success(), "{file}");
        let v: Value = r.json().await.unwrap();
        assert_eq!((v["file"].as_str(), v["from"].as_str()), (Some(file), Some("here")));
        assert!(v["memory"]["pack"].as_str().unwrap().ends_with(file), "{v}");
    }
}

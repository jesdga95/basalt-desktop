//! The shell: sidebar (new chat, chats by day, the current machine and its menu, Settings), the top bar
//! (title, Models, Engine, Machines, and the Files, Changes and Salty panel buttons), the page in between,
//! and the one right panel. State here is the service's answers applied as they arrive; pages live in `views/`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    actions, div, px, App, Context, Entity, Focusable, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window,
};
use serde_json::{json, Value};
use tokio::sync::mpsc::UnboundedSender;

use crate::editor::{Editor, EditorEvent};
use crate::machines::MachineStore;
use crate::model::{AgentEvent, ChatFolder, ChatSummary, FoundManager, Machine, MachineInfo};
use crate::service::{Cmd, Endpoint, Msg};
use crate::theme;
use crate::views;

actions!(basalt, [QuitApp, ToggleSidebar]);

pub fn register_keys(cx: &mut App) {
    cx.bind_keys([
        gpui::KeyBinding::new("ctrl-q", QuitApp, None),
        gpui::KeyBinding::new("cmd-q", QuitApp, None),
        gpui::KeyBinding::new("ctrl-b", ToggleSidebar, None),
        gpui::KeyBinding::new("cmd-b", ToggleSidebar, None),
    ]);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    First,
    Chat,
    Models,
    Engine,
    Machines,
    Settings,
}

impl Page {
    pub fn title(&self) -> &'static str {
        match self {
            Page::First => "Welcome",
            Page::Chat => "Chat",
            Page::Models => "Models",
            Page::Engine => "Engine",
            Page::Machines => "Machines",
            Page::Settings => "Settings",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Panel {
    Files,
    Changes,
    Salty,
}

#[derive(Debug, Clone)]
pub enum Pending {
    InitialChats,
    ChatSearch,
    OpenChat,
    CreateChat {
        salty: bool,
        send_after: Option<String>,
    },
    Send {
        salty: bool,
    },
    Folders,
    FolderTree,
    FolderFile,
    GitStatus,
    GitDiff(String),
    GitAction,
    GitMessage,
    GitBranches,
    GitCommits,
    GitCommitDiff(String),
    SaltySuggest,
    /// A Manager fetch whose JSON lands in `page_data[key]`.
    Manager(String),
    Fit(String),
    Bench(String),
    Rename,
    Hello,
    State,
    MachinePeek(String),
}

#[derive(Debug, Clone, Default)]
pub struct ChatState {
    pub id: Option<String>,
    pub title: String,
    pub folder: Option<ChatFolder>,
    pub turns: Vec<Value>,
    pub streaming: bool,
    /// "ask" or "auto": edits and commands wait, or run without asking.
    pub mode: String,
    /// The picked thinking level id for this chat ("" is the template's default).
    pub think: String,
    pub queued: Option<String>,
    /// Edit-and-resend drops this turn and everything after it first.
    pub edit_from: Option<usize>,
}

impl ChatState {
    pub fn new() -> Self {
        ChatState { mode: "ask".into(), ..Default::default() }
    }
}

pub struct BasaltApp {
    pub cmd: UnboundedSender<Cmd>,
    pub rx: Receiver<Msg>,
    pub store: MachineStore,
    pub machines: Vec<MachineInfo>,
    pub current: Option<Machine>,
    pub tunnels: HashMap<String, u16>,
    pub pending_tunnel: Option<String>,
    pub local_starting: bool,
    pub page: Page,
    pub panel: Option<Panel>,
    pub sidebar_off: bool,
    pub machine_menu_open: bool,

    pub agent_ready: bool,
    pub agent_error: Option<String>,
    pub chats: Vec<ChatSummary>,
    pub chat: ChatState,
    pub salty: ChatState,
    pub salty_suggestions: Vec<String>,
    pub folders: Vec<Value>,

    pub frame: Option<Value>,
    pub server_state: String,
    pub stream_status: String,
    pub peeks: HashMap<String, (String, String)>,
    pub discovered: Vec<FoundManager>,
    pub discovering: bool,
    pub local_gpu: Option<bool>,

    pub page_data: HashMap<String, Value>,
    pub attachments: Vec<Value>,
    pub fits: HashMap<String, Value>,
    pub fit_asked: std::collections::HashSet<String>,
    pub fit_open: Option<String>,
    pub bench: Option<crate::views::bench::BenchRun>,
    pub bench_last: Option<Value>,
    pub renaming: bool,
    pub preview: Option<(String, bool)>,
    pub fold_open: std::collections::HashSet<String>,
    pub busy: Vec<String>,
    pub toast: Option<(String, bool)>,
    pub confirm: Option<String>,

    pub user_data: PathBuf,
    next_tag: u64,
    pub pending: HashMap<u64, Pending>,

    pub composer: Entity<Editor>,
    pub salty_composer: Entity<Editor>,
    pub search: Entity<Editor>,
    pub config_editor: Entity<Editor>,
    pub ssh_target: Entity<Editor>,
    pub ssh_args: Entity<Editor>,
    pub lan_code: Entity<Editor>,
    pub pair_name: Entity<Editor>,
    pub repo_url: Entity<Editor>,
    pub model_file: Entity<Editor>,
    pub folder_path: Entity<Editor>,
    pub reason: Entity<Editor>,
    pub rename_editor: Entity<Editor>,
    pub last_level: String,
}

impl BasaltApp {
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        crate::editor::register_keys(cx);
        register_keys(cx);
        let (cmd, rx) = crate::service::start();
        let user_data = crate::paths::user_data_dir();
        let store = MachineStore::keyring(&user_data);
        let machines = store.list();

        let mut app = BasaltApp {
            cmd,
            rx,
            store,
            machines,
            current: None,
            tunnels: HashMap::new(),
            pending_tunnel: None,
            local_starting: false,
            page: Page::Chat,
            panel: None,
            sidebar_off: false,
            machine_menu_open: false,
            agent_ready: false,
            agent_error: None,
            chats: Vec::new(),
            chat: ChatState::new(),
            salty: ChatState::new(),
            salty_suggestions: Vec::new(),
            folders: Vec::new(),
            frame: None,
            server_state: "stopped".into(),
            stream_status: "closed".into(),
            peeks: HashMap::new(),
            discovered: Vec::new(),
            discovering: false,
            local_gpu: None,
            page_data: HashMap::new(),
            attachments: Vec::new(),
            fits: HashMap::new(),
            fit_asked: std::collections::HashSet::new(),
            fit_open: None,
            bench: None,
            bench_last: None,
            renaming: false,
            preview: None,
            fold_open: std::collections::HashSet::new(),
            busy: Vec::new(),
            toast: None,
            confirm: None,
            user_data: user_data.clone(),
            next_tag: 1,
            pending: HashMap::new(),
            composer: cx.new(|cx| Editor::new(cx, "Message").enter_submits(true)),
            salty_composer: cx.new(|cx| Editor::new(cx, "Ask Salty").enter_submits(true)),
            search: cx.new(|cx| Editor::new(cx, "Search chats").single_line(true)),
            config_editor: cx.new(|cx| Editor::new(cx, "basalt_config.json")),
            ssh_target: cx.new(|cx| Editor::new(cx, "user@host or an ~/.ssh/config host").single_line(true)),
            ssh_args: cx.new(|cx| Editor::new(cx, "-p 2222 (optional)").single_line(true)),
            lan_code: cx.new(|cx| Editor::new(cx, "Code from the box").single_line(true)),
            pair_name: cx.new(|cx| Editor::new(cx, crate::paths::hostname()).single_line(true)),
            repo_url: cx.new(|cx| Editor::new(cx, "repo (user/repo or owner/model.basalt)").single_line(true)),
            model_file: cx.new(|cx| Editor::new(cx, "pack .basalt file").single_line(true)),
            folder_path: cx.new(|cx| Editor::new(cx, "Folder path on this computer").single_line(true)),
            reason: cx.new(|cx| Editor::new(cx, "Reason (optional, goes to the model)")),
            rename_editor: cx.new(|cx| Editor::new(cx, "Chat name").single_line(true)),
            last_level: String::new(),
        };
        app.page = if app.machines.is_empty() { Page::First } else { Page::Chat };
        app.load_bench_last();

        // Editor events: the composers send on submit; search refreshes the chat list as it changes.
        let composer = app.composer.clone();
        cx.subscribe(&composer, |this, _e, ev, cx| {
            if matches!(ev, EditorEvent::Submit) {
                this.send_chat(false, cx);
            } else {
                cx.notify();
            }
        })
        .detach();
        let salty_composer = app.salty_composer.clone();
        cx.subscribe(&salty_composer, |this, _e, ev, cx| {
            if matches!(ev, EditorEvent::Submit) {
                this.send_chat(true, cx);
            } else {
                cx.notify();
            }
        })
        .detach();
        let rename_editor = app.rename_editor.clone();
        cx.subscribe(&rename_editor, |this, _e, ev, cx| {
            if matches!(ev, EditorEvent::Submit) {
                this.save_rename(cx);
            }
        })
        .detach();
        let search = app.search.clone();
        cx.subscribe(&search, |this, e, ev, cx| {
            if matches!(ev, EditorEvent::Changed) {
                let q = e.read(cx).content().to_string();
                this.refresh_chats(cx);
                let _ = q;
            }
        })
        .detach();

        // Poll the service channel and apply messages as they land.
        cx.spawn(async move |weak, cx| loop {
            cx.background_executor().timer(Duration::from_millis(30)).await;
            let alive = weak.update(cx, |this, cx| this.drain_msgs(cx)).is_ok();
            if !alive {
                break;
            }
        })
        .detach();

        // QuitApp and ToggleSidebar are handled on the root element in Render.

        // Focus the composer once the window exists.
        Focusable::focus_handle(app.composer.read(cx), cx).focus(_window);

        // Start the agent, resolve the current machine, and ask about a local GPU.
        match crate::paths::binary_path("agent") {
            Some(binary) => {
                let _ = app.cmd.send(Cmd::StartAgent {
                    binary,
                    user_data: app.user_data.clone(),
                    name: crate::paths::hostname(),
                });
            }
            None => {
                app.agent_error = Some(
                    "No bundled agent binary was found. Package the app (resources/bin) or set BASALT_AGENT_BIN to a build."
                        .into(),
                );
            }
        }
        let _ = app.cmd.send(Cmd::LocalGpu);
        if let Some(cur) = app.store.current() {
            app.select_machine(&cur.id, cx);
        }
        app
    }

    fn tag(&mut self, pending: Pending) -> u64 {
        let tag = self.next_tag;
        self.next_tag += 1;
        self.pending.insert(tag, pending);
        tag
    }

    pub fn agent_request(&mut self, pending: Pending, method: &str, path: &str, body: Option<Value>) -> u64 {
        let tag = self.tag(pending);
        let _ = self.cmd.send(Cmd::AgentRequest { tag, method: method.to_string(), path: path.to_string(), body });
        tag
    }

    pub fn manager_request(&mut self, pending: Pending, method: &str, path: &str, body: Option<Value>) -> u64 {
        let Some(endpoint) = self.endpoint() else {
            self.toast("Pair a machine first.".to_string(), false);
            return 0;
        };
        let tag = self.tag(pending);
        let _ = self.cmd.send(Cmd::ManagerRequest {
            tag,
            endpoint,
            method: method.to_string(),
            path: path.to_string(),
            body,
        });
        tag
    }

    /// The current machine's endpoint as the agent and the Manager client need it, tunnel port included.
    pub fn endpoint(&self) -> Option<Endpoint> {
        let m = self.current.as_ref()?;
        let mut ep = Endpoint::from(m);
        if let Some(port) = self.tunnels.get(&m.info.id) {
            ep.host = "127.0.0.1".into();
            ep.port = *port;
        }
        Some(ep)
    }

    pub fn toast(&mut self, message: impl Into<String>, ok: bool) {
        self.toast = Some((message.into(), ok));
    }

    pub fn busy(&mut self, label: &str) {
        if !self.busy.iter().any(|b| b == label) {
            self.busy.push(label.to_string());
        }
    }

    pub fn unbusy(&mut self, label: &str) {
        self.busy.retain(|b| b != label);
    }

    pub fn is_busy(&self, label: &str) -> bool {
        self.busy.iter().any(|b| b == label)
    }

    pub fn refresh_chats(&mut self, _cx: &mut Context<Self>) {
        let q = self.search.read(_cx).content().trim().to_string();
        let path = if q.is_empty() { "/a/v1/chats".to_string() } else { format!("/a/v1/chats?q={}", urlencoding(&q)) };
        let pending = if q.is_empty() { Pending::InitialChats } else { Pending::ChatSearch };
        self.agent_request(pending, "GET", &path, None);
    }

    /// Make `id` the current machine: select it, open its tunnel when SSH needs one, and start its stream.
    pub fn select_machine(&mut self, id: &str, cx: &mut Context<Self>) {
        let _ = self.store.select(id);
        match self.store.get(id) {
            Ok(machine) => {
                self.fits.clear();
                self.fit_asked.clear();
                self.fit_open = None;
                if let Some(run) = self.bench.take() {
                    if run.tag != 0 {
                        let _ = self.cmd.send(crate::service::Cmd::CancelManagerRequest { tag: run.tag });
                    }
                }
                self.current = Some(machine);
                self.frame = None;
                self.server_state = "stopped".into();
                self.activate_current(cx);
            }
            Err(e) => self.toast(e, false),
        }
        cx.notify();
    }

    fn activate_current(&mut self, cx: &mut Context<Self>) {
        let Some(machine) = self.current.clone() else { return };
        if machine.info.kind == crate::model::MachineKind::Local {
            // The local Manager may not be running (after an app restart): start it, then connect.
            if let Some(binary) = crate::paths::binary_path("manager") {
                self.local_starting = true;
                let _ = self.cmd.send(Cmd::EnsureLocal { binary });
                return;
            }
        }
        if machine.info.kind == crate::model::MachineKind::Ssh
            && !machine.info.lan
            && !self.tunnels.contains_key(&machine.info.id)
        {
            if let (Some(target), Some(args)) = (&machine.info.ssh_target, &machine.info.ssh_args) {
                self.pending_tunnel = Some(machine.info.id.clone());
                let _ = self.cmd.send(Cmd::OpenTunnel {
                    key: machine.info.id.clone(),
                    target: crate::ssh::SshTarget { target: target.clone(), args: args.clone() },
                    remote_port: machine.info.port,
                });
                return;
            }
        }
        self.start_stream_and_refresh(cx);
    }

    fn start_stream_and_refresh(&mut self, cx: &mut Context<Self>) {
        let Some(endpoint) = self.endpoint() else { return };
        let _ = self.cmd.send(Cmd::ManagerStream { endpoint: endpoint.clone() });
        let tag = self.tag(Pending::Hello);
        let _ = self.cmd.send(Cmd::Hello { tag, endpoint });
        self.refresh_page(cx);
    }

    /// Fetch what the current page draws from the Manager (and the agent folders for chat).
    pub fn refresh_page(&mut self, cx: &mut Context<Self>) {
        match self.page {
            Page::Models => {
                self.manager_request(Pending::Manager("models".into()), "GET", "/m/v1/models", None);
                self.manager_request(Pending::Manager("recommend".into()), "GET", "/m/v1/recommend", None);
            }
            Page::Engine => {
                self.manager_request(Pending::Manager("engine".into()), "GET", "/m/v1/engine", None);
                self.manager_request(Pending::Manager("releases".into()), "GET", "/m/v1/engine/releases", None);
                self.manager_request(Pending::Manager("server".into()), "GET", "/m/v1/server", None);
                self.manager_request(Pending::Manager("speeds".into()), "GET", "/m/v1/speeds", None);
                self.manager_request(Pending::Manager("doctor".into()), "GET", "/m/v1/engine/doctor", None);
                self.manager_request(Pending::Manager("logs".into()), "GET", "/m/v1/logs", None);
            }
            Page::Settings => {
                self.manager_request(Pending::Manager("machine".into()), "GET", "/m/v1/machine", None);
                self.manager_request(Pending::Manager("hardware".into()), "GET", "/m/v1/hardware", None);
                self.manager_request(Pending::Manager("settings".into()), "GET", "/m/v1/settings", None);
                self.manager_request(Pending::Manager("config".into()), "GET", "/m/v1/config", None);
                self.manager_request(Pending::Manager("storage".into()), "GET", "/m/v1/storage", None);
            }
            Page::Machines => {
                // peeks refresh in the background when the list draws
                let _ = cx;
            }
            Page::Chat | Page::First => {
                self.agent_request(Pending::Folders, "GET", "/a/v1/folders", None);
            }
        }
    }

    pub fn go(&mut self, page: Page, cx: &mut Context<Self>) {
        self.page = page;
        self.confirm = None;
        self.refresh_page(cx);
        cx.notify();
    }

    pub fn toggle_panel(&mut self, panel: Panel, cx: &mut Context<Self>) {
        self.panel = if self.panel == Some(panel) { None } else { Some(panel) };
        if self.panel == Some(Panel::Files) {
            self.refresh_folders(cx);
        }
        if self.panel == Some(Panel::Changes) {
            self.refresh_git(cx);
        }
        if self.panel == Some(Panel::Salty) && self.salty.id.is_some() {
            self.salty_suggest(cx);
        }
        cx.notify();
    }

    pub fn refresh_folders(&mut self, cx: &mut Context<Self>) {
        self.agent_request(Pending::Folders, "GET", "/a/v1/folders", None);
        let _ = cx;
    }

    pub fn refresh_git(&mut self, cx: &mut Context<Self>) {
        let Some(folder) = self.chat.folder.clone() else { return };
        self.agent_request(Pending::GitStatus, "GET", &format!("/a/v1/folders/{}/git", folder.id), None);
        self.agent_request(Pending::GitBranches, "GET", &format!("/a/v1/folders/{}/git/branches", folder.id), None);
        self.agent_request(
            Pending::GitCommits,
            "GET",
            &format!("/a/v1/folders/{}/git/commits?limit=20", folder.id),
            None,
        );
        let _ = cx;
    }

    pub fn salty_suggest(&mut self, _cx: &mut Context<Self>) {
        let Some(endpoint) = self
            .endpoint()
            .map(|e| json!({"host": e.host, "port": e.port, "fingerprint": e.fingerprint, "token": e.token}))
        else {
            return;
        };
        self.agent_request(Pending::SaltySuggest, "POST", "/a/v1/salty/suggest", Some(json!({"endpoint": endpoint})));
    }
}

impl BasaltApp {
    fn drain_msgs(&mut self, cx: &mut Context<Self>) {
        let mut changed = false;
        while let Ok(msg) = self.rx.try_recv() {
            self.apply(msg, cx);
            changed = true;
        }
        if changed {
            cx.notify();
        }
    }

    fn apply(&mut self, msg: Msg, cx: &mut Context<Self>) {
        match msg {
            Msg::AgentStarted => {
                self.agent_ready = true;
                self.agent_error = None;
                self.refresh_chats(cx);
                self.agent_request(Pending::Folders, "GET", "/a/v1/folders", None);
            }
            Msg::AgentFailed(e) => {
                self.agent_error = Some(e);
            }
            Msg::AgentEvent(ev) => self.apply_agent_event(ev, cx),
            Msg::AgentReply { tag, result } => {
                let pending = self.pending.remove(&tag);
                self.apply_agent_reply(pending, tag, result, cx);
            }
            Msg::ManagerReply { tag, result } => {
                let pending = self.pending.remove(&tag);
                match (pending, result) {
                    (Some(Pending::Fit(id)), Ok(v)) => {
                        self.fits.insert(id, v);
                    }
                    (Some(Pending::Fit(id)), Err(e)) => {
                        self.fits.insert(id, json!({"error": e}));
                    }
                    (Some(Pending::Bench(fixture)), result) => {
                        self.bench_reply(&fixture.clone(), result, cx);
                    }
                    (Some(Pending::Manager(key)), Ok(v)) => {
                        if key == "modelfiles" {
                            // The pack download follows: the Manager picks NVFP4 first among the repo's files.
                            if let Some(pending) = self.page_data.get("pending-download-repo").cloned() {
                                let repo = pending["repo"].as_str().unwrap_or_default().to_string();
                                let mid = pending["id"].as_str().unwrap_or_default().to_string();
                                let files = v["files"]
                                    .as_array()
                                    .cloned()
                                    .or_else(|| v.as_array().cloned())
                                    .unwrap_or_default();
                                let pick = files
                                    .iter()
                                    .find(|f| {
                                        f["file"].as_str().is_some_and(|s| {
                                            s.to_ascii_lowercase().starts_with(&mid.to_ascii_lowercase())
                                        })
                                    })
                                    .or(files.first());
                                let pick = files
                                    .iter()
                                    .find(|f| {
                                        f["file"].as_str().is_some_and(|s| s.to_ascii_lowercase().contains("nvfp4"))
                                    })
                                    .or(pick);
                                if let Some(file) = pick.and_then(|f| f["file"].as_str()) {
                                    let file = file.to_string();
                                    self.manager_request(
                                        Pending::Manager("models".into()),
                                        "POST",
                                        "/m/v1/models/download",
                                        Some(json!({"repo": repo, "file": file})),
                                    );
                                    self.toast("Download started; progress shows above.", true);
                                } else {
                                    self.toast("The catalog listed no pack file to download.", false);
                                }
                            }
                        }
                        self.page_data.insert(key.clone(), v);
                        if key == "models" {
                            self.plan_models(cx);
                        }
                        if key == "config" {
                            if let Some(text) = self.page_data.get("config").and_then(|c| c["text"].as_str()) {
                                let text = text.to_string();
                                self.config_editor.update(cx, |e, cx| e.set_content(&text, cx));
                            }
                        }
                        if key == "server" {
                            if let Some(state) = self.page_data.get("server").and_then(|s| s["state"].as_str()) {
                                self.server_state = state.to_string();
                            }
                        }
                    }
                    (Some(Pending::Manager(_)), Err(e)) => self.toast(e, false),
                    (Some(Pending::State), Ok(v)) => {
                        self.frame = Some(v);
                    }
                    (Some(Pending::MachinePeek(id)), Ok(v)) => {
                        let state = v["state"].as_str().unwrap_or("offline").to_string();
                        let model = v["model"].as_str().unwrap_or_default().to_string();
                        self.peeks.insert(id, (state, model));
                    }
                    (_, Err(e)) if tag != 0 => {
                        self.toast(e, false);
                    }
                    _ => {}
                }
            }
            Msg::StreamStatus(s) => {
                self.stream_status = s;
            }
            Msg::StreamMessage(v) => self.apply_stream(v),
            Msg::LocalReady(result) => {
                if self.local_starting {
                    self.local_starting = false;
                    match result {
                        Ok(()) => self.start_stream_and_refresh(cx),
                        Err(e) => self.toast(e, false),
                    }
                }
            }
            Msg::PairedLocal(result) => {
                self.unbusy("pair-local");
                match result {
                    Ok(p) => self.finish_pairing(
                        p.name.clone(),
                        crate::model::MachineKind::Local,
                        "127.0.0.1".to_string(),
                        p.port,
                        p.fingerprint,
                        None,
                        None,
                        false,
                        p.token,
                        cx,
                    ),
                    Err(e) => self.toast(e, false),
                }
            }
            Msg::PairedLan { host, port, name, result } => {
                self.unbusy("pair-lan");
                match result {
                    Ok((token, _device, fp)) => self.finish_pairing(
                        name,
                        crate::model::MachineKind::Lan,
                        host,
                        port,
                        fp,
                        None,
                        None,
                        true,
                        token,
                        cx,
                    ),
                    Err(e) => self.toast(e, false),
                }
            }
            Msg::SshProgress(p) => {
                self.toast(format!("{}: {}", p.step, p.output), true);
            }
            Msg::PairedSsh { target, name, result } => {
                self.unbusy("pair-ssh");
                match result {
                    Ok((p, system)) => {
                        let os_name = match system.os {
                            crate::ssh::RemoteOs::Linux => "linux",
                            crate::ssh::RemoteOs::Windows => "windows",
                        };
                        let _ = os_name;
                        // The tunnel opens on select; until then the machine is reached after pairing below.
                        self.finish_pairing(
                            name,
                            crate::model::MachineKind::Ssh,
                            "127.0.0.1".to_string(),
                            p.port,
                            p.fingerprint.clone(),
                            Some(target.target.clone()),
                            Some(target.args.clone()),
                            false,
                            p.token,
                            cx,
                        );
                        let _ = p;
                    }
                    Err(e) => self.toast(e, false),
                }
            }
            Msg::TunnelOpened { key, port } => {
                self.tunnels.insert(key.clone(), port);
                if self.pending_tunnel.as_deref() == Some(key.as_str()) {
                    self.pending_tunnel = None;
                    self.start_stream_and_refresh(cx);
                }
            }
            Msg::TunnelFailed { key, error } => {
                if self.pending_tunnel.as_deref() == Some(key.as_str()) {
                    self.pending_tunnel = None;
                }
                self.toast(error, false);
            }
            Msg::Discovered(found) => {
                self.discovering = false;
                self.discovered = found;
            }
            Msg::LocalGpu(gpu) => {
                self.local_gpu = Some(gpu);
            }
            Msg::HelloReply { tag, result } => {
                self.pending.remove(&tag);
                match result {
                    Ok((v, fp)) => {
                        if let Some(m) = self.current.as_mut() {
                            if let Some(seen) = fp {
                                if m.info.fingerprint.is_empty() {
                                    m.info.fingerprint = seen;
                                }
                            }
                        }
                        let _ = v;
                        // The engine's state frame seeds the loaded model before the stream's first frame.
                        let tag2 = self.tag(Pending::State);
                        if let Some(endpoint) = self.endpoint() {
                            let _ = self.cmd.send(Cmd::ManagerRequest {
                                tag: tag2,
                                endpoint,
                                method: "GET".into(),
                                path: "/m/v1/state".into(),
                                body: None,
                            });
                        }
                    }
                    Err(e) => self.toast(format!("That machine did not answer: {e}"), false),
                }
            }
            Msg::ShutdownDone => {}
        }
    }

    fn apply_stream(&mut self, v: Value) {
        match v.get("type").and_then(|t| t.as_str()) {
            Some("state") => {
                self.frame = Some(v.get("data").cloned().unwrap_or(Value::Null));
            }
            Some("server") => {
                if let Some(state) = v["state"].as_str() {
                    self.server_state = state.to_string();
                }
            }
            _ => {}
        }
        // Keep the engine page's lists fresh on job/download/setup progress.
        match v.get("type").and_then(|t| t.as_str()) {
            Some("job") | Some("download") | Some("setup") | Some("config") => {
                self.page_data.insert("__tick".into(), v);
            }
            _ => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_pairing(
        &mut self,
        name: String,
        kind: crate::model::MachineKind,
        host: String,
        port: u16,
        fingerprint: String,
        ssh_target: Option<String>,
        ssh_args: Option<Vec<String>>,
        lan: bool,
        token: String,
        cx: &mut Context<Self>,
    ) {
        let new = crate::machines::NewMachine { name, kind, host, port, fingerprint, ssh_target, ssh_args, lan, token };
        match self.store.add(new) {
            Ok(info) => {
                self.machines = self.store.list();
                self.toast("Paired.".to_string(), true);
                self.select_machine(&info.id, cx);
                self.go(Page::Chat, cx);
            }
            Err(e) => self.toast(e, false),
        }
    }

    fn apply_agent_event(&mut self, ev: AgentEvent, cx: &mut Context<Self>) {
        match ev {
            AgentEvent::Turns { chat, from, len, turns } => {
                let state = if self.chat.id.as_deref() == Some(chat.as_str()) {
                    Some(&mut self.chat)
                } else if self.salty.id.as_deref() == Some(chat.as_str()) {
                    Some(&mut self.salty)
                } else {
                    None
                };
                if let Some(state) = state {
                    if from <= state.turns.len() {
                        state.turns.truncate(from);
                        state.turns.extend(turns);
                        if state.turns.len() > len {
                            state.turns.truncate(len);
                        }
                    }
                }
            }
            AgentEvent::Status { chat, streaming, stopped } => {
                let _ = stopped;
                let mut flushed: Option<String> = None;
                for state in [&mut self.chat, &mut self.salty] {
                    if state.id.as_deref() == Some(chat.as_str()) {
                        state.streaming = streaming;
                        if !streaming {
                            if let Some(q) = state.queued.take() {
                                flushed = Some(q);
                            }
                        }
                    }
                }
                if let Some(text) = flushed {
                    // Resend the queued question now the reply has ended.
                    let salty = self.salty.id.as_deref() == Some(chat.as_str());
                    self.send_text(text, salty, cx);
                }
            }
            AgentEvent::Title { chat, title } => {
                for c in self.chats.iter_mut() {
                    if c.id == chat {
                        c.title = title.clone();
                    }
                }
                if self.chat.id.as_deref() == Some(chat.as_str()) {
                    self.chat.title = title.clone();
                }
                if self.salty.id.as_deref() == Some(chat.as_str()) {
                    self.salty.title = title;
                }
            }
            AgentEvent::Folders => {
                self.agent_request(Pending::Folders, "GET", "/a/v1/folders", None);
            }
            AgentEvent::Unknown => {}
        }
    }

    fn apply_agent_reply(
        &mut self,
        pending: Option<Pending>,
        _tag: u64,
        result: Result<Value, String>,
        cx: &mut Context<Self>,
    ) {
        let value = match result {
            Ok(v) => v,
            Err(e) => {
                match &pending {
                    Some(Pending::InitialChats) | Some(Pending::ChatSearch) => {}
                    _ => self.toast(e, false),
                }
                return;
            }
        };
        match pending {
            Some(Pending::InitialChats) | Some(Pending::ChatSearch) => {
                self.chats = value["chats"]
                    .as_array()
                    .map(|arr| arr.iter().filter_map(|c| serde_json::from_value(c.clone()).ok()).collect())
                    .unwrap_or_default();
            }
            Some(Pending::OpenChat) => {
                if let Ok(view) = serde_json::from_value::<crate::model::ChatView>(value.clone()) {
                    self.chat = ChatState {
                        id: Some(view.id.clone()),
                        title: view.title.clone(),
                        folder: view.folder.clone(),
                        turns: view.turns.clone(),
                        streaming: view.streaming,
                        mode: self.chat.mode.clone(),
                        think: self.chat.think.clone(),
                        queued: None,
                        edit_from: None,
                    };
                    self.page = Page::Chat;
                }
            }
            Some(Pending::CreateChat { salty, send_after }) => {
                let id = value["id"].as_str().unwrap_or_default().to_string();
                let folder: Option<ChatFolder> = serde_json::from_value(value["folder"].clone()).ok();
                let state = if salty { &mut self.salty } else { &mut self.chat };
                state.id = Some(id.clone());
                state.folder = folder;
                state.title = value["title"].as_str().unwrap_or_default().to_string();
                if let Some(turns) = value["turns"].as_array() {
                    state.turns = turns.clone();
                }
                self.refresh_chats(cx);
                if let Some(text) = send_after {
                    self.send_text(text, salty, cx);
                }
            }
            Some(Pending::Send { salty }) => {
                let state = if salty { &mut self.salty } else { &mut self.chat };
                state.streaming = true;
                let _ = state;
                self.refresh_chats(cx);
            }
            Some(Pending::Folders) => {
                if value.get("path").and_then(|p| p.as_str()).is_some() && value.get("id").is_some() {
                    // One folder added: it becomes the chat's folder.
                    if let Ok(folder) = serde_json::from_value::<ChatFolder>(value.clone()) {
                        self.set_chat_folder(folder, cx);
                        self.agent_request(Pending::Folders, "GET", "/a/v1/folders", None);
                        if let Some(f) = self.chat.folder.clone() {
                            self.agent_request(
                                Pending::FolderTree,
                                "GET",
                                &format!("/a/v1/folders/{}/tree?depth=3", f.id),
                                None,
                            );
                        }
                    }
                } else {
                    // folders list shape: {"folders": [...]} or a bare array, by route; keep either.
                    self.folders =
                        value["folders"].as_array().cloned().or_else(|| value.as_array().cloned()).unwrap_or_default();
                    if let Some(f) = self.chat.folder.clone() {
                        self.agent_request(
                            Pending::FolderTree,
                            "GET",
                            &format!("/a/v1/folders/{}/tree?depth=3", f.id),
                            None,
                        );
                    }
                }
            }
            Some(Pending::FolderTree) => {
                self.page_data.insert("tree".into(), value);
            }
            Some(Pending::FolderFile) => {
                self.page_data.insert("file".into(), value);
            }
            Some(Pending::GitStatus) => {
                self.page_data.insert("git".into(), value);
            }
            Some(Pending::GitDiff(path)) => {
                self.page_data.insert(format!("diff:{path}"), value);
            }
            Some(Pending::GitAction) => {
                self.refresh_git(cx);
            }
            Some(Pending::GitMessage) => {
                if let Some(msg) = value["message"].as_str() {
                    let msg = msg.to_string();
                    self.reason.update(cx, |e, cx| e.set_content(&msg, cx));
                }
            }
            Some(Pending::GitBranches) => {
                self.page_data.insert("branches".into(), value);
            }
            Some(Pending::GitCommits) => {
                self.page_data.insert("commits".into(), value);
            }
            Some(Pending::GitCommitDiff(hash)) => {
                self.page_data.insert(format!("commitdiff:{hash}"), value);
            }
            Some(Pending::SaltySuggest) => {
                self.salty_suggestions = value["suggestions"]
                    .as_array()
                    .map(|a| a.iter().filter_map(|s| s.as_str().map(str::to_string)).collect())
                    .unwrap_or_default();
            }
            _ => {}
        }
    }

    // --- The loaded model, thinking level and vision, from the engine's state frame (store.ts / thinking.ts). ---

    pub fn loaded_model(&self) -> String {
        let Some(frame) = &self.frame else { return String::new() };
        if self.server_state != "running" {
            return String::new();
        }
        if let Some(models) = frame["models"].as_array() {
            if let Some(ready) = models.iter().find(|m| m["status"]["value"].as_str() == Some("loaded")) {
                if let Some(id) = ready["id"].as_str() {
                    return id.to_string();
                }
            }
        }
        let live = frame["live"]["state"].as_str().unwrap_or_default();
        if live != "starting" && live != "loading" {
            if let Some(m) = frame["engine"]["model"].as_str() {
                if !m.is_empty() {
                    return m.to_string();
                }
            }
        }
        String::new()
    }

    pub fn model_row(&self, model: &str) -> Option<Value> {
        let frame = self.frame.as_ref()?;
        frame["models"].as_array()?.iter().find(|m| m["id"].as_str() == Some(model)).cloned()
    }

    pub fn takes_images(&self, model: &str) -> bool {
        let Some(row) = self.model_row(model) else { return false };
        row["architecture"]["input_modalities"]
            .as_array()
            .is_some_and(|a| a.iter().any(|m| m.as_str() == Some("image")))
    }

    /// Levels the picker offers for the loaded model: ids, lowest first ("off" and "on" when no tiers report).
    pub fn think_levels(&self, model: &str) -> Vec<String> {
        if model.is_empty() {
            return Vec::new();
        }
        let mut tiers: Vec<String> = Vec::new();
        if let Some(row) = self.model_row(model) {
            if let Some(efforts) = row["reasoning"]["supported_efforts"].as_array() {
                for name in ["minimal", "low", "medium", "high", "xhigh", "max"] {
                    if efforts.iter().any(|e| e.as_str() == Some(name)) {
                        tiers.push(name.to_string());
                    }
                }
            }
        }
        if tiers.is_empty() {
            vec!["off".into(), "on".into()]
        } else {
            let mut v = vec!["off".to_string()];
            v.extend(tiers);
            v
        }
    }

    pub fn think_value(&self, model: &str, level: &str) -> Option<Value> {
        if level.is_empty() || !self.think_levels(model).iter().any(|l| l == level) {
            return None;
        }
        if level == "off" || level == "on" {
            Some(json!(level))
        } else {
            Some(json!({"effort": level}))
        }
    }

    fn tz_min() -> i32 {
        // Minutes west of UTC negated the way JS getTimezoneOffset reports it; read from `date` once.
        static TZ: std::sync::OnceLock<i32> = std::sync::OnceLock::new();
        *TZ.get_or_init(|| {
            let out = std::process::Command::new("date").arg("+%z").output();
            let minutes = out.ok().and_then(|o| String::from_utf8(o.stdout).ok()).and_then(|s| {
                let s = s.trim();
                let sign = if s.starts_with('-') { -1 } else { 1 };
                let digits: String = s.chars().filter(|c| c.is_ascii_digit()).collect();
                if digits.len() == 4 {
                    let hh: i32 = digits[..2].parse().ok()?;
                    let mm: i32 = digits[2..].parse().ok()?;
                    Some(-sign * (hh * 60 + mm))
                } else {
                    None
                }
            });
            minutes.unwrap_or(0)
        })
    }

    pub fn send_chat(&mut self, salty: bool, cx: &mut Context<Self>) {
        let editor = if salty { self.salty_composer.clone() } else { self.composer.clone() };
        let text = editor.read(cx).content().trim().to_string();
        if text.is_empty() {
            return;
        }
        let state = if salty { &self.salty } else { &self.chat };
        if state.streaming {
            let state = if salty { &mut self.salty } else { &mut self.chat };
            state.queued = Some(text);
            editor.update(cx, |e, cx| e.clear(cx));
            cx.notify();
            return;
        }
        editor.update(cx, |e, cx| e.clear(cx));
        self.send_text(text, salty, cx);
    }

    fn send_text(&mut self, text: String, salty: bool, cx: &mut Context<Self>) {
        let model = self.loaded_model();
        if model.is_empty() {
            if salty {
                self.toast("Salty needs a model running on the current machine.".to_string(), false);
            } else {
                self.toast("No model is loaded. Open Models and load one, or start the engine.".to_string(), false);
            }
            // Put the words back in the composer.
            let editor = if salty { self.salty_composer.clone() } else { self.composer.clone() };
            editor.update(cx, |e, cx| e.set_content(&text, cx));
            return;
        }
        let Some(endpoint) = self.endpoint() else {
            self.toast("Pair a machine first.".to_string(), false);
            return;
        };
        let endpoint = json!({"host": endpoint.host, "port": endpoint.port, "fingerprint": endpoint.fingerprint, "token": endpoint.token});
        let (chat_id, folder, mode, level, edit_from) = {
            let state = if salty { &self.salty } else { &self.chat };
            (state.id.clone(), state.folder.clone(), state.mode.clone(), state.think.clone(), state.edit_from)
        };
        let files = if salty { Vec::new() } else { std::mem::take(&mut self.attachments) };
        let Some(id) = chat_id else {
            // First message of a new chat: create it, then send (the reply handler continues).
            let body = if salty {
                json!({"ephemeral": true})
            } else if let Some(f) = &folder {
                json!({"folder": {"path": f.path}})
            } else {
                json!({})
            };
            {
                let state = if salty { &mut self.salty } else { &mut self.chat };
                state.queued = Some(text.clone());
            }
            self.agent_request(
                Pending::CreateChat { salty, send_after: Some(text) },
                "POST",
                "/a/v1/chats",
                Some(body),
            );
            return;
        };
        // A queued send (from CreateChat) has already cleared the composer.
        let agent_kind = if salty {
            "salty"
        } else if folder.is_some() {
            "work"
        } else {
            "none"
        };
        let max_context = self.frame.as_ref().and_then(|f| f["engine"]["max_context"].as_u64()).unwrap_or(0);
        let mut body = json!({
            "text": text,
            "files": files,
            "agent": agent_kind,
            "model": model.clone(),
            "mode": mode,
            "max_context": max_context,
            "vision": self.takes_images(&model),
            "tz_min": Self::tz_min(),
            "endpoint": endpoint,
        });
        if folder.is_some() && !salty {
            if let Some(think) = self.think_value(&model, &level) {
                body["think"] = think;
            }
        }
        if let Some(from) = edit_from {
            body["from"] = json!(from);
        }
        {
            let state = if salty { &mut self.salty } else { &mut self.chat };
            state.streaming = true;
            state.queued = None;
            state.edit_from = None;
            if level.is_empty() {
                state.think = self.last_level.clone();
            } else {
                self.last_level = level.clone();
            }
        }
        self.agent_request(Pending::Send { salty }, "POST", &format!("/a/v1/chats/{id}/send"), Some(body));
        cx.notify();
    }

    pub fn stop_chat(&mut self, salty: bool, _cx: &mut Context<Self>) {
        let id = if salty { self.salty.id.clone() } else { self.chat.id.clone() };
        if let Some(id) = id {
            self.agent_request(Pending::Send { salty }, "POST", &format!("/a/v1/chats/{id}/stop"), None);
        }
    }

    pub fn decide(
        &mut self,
        salty: bool,
        pending_id: &str,
        approve: bool,
        prefix: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let id = if salty { self.salty.id.clone() } else { self.chat.id.clone() };
        let Some(id) = id else { return };
        let reason = self.reason.read(cx).content().trim().to_string();
        let mut body =
            json!({"id": pending_id, "approve": approve, "reason": if approve { String::new() } else { reason }});
        if let Some(p) = prefix {
            body["prefix"] = json!(p);
        }
        self.agent_request(Pending::Send { salty }, "POST", &format!("/a/v1/chats/{id}/decide"), Some(body));
    }

    pub fn new_chat(&mut self, cx: &mut Context<Self>) {
        let mode = if self.chat.mode.is_empty() { "ask".to_string() } else { self.chat.mode.clone() };
        let think = self.chat.think.clone();
        self.chat = ChatState { mode, think, ..ChatState::new() };
        self.page = Page::Chat;
        cx.notify();
    }

    pub fn open_chat(&mut self, id: String, _cx: &mut Context<Self>) {
        self.agent_request(Pending::OpenChat, "GET", &format!("/a/v1/chats/{id}"), None);
        self.page = Page::Chat;
    }

    pub fn delete_chat(&mut self, id: String, cx: &mut Context<Self>) {
        self.agent_request(Pending::Send { salty: false }, "DELETE", &format!("/a/v1/chats/{id}"), None);
        if self.chat.id.as_deref() == Some(id.as_str()) {
            self.chat = ChatState::new();
        }
        self.refresh_chats(cx);
    }

    pub fn set_chat_folder(&mut self, folder: ChatFolder, cx: &mut Context<Self>) {
        self.chat.folder = Some(folder.clone());
        if let Some(id) = self.chat.id.clone() {
            self.agent_request(
                Pending::Send { salty: false },
                "PATCH",
                &format!("/a/v1/chats/{id}"),
                Some(json!({"folder": {"path": folder.path}})),
            );
        }
        let _ = cx;
    }

    /// Plan the fit of every plannable catalog row not yet asked about (the Manager queues the plans itself).
    pub fn plan_models(&mut self, cx: &mut Context<Self>) {
        let Some(data) = self.page_data.get("models").cloned() else { return };
        let locals: Vec<Value> = data["local"].as_array().cloned().unwrap_or_default();
        let catalog: Vec<Value> = data["catalog"]["models"].as_array().cloned().unwrap_or_default();
        let cfg_text = self.page_data.get("config").and_then(|c| c["text"].as_str()).map(str::to_string);
        for m in &catalog {
            let id = m["id"].as_str().unwrap_or_default().to_string();
            if id.is_empty() || self.fit_asked.contains(&id) {
                continue;
            }
            let local = locals.iter().find(|l| l["model"].as_str() == Some(id.as_str()));
            let plannable = !m["repo"].as_str().unwrap_or_default().is_empty() || local.is_some();
            if !plannable {
                continue;
            }
            self.fit_asked.insert(id.clone());
            let mut body = json!({"model": id, "background": true});
            if let (Some(cfg), Some(l)) = (&cfg_text, local) {
                if let Some(path) = l["path"].as_str() {
                    if let Some(entry) = crate::entry::entry_for(cfg, path) {
                        body["entry"] = entry;
                    }
                }
            }
            self.manager_request(Pending::Fit(id), "POST", "/m/v1/models/fit", Some(body));
        }
        let _ = cx;
    }

    /// Dropped or picked files as attachments, with the Electron app's rules: images as data URLs up to
    /// 10 MB (only when the loaded model reads images), other files as text up to 256 KB with no NUL bytes.
    pub fn attach_paths(&mut self, paths: &[std::path::PathBuf], cx: &mut Context<Self>) {
        let loaded = self.loaded_model();
        let allow_images = loaded.is_empty() || self.takes_images(&loaded);
        for p in paths {
            match attachment_for_path(p, allow_images) {
                Ok(att) => self.attachments.push(att),
                Err(e) => self.toast(e, false),
            }
        }
        cx.notify();
    }

    pub fn save_rename(&mut self, cx: &mut Context<Self>) {
        let title = self.rename_editor.read(cx).content().trim().to_string();
        let Some(id) = self.chat.id.clone() else { return };
        if title.is_empty() {
            self.renaming = false;
            cx.notify();
            return;
        }
        self.chat.title = title.clone();
        for c in self.chats.iter_mut() {
            if c.id == id {
                c.title = title.clone();
                c.named = true;
            }
        }
        self.renaming = false;
        self.agent_request(Pending::Rename, "PATCH", &format!("/a/v1/chats/{id}"), Some(json!({"title": title})));
        cx.notify();
    }

    pub fn peek_machine(&mut self, id: String) {
        // Peek through a throwaway client for that machine: its server state and loaded model.
        let machine = self.store.get(&id).ok();
        let Some(machine) = machine else { return };
        let endpoint = Endpoint::from(&machine);
        let tag = self.tag(Pending::MachinePeek(id));
        let _ = self.cmd.send(Cmd::ManagerRequest {
            tag,
            endpoint,
            method: "GET".into(),
            path: "/m/v1/server".into(),
            body: None,
        });
    }
}

/// One dropped or picked file as an attachment value, or the reason it cannot go with a question.
pub fn attachment_for_path(p: &std::path::Path, allow_images: bool) -> Result<Value, String> {
    use base64::Engine;
    const TEXT_MAX: u64 = 256 * 1024;
    const IMAGE_MAX: u64 = 10 * 1024 * 1024;
    let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "file".into());
    let meta = std::fs::metadata(p).map_err(|_| format!("{name}: could not read it"))?;
    let size = meta.len();
    let ext = p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    if let Some(mime) = image_mime(&ext) {
        if size > IMAGE_MAX {
            return Err(format!("{name} is {}: images up to 10 MB go with a question.", crate::views::fmt_bytes(size)));
        }
        if !allow_images {
            return Err(format!("{name}: the loaded model does not read images"));
        }
        let bytes = std::fs::read(p).map_err(|e| format!("{name}: {e}"))?;
        let url = format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes));
        return Ok(json!({"name": name, "size": size, "image": url}));
    }
    if size > TEXT_MAX {
        return Err(format!(
            "{name} is {}: text files up to 256 KB go with a question.",
            crate::views::fmt_bytes(size)
        ));
    }
    let text = std::fs::read_to_string(p).map_err(|e| format!("{name}: {e}"))?;
    if text.contains('\0') {
        return Err(format!("{name} is not a text file or an image"));
    }
    Ok(json!({"name": name, "size": size, "text": text}))
}

/// The mime type a dropped file's extension carries as an image attachment, if any.
pub fn image_mime(ext: &str) -> Option<&'static str> {
    match ext {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        "bmp" => Some("image/bmp"),
        "avif" => Some("image/avif"),
        "svg" => Some("image/svg+xml"),
        _ => None,
    }
}

fn urlencoding(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

impl BasaltApp {
    fn on_quit_app(&mut self, _: &QuitApp, _w: &mut Window, cx: &mut Context<Self>) {
        let _ = self.cmd.send(Cmd::Shutdown);
        cx.quit();
    }

    fn on_toggle_sidebar(&mut self, _: &ToggleSidebar, _w: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_off = !self.sidebar_off;
        cx.notify();
    }

    fn render_sidebar(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut list = div().id("chat-list").flex().flex_col().flex_1().min_h(px(0.0)).overflow_y_scroll();
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as f64)
            .unwrap_or(0.0);
        let mut groups: Vec<(&'static str, Vec<ChatSummary>)> = Vec::new();
        for c in &self.chats {
            let age = now_ms - c.updated;
            let label = if age < 86_400_000.0 {
                "Today"
            } else if age < 172_800_000.0 {
                "Yesterday"
            } else if age < 604_800_000.0 {
                "This week"
            } else {
                "Older"
            };
            match groups.iter_mut().find(|(l, _)| *l == label) {
                Some((_, items)) => items.push(c.clone()),
                None => groups.push((label, vec![c.clone()])),
            }
        }
        for (label, items) in &groups {
            list = list.child(
                div()
                    .text_size(px(13.0))
                    .text_color(theme::FG3)
                    .px(px(12.0))
                    .pt(px(10.0))
                    .pb(px(4.0))
                    .child(label.to_string()),
            );
            for c in items {
                let active = self.chat.id.as_deref() == Some(c.id.as_str());
                let id = c.id.clone();
                let id_open = c.id.clone();
                let id_del = c.id.clone();
                let title = if c.title.trim().is_empty() { "(untitled)".to_string() } else { c.title.clone() };
                let row = div()
                    .id(gpui::SharedString::from(format!("chat-{}", c.id)))
                    .flex()
                    .items_center()
                    .gap_1()
                    .rounded_md()
                    .px(px(12.0))
                    .py(px(7.0))
                    .cursor_pointer()
                    .when(active, |d| d.bg(theme::CARD2).text_color(theme::FG))
                    .when(!active, |d| d.text_color(theme::FG2))
                    .hover(|d| d.bg(theme::CARD))
                    .on_click(cx.listener(move |this, _ev, _w, cx| this.open_chat(id_open.clone(), cx)))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(title),
                    )
                    .child(
                        div()
                            .id(gpui::SharedString::from(format!("del-{}", id_del)))
                            .flex_none()
                            .size(px(22.0))
                            .rounded_md()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(theme::FG3)
                            .hover(|d| d.bg(theme::HOVER).text_color(theme::FG))
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(move |this, _ev, _w, cx| {
                                    cx.stop_propagation();
                                    this.delete_chat(id_del.clone(), cx);
                                }),
                            )
                            .child("×"),
                    );
                list = list.child(row);
                let _ = id;
            }
        }

        let machine_name =
            self.current.as_ref().map(|m| m.info.name.clone()).unwrap_or_else(|| "No machine paired".to_string());
        let state_dot = if self.server_state == "running" {
            theme::ADD
        } else if self.server_state == "starting" {
            theme::WARN
        } else {
            theme::ICON
        };
        let menu_open = self.machine_menu_open;
        let mut menu = div().flex().flex_col().gap_1();
        if menu_open {
            for m in self.machines.clone() {
                let id = m.id.clone();
                let peek = self.peeks.get(&m.id).cloned();
                let ptext = match &peek {
                    Some((state, model)) => {
                        if model.is_empty() {
                            state.clone()
                        } else {
                            format!("{state} · {model}")
                        }
                    }
                    None => "…".to_string(),
                };
                menu = menu.child(
                    div()
                        .id(gpui::SharedString::from(format!("mach-{}", m.id)))
                        .flex()
                        .items_center()
                        .gap_2()
                        .rounded_md()
                        .px(px(10.0))
                        .py(px(8.0))
                        .cursor_pointer()
                        .hover(|d| d.bg(theme::CARD))
                        .on_click(cx.listener(move |this, _ev, _w, cx| {
                            this.machine_menu_open = false;
                            this.select_machine(&id, cx);
                        }))
                        .child(div().flex_1().min_w(px(0.0)).child(m.name.clone()))
                        .child(div().text_size(px(12.0)).text_color(theme::FG3).child(ptext)),
                );
            }
            if self.local_gpu == Some(true) && !self.machines.iter().any(|m| m.kind == crate::model::MachineKind::Local)
            {
                menu = menu.child(
                    div()
                        .id("use-this-pc")
                        .rounded_md()
                        .px(px(10.0))
                        .py(px(8.0))
                        .cursor_pointer()
                        .hover(|d| d.bg(theme::CARD))
                        .on_click(cx.listener(|this, _ev, _w, cx| this.pair_local(cx)))
                        .child("Use this PC"),
                );
            }
            menu = menu.child(
                div()
                    .id("add-machine")
                    .rounded_md()
                    .px(px(10.0))
                    .py(px(8.0))
                    .cursor_pointer()
                    .hover(|d| d.bg(theme::CARD))
                    .on_click(cx.listener(|this, _ev, _w, cx| {
                        this.machine_menu_open = false;
                        this.go(Page::Machines, cx);
                    }))
                    .child("Add a machine…"),
            );
        }

        div()
            .w(px(260.0))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .bg(theme::SIDE)
            .px(px(10.0))
            .pb(px(12.0))
            .child(
                div()
                    .h(px(52.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px(px(6.0))
                    .child(div().size(px(14.0)).rounded_sm().bg(theme::ACCENT).flex_none())
                    .child(div().flex_1().text_size(px(15.0)).child("Basalt"))
                    .child(
                        div()
                            .id("hide-side")
                            .size(px(28.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_md()
                            .cursor_pointer()
                            .text_color(theme::FG3)
                            .hover(|d| d.bg(theme::HOVER))
                            .on_click(cx.listener(|this, _ev, _w, cx| {
                                this.sidebar_off = true;
                                cx.notify();
                            }))
                            .child("‹"),
                    ),
            )
            .child(
                div()
                    .id("new-chat")
                    .flex_none()
                    .h(px(40.0))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px(px(12.0))
                    .rounded_lg()
                    .bg(theme::CARD)
                    .cursor_pointer()
                    .hover(|d| d.bg(theme::CARD2))
                    .on_click(cx.listener(|this, _ev, w, cx| {
                        this.new_chat(cx);
                        let h = Focusable::focus_handle(this.composer.read(cx), cx);
                        h.focus(w);
                    }))
                    .child(div().text_color(theme::FG2).child("+"))
                    .child("New chat"),
            )
            .child(
                div()
                    .flex_none()
                    .mt(px(8.0))
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded_md()
                    .bg(theme::CARD)
                    .child(self.search.clone()),
            )
            .child(list)
            .child(menu)
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .id("machine-btn")
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .items_center()
                            .gap_2()
                            .rounded_md()
                            .px(px(10.0))
                            .py(px(10.0))
                            .cursor_pointer()
                            .hover(|d| d.bg(theme::CARD))
                            .on_click(cx.listener(|this, _ev, _w, cx| {
                                this.machine_menu_open = !this.machine_menu_open;
                                if this.machine_menu_open {
                                    let ids: Vec<String> = this.machines.iter().map(|m| m.id.clone()).collect();
                                    for id in ids {
                                        this.peek_machine(id);
                                    }
                                }
                                cx.notify();
                            }))
                            .child(div().size(px(8.0)).rounded_full().bg(state_dot).flex_none())
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .child(machine_name),
                            ),
                    )
                    .child(
                        div()
                            .id("settings-cog")
                            .size(px(36.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_md()
                            .cursor_pointer()
                            .text_color(theme::FG2)
                            .hover(|d| d.bg(theme::HOVER))
                            .on_click(cx.listener(|this, _ev, _w, cx| this.go(Page::Settings, cx)))
                            .child("⚙"),
                    ),
            )
    }

    fn render_topbar(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = match self.page {
            Page::Chat => {
                if self.chat.title.trim().is_empty() {
                    "Chat".to_string()
                } else {
                    self.chat.title.clone()
                }
            }
            other => other.title().to_string(),
        };
        let nav_button = |this: &mut BasaltApp, label: &'static str, page: Page, cx: &mut Context<Self>| {
            let active = this.page == page;
            div()
                .id(gpui::SharedString::from(format!("nav-{label}")))
                .px(px(10.0))
                .py(px(6.0))
                .rounded_md()
                .cursor_pointer()
                .text_size(px(13.0))
                .when(active, |d| d.bg(theme::CARD2).text_color(theme::FG))
                .when(!active, |d| d.text_color(theme::FG2))
                .hover(|d| d.bg(theme::CARD))
                .on_click(cx.listener(move |this, _ev, _w, cx| this.go(page, cx)))
                .child(label)
        };
        let panel_button = |this: &mut BasaltApp, label: &'static str, panel: Panel, cx: &mut Context<Self>| {
            let active = this.panel == Some(panel);
            div()
                .id(gpui::SharedString::from(format!("panel-{label}")))
                .px(px(10.0))
                .py(px(6.0))
                .rounded_md()
                .cursor_pointer()
                .text_size(px(13.0))
                .when(active, |d| d.bg(theme::CARD2).text_color(theme::FG))
                .when(!active, |d| d.text_color(theme::FG2))
                .hover(|d| d.bg(theme::CARD))
                .on_click(cx.listener(move |this, _ev, _w, cx| this.toggle_panel(panel, cx)))
                .child(label)
        };
        let has_folder = self.chat.folder.is_some() && self.page == Page::Chat;
        let mut right = div().flex().items_center().gap_1();
        right = right.child(nav_button(self, "Models", Page::Models, cx));
        right = right.child(nav_button(self, "Engine", Page::Engine, cx));
        right = right.child(nav_button(self, "Machines", Page::Machines, cx));
        if has_folder {
            right = right.child(panel_button(self, "Files", Panel::Files, cx));
            right = right.child(panel_button(self, "Changes", Panel::Changes, cx));
        }
        right = right.child(panel_button(self, "Salty", Panel::Salty, cx));

        let mut bar = div().h(px(52.0)).flex_none().flex().items_center().gap_2().px(px(12.0));
        if self.page == Page::Chat && self.renaming && self.chat.id.is_some() {
            bar = bar
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .max_w(px(420.0))
                        .rounded_md()
                        .bg(theme::CARD)
                        .px(px(10.0))
                        .py(px(6.0))
                        .child(self.rename_editor.clone()),
                )
                .child(
                    div()
                        .id("rename-save")
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded_md()
                        .bg(theme::CARD2)
                        .cursor_pointer()
                        .hover(|d| d.bg(theme::HOVER))
                        .on_click(cx.listener(|this, _ev, _w, cx| this.save_rename(cx)))
                        .child("Save"),
                )
                .child(
                    div()
                        .id("rename-cancel")
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded_md()
                        .cursor_pointer()
                        .text_color(theme::FG2)
                        .hover(|d| d.bg(theme::CARD))
                        .on_click(cx.listener(|this, _ev, _w, cx| {
                            this.renaming = false;
                            cx.notify();
                        }))
                        .child("Cancel"),
                );
        } else {
            bar = bar.child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_size(px(14.0))
                    .child(title),
            );
            if self.page == Page::Chat && self.chat.id.is_some() {
                bar = bar.child(
                    div()
                        .id("rename-btn")
                        .px(px(9.0))
                        .py(px(5.0))
                        .rounded_md()
                        .text_size(px(13.0))
                        .text_color(theme::FG3)
                        .cursor_pointer()
                        .hover(|d| d.bg(theme::CARD).text_color(theme::FG))
                        .on_click(cx.listener(|this, _ev, w, cx| {
                            let title = this.chat.title.clone();
                            this.rename_editor.update(cx, |e, cx| {
                                e.set_content(&title, cx);
                                e.select_everything(cx);
                            });
                            this.renaming = true;
                            let h = Focusable::focus_handle(this.rename_editor.read(cx), cx);
                            h.focus(w);
                            cx.notify();
                        }))
                        .child("Rename"),
                );
            }
        }
        if self.sidebar_off {
            bar = bar.child(
                div()
                    .id("show-side")
                    .size(px(28.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_md()
                    .cursor_pointer()
                    .text_color(theme::FG3)
                    .hover(|d| d.bg(theme::HOVER))
                    .on_click(cx.listener(|this, _ev, _w, cx| {
                        this.sidebar_off = false;
                        cx.notify();
                    }))
                    .child("›"),
            );
        }
        bar.child(right)
    }
}

impl Render for BasaltApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page_el: gpui::AnyElement = match self.page {
            Page::First => views::first::render(self, window, cx).into_any_element(),
            Page::Chat => views::chat::render(self, window, cx).into_any_element(),
            Page::Models => views::models::render(self, window, cx).into_any_element(),
            Page::Engine => views::engine::render(self, window, cx).into_any_element(),
            Page::Machines => views::machines::render(self, window, cx).into_any_element(),
            Page::Settings => views::settings::render(self, window, cx).into_any_element(),
        };
        let mut root = div()
            .id("root")
            .size_full()
            .flex()
            .flex_row()
            .bg(theme::BG)
            .text_color(theme::FG)
            .text_size(px(15.0))
            .on_action(cx.listener(Self::on_quit_app))
            .on_action(cx.listener(Self::on_toggle_sidebar));
        if !self.sidebar_off {
            root = root.child(self.render_sidebar(window, cx));
        }
        let mut column = div().flex_1().min_w(px(0.0)).flex().flex_col().h_full();
        column = column.child(self.render_topbar(window, cx));
        if let Some(err) = &self.agent_error {
            column = column.child(
                div()
                    .flex_none()
                    .mx(px(16.0))
                    .mt(px(8.0))
                    .px(px(12.0))
                    .py(px(10.0))
                    .rounded_lg()
                    .bg(theme::CARD)
                    .text_color(theme::DEL)
                    .child(err.clone()),
            );
        }
        let mut content = div()
            .flex_1()
            .min_h(px(0.0))
            .flex()
            .flex_row()
            .child(div().flex_1().min_w(px(0.0)).h_full().child(page_el));
        if let Some(panel) = self.panel {
            let panel_el: gpui::AnyElement = match panel {
                Panel::Files => views::panels::render_files(self, window, cx).into_any_element(),
                Panel::Changes => views::panels::render_changes(self, window, cx).into_any_element(),
                Panel::Salty => views::panels::render_salty(self, window, cx).into_any_element(),
            };
            content = content
                .child(div().w(px(400.0)).flex().flex_col().flex_none().h_full().bg(theme::SIDE).child(panel_el));
        }
        column = column.child(content);
        root = root.child(column);

        if let Some((msg, ok)) = &self.toast {
            root = root.child(
                div()
                    .absolute()
                    .bottom(px(16.0))
                    .left(px(16.0))
                    .max_w(px(520.0))
                    .px(px(12.0))
                    .py(px(10.0))
                    .rounded_lg()
                    .bg(theme::CARD2)
                    .text_color(if *ok { theme::FG } else { theme::DEL })
                    .text_size(px(13.0))
                    .child(msg.clone()),
            );
        }
        root
    }
}

#[cfg(test)]
mod attach_tests {
    use super::*;

    #[test]
    fn attachment_rules() {
        let dir = std::env::temp_dir().join(format!("basalt-attach-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let img = dir.join("pic.png");
        std::fs::write(&img, b"\x89PNG\r\n\x1a\n").unwrap();
        let att = attachment_for_path(&img, true).unwrap();
        assert!(att["image"].as_str().unwrap().starts_with("data:image/png;base64,"));
        assert!(attachment_for_path(&img, false).is_err());
        let txt = dir.join("note.txt");
        std::fs::write(&txt, "hello").unwrap();
        assert_eq!(attachment_for_path(&txt, true).unwrap()["text"], "hello");
        let bin = dir.join("blob.bin");
        std::fs::write(&bin, b"a\0b").unwrap();
        assert!(attachment_for_path(&bin, true).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

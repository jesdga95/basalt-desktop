//! Basalt Manager: the headless service on a GPU machine that installs, configures and runs the Basalt engine for
//! Basalt Desktop.
mod api;
mod auth;
mod autostart;
mod browse;
mod config;
mod discover;
mod engine;
mod events;
mod fit;
mod hw;
mod models;
mod pair;
mod recommend;
mod remove;
mod runs;
mod sample;
mod server;
mod settings;
mod setup;
mod share;
mod storage;
mod upgrade;

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use clap::{Parser, Subcommand};
use serde_json::{json, Value};

#[derive(Parser)]
#[command(
    name = "basalt-manager",
    version,
    about = "Installs, configures and runs the Basalt engine for Basalt Desktop"
)]
struct Cli {
    /// The data folder (default: ~/.local/share/basalt-manager or $XDG_DATA_HOME/basalt-manager on Linux,
    /// ~/Library/Application Support/Basalt/Manager on macOS, %LOCALAPPDATA%\Basalt\Manager on Windows).
    #[arg(long, global = true)]
    data_dir: Option<PathBuf>,
    /// The port the Manager answers on, for this run only (default: `port` in manager.json).
    #[arg(long, global = true)]
    port: Option<u16>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Run the Manager.
    Serve,
    /// Install this staged binary over the managed service, only if it is safe to stop.
    #[command(hide = true)]
    Upgrade { from: String },
    /// Pair a device: print a short code to type in the app, or with --direct a device token for this machine.
    Pair {
        /// Make the device token here and print it as JSON (used over SSH and in local mode).
        #[arg(long)]
        direct: bool,
        /// The device's name, as the Manager lists it.
        #[arg(long, default_value = "Basalt Desktop")]
        name: String,
    },
    /// Print the pairing code that is open now, or a new one: the code to type in the app on another computer.
    Code,
    /// Print what this machine has, as JSON.
    Machine,
    /// Stop the engine PID once stdin closes: the Manager starts this beside its engine where the system has no
    /// death signal.
    #[command(hide = true)]
    EngineWatch { pid: u32 },
}

fn main() {
    let cli = Cli::parse();
    let paths = settings::Paths::new(cli.data_dir.unwrap_or_else(settings::default_root));
    basalt_common::fetch::install_tls_provider();
    let rt = tokio::runtime::Runtime::new().expect("runtime");
    let result = rt.block_on(async move {
        match cli.cmd {
            Cmd::Upgrade { from } => upgrade::run(paths, from).await,
            Cmd::Serve => serve(paths, cli.port).await,
            Cmd::Pair { direct, name } => pair(paths, cli.port, direct, &name, false).await,
            Cmd::Code => pair(paths, cli.port, false, "", true).await,
            Cmd::Machine => {
                println!("{}", serde_json::to_string_pretty(&hw::probe()).unwrap_or_default());
                Ok(())
            }
            Cmd::EngineWatch { pid } => {
                #[cfg(unix)]
                tokio::task::spawn_blocking(move || engine::lifeline::watch(pid)).await.map_err(|e| e.to_string())?;
                #[cfg(not(unix))]
                let _ = pid;
                Ok(())
            }
        }
    });
    if let Err(e) = result {
        eprintln!("basalt-manager: error: {e}");
        std::process::exit(if e == upgrade::BUSY { upgrade::BUSY_EXIT } else { 1 });
    }
}

/// The addresses to listen on: loopback, plus this machine's private addresses when LAN is on.
fn bind_addrs(port: u16, lan: bool) -> Vec<SocketAddr> {
    let mut v = vec![SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port)];
    if lan {
        for iface in if_addrs::get_if_addrs().unwrap_or_default() {
            let ip = iface.ip();
            if !ip.is_loopback() && api::source_allowed(ip, true) {
                v.push(SocketAddr::new(ip, port));
            }
        }
    }
    v
}

/// manager.json, with `--port` applied for this run.
fn load_settings(paths: &settings::Paths, port: Option<u16>) -> Result<settings::Settings, String> {
    let mut s = settings::load(paths)?;
    if let Some(p) = port {
        s.port = p;
    }
    Ok(s)
}

async fn serve(paths: settings::Paths, port: Option<u16>) -> Result<(), String> {
    let s = load_settings(&paths, port)?;
    let id = auth::identity(&paths)?;
    let owner = auth::new_owner_token(&paths)?;
    let devices = auth::Devices::load(&paths, owner)?;
    let hub = Arc::new(events::Hub::default());
    // an engine an earlier Manager of this install left running holds the port and the GPU: stop it first
    let engines = paths.engines();
    for line in
        tokio::task::spawn_blocking(move || engine::lifeline::reap_stale(&engines)).await.map_err(|e| e.to_string())?
    {
        eprintln!("{line}");
        hub.log("manager", &line);
    }
    let sup = server::Supervisor::new(share::binding(&paths, &s).port, hub.clone());
    let addrs = bind_addrs(s.port, s.lan);
    let (name, port, lan) = (s.name.clone(), s.port, s.lan);
    let app = Arc::new(api::App {
        paths: paths.clone(),
        fingerprint: id.fingerprint.clone(),
        settings: RwLock::new(s),
        devices,
        pairing: pair::Pairing::default(),
        hub: hub.clone(),
        sup: sup.clone(),
        downloads: Arc::new(models::Downloads::new(paths.downloaded())),
        http: basalt_common::fetch::client(),
        maintenance: Default::default(),
        switching: Default::default(),
        releases: Default::default(),
        setup: Default::default(),
        speeds: Default::default(),
        speeds_gate: Default::default(),
        hardware: Default::default(),
        removal: remove::Removal::service(),
    });
    sample::spawn(app.clone());
    // the community speeds the welcome shows come from the network on a machine with no engine yet: fetch them now,
    // while the install and the pairing still run, so the first screen after them does not wait for GitHub
    tokio::spawn({
        let app = app.clone();
        async move {
            api::speeds(&app).await;
        }
    });
    let tls = axum_server::tls_rustls::RustlsConfig::from_der(vec![id.cert_der], id.key_der)
        .await
        .map_err(|e| e.to_string())?;
    let router = api::router(app);
    let handle = axum_server::Handle::new();
    let mut tasks = Vec::new();
    for addr in &addrs {
        let (tls, router, handle, addr) = (tls.clone(), router.clone(), handle.clone(), *addr);
        tasks.push(tokio::spawn(async move {
            axum_server::bind_rustls(addr, tls)
                .handle(handle)
                .serve(router.into_make_service_with_connect_info::<SocketAddr>())
                .await
                .map_err(|e| format!("{addr}: {e}"))
        }));
    }
    let list = addrs.iter().map(|a| a.to_string()).collect::<Vec<_>>().join(", ");
    hub.log("manager", &format!("basalt-manager {} listening on {list}", env!("CARGO_PKG_VERSION")));
    eprintln!("basalt-manager {} listening on {list}\nfingerprint {}", env!("CARGO_PKG_VERSION"), id.fingerprint);
    let lan_ips: Vec<IpAddr> = addrs.iter().map(|a| a.ip()).filter(|ip| !ip.is_loopback()).collect();
    let _mdns = if lan && !lan_ips.is_empty() {
        let d = discover::announce(&name, &lan_ips, port, &id.fingerprint, &discover::gpu_names(&hw::probe().gpus))?;
        hub.log("manager", &format!("announcing {name} on the network (mDNS)"));
        Some(d)
    } else {
        None
    };
    let shutdown = async {
        #[cfg(unix)]
        {
            let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("signal");
            tokio::select! { _ = tokio::signal::ctrl_c() => {}, _ = term.recv() => {} }
        }
        #[cfg(not(unix))]
        let _ = tokio::signal::ctrl_c().await;
    };
    tokio::select! {
        _ = shutdown => {}
        r = futures_util::future::select_all(tasks) => { r.0.map_err(|e| e.to_string())??; }
    }
    if sup.status().pid.is_some() {
        eprintln!("stopping the engine");
        let _ = sup.stop().await;
    }
    Ok(())
}

/// Ask the running Manager on this machine, as its owner, for a pairing code or a device token.
async fn pair(
    paths: settings::Paths,
    port: Option<u16>,
    direct: bool,
    name: &str,
    current: bool,
) -> Result<(), String> {
    let s = load_settings(&paths, port)?;
    let owner = std::fs::read_to_string(paths.owner_token()).map_err(|e| {
        format!("{}: {e} (is the Manager running with this data folder?)", paths.owner_token().display())
    })?;
    let cert = std::fs::read(paths.cert()).map_err(|e| format!("{}: {e}", paths.cert().display()))?;
    let http = reqwest::Client::builder()
        .tls_certs_only([reqwest::Certificate::from_der(&cert).map_err(|e| e.to_string())?])
        .no_proxy()
        .build()
        .map_err(|e| e.to_string())?;
    let (path, body) = if direct { ("pair/direct", json!({"name": name})) } else { ("pair/code", json!({})) };
    let url = format!("https://localhost:{}/m/v1/{path}", s.port);
    let req = if current { http.get(&url) } else { http.post(&url).json(&body) };
    let resp = req.bearer_auth(owner.trim()).send().await.map_err(|e| format!("{url}: {e}"))?;
    let ok = resp.status().is_success();
    let v: Value = resp.json().await.map_err(|e| e.to_string())?;
    if !ok {
        return Err(v["error"].as_str().unwrap_or("the Manager refused").to_string());
    }
    if direct {
        println!("{v}");
    } else {
        println!(
            "Pair from Basalt Desktop with this code ({} minutes, one use):\n\n    {}\n\nfingerprint {}",
            v["expires"].as_u64().unwrap_or(600).div_ceil(60),
            v["display"].as_str().unwrap_or(""),
            v["fingerprint"].as_str().unwrap_or("")
        );
    }
    Ok(())
}

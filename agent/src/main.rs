//! Basalt Agent: runs beside Basalt Desktop on the user's computer. It owns the agent loop, the workspace tools, the
//! chats, and Salty's docs, and calls whichever machine runs the model. The app is its screen.
mod agents;
mod api;
mod app;
mod ask;
#[cfg(test)]
mod asking_tests;
mod attached;
mod browse;
mod browser;
mod chats;
mod compact;
mod docs;
mod folders;
mod images;
#[cfg(test)]
mod images_tests;
mod interrupted;
mod jobs;
#[cfg(test)]
mod loop_tests;
mod model;
mod outputs;
mod partial;
mod paths;
mod plan;
#[cfg(test)]
mod project_tests;
mod projects;
mod queue;
#[cfg(test)]
mod queue_tests;
mod repeat;
mod results;
mod retry;
mod room;
mod runloop;
mod salty;
mod sent;
mod settings;
#[cfg(test)]
mod settings_tests;
mod size;
#[cfg(test)]
mod solid_tests;
mod stream;
mod title;
mod tools;
mod turns;
mod work;
#[cfg(test)]
mod writing_tests;

use std::net::SocketAddr;
use std::path::PathBuf;

use clap::Parser;

#[derive(Parser)]
#[command(name = "basalt-agent", version, about = "The agent that runs beside Basalt Desktop")]
struct Cli {
    /// The data folder (default: ~/.local/share/basalt-agent, ~/Library/Application Support/Basalt/Agent, or %LOCALAPPDATA%\Basalt\Agent).
    #[arg(long)]
    data_dir: Option<PathBuf>,
    /// Where chat files are kept (default: chats/ in the data folder).
    #[arg(long)]
    chats_dir: Option<PathBuf>,
    /// This computer's name, as the model is told it.
    #[arg(long)]
    name: Option<String>,
    /// Stop when standard input closes, so the agent never outlives the app that started it.
    #[arg(long)]
    stop_with_stdin: bool,
}

fn main() {
    let cli = Cli::parse();
    basalt_common::fetch::install_tls_provider();
    let rt = tokio::runtime::Runtime::new().expect("runtime");
    let result = rt.block_on(serve(cli));
    leave(rt);
    if let Err(e) = result {
        eprintln!("basalt-agent: error: {e}");
        std::process::exit(1);
    }
}

/// How long the runtime may finish what it is doing when the agent leaves.
const LEAVE_GRACE: std::time::Duration = std::time::Duration::from_millis(250);

/// Drop the runtime without waiting for a blocking task to return. Dropping it waits for all of them, and a command's
/// output pipe that a leftover child still holds keeps one blocked until the child ends. The replies have finished
/// their final save by now (`App::shutdown`), and a task that is mid-write gets the grace to complete it.
fn leave(rt: tokio::runtime::Runtime) {
    rt.shutdown_timeout(LEAVE_GRACE);
}

async fn serve(cli: Cli) -> Result<(), String> {
    let paths = paths::Paths::new(cli.data_dir.unwrap_or_else(paths::default_root), cli.chats_dir);
    let token = basalt_common::util::random_token();
    basalt_common::util::write_private(&paths.token(), token.as_bytes())?;
    let name = cli.name.unwrap_or_else(|| "this computer".into());
    let app = app::App::new(paths.clone(), name, token)?;
    let listener =
        tokio::net::TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0))).await.map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    // the one line the app waits for: where to connect, and where the token is
    println!("{}", serde_json::json!({"agent_port": port, "token_file": paths.token()}));
    let server = axum::serve(listener, api::router(app.clone()));
    let stdin_closed = async move {
        if cli.stop_with_stdin {
            // A blocking runtime task would hold up exit on SIGTERM while the parent still has the pipe.
            let (tx, rx) = tokio::sync::oneshot::channel();
            std::thread::spawn(move || {
                let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
                let _ = tx.send(());
            });
            let _ = rx.await;
        } else {
            std::future::pending::<()>().await;
        }
    };
    let signal = async {
        #[cfg(unix)]
        {
            let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("signal");
            tokio::select! { _ = tokio::signal::ctrl_c() => {}, _ = term.recv() => {} }
        }
        #[cfg(not(unix))]
        let _ = tokio::signal::ctrl_c().await;
    };
    let result = tokio::select! {
        r = server => r.map_err(|e| e.to_string()),
        _ = signal => Ok(()),
        _ = stdin_closed => Ok(()),
    };
    app.shutdown().await;
    result
}

#[cfg(test)]
mod tests {
    #[test]
    fn leaving_does_not_wait_for_a_blocked_task() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        rt.block_on(async {
            tokio::task::spawn_blocking(move || {
                let _ = rx.recv();
            });
            tokio::task::yield_now().await;
        });
        let t = std::time::Instant::now();
        super::leave(rt);
        let took = t.elapsed();
        drop(tx);
        assert!(took < std::time::Duration::from_secs(2), "left after {took:?}");
    }
}

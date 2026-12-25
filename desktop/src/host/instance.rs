//! One Basalt per data folder. The first one holds a lock on a file in the folder and listens on the loopback; a second
//! start asks it to come to the front and exits. Two apps over one folder would share a Manager, and closing either
//! would stop the engine under the other.
//!
//! The lock belongs to the process: when it ends, however it ends, the OS releases it, so a crash leaves nothing
//! behind. A start while the other is still shutting down (the updater's restart, a quick reopen) waits for the lock.
use std::{
    fs::{self, File, OpenOptions, TryLockError},
    io::{self, BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    path::Path,
    sync::mpsc,
    time::{Duration, Instant},
};

const LOCK: &str = "instance.lock";
/// Where the open app says how to reach it. Separate from the lock: Windows refuses reads of a locked file.
const INFO: &str = "instance.json";
/// How long a start waits for an app that is closing before it gives up.
const CLOSING: Duration = Duration::from_secs(30);
/// How long the open app has to bring its window forward.
const ANSWER: Duration = Duration::from_secs(2);

/// A request from a second start, answered once the window is in front.
pub struct Raise(mpsc::Sender<()>);
impl Raise {
    pub fn done(self) {
        let _ = self.0.send(());
    }
}

/// Keeps the claim on the data folder for as long as it lives.
pub struct Guard(#[allow(dead_code)] File);

pub enum Claim {
    /// This is the only app on the folder. `raises` carries the later starts that want the window.
    Mine { guard: Guard, raises: async_channel::Receiver<Raise> },
    /// Another app has the folder and has brought its window forward.
    Taken,
    /// Another app has the folder and neither answered nor ended.
    Stuck,
    /// The lock could not be made (a read-only folder, a file system without locks). The app starts without it.
    Unchecked(io::Error),
}

pub fn claim(dir: &Path) -> Claim {
    claim_within(dir, CLOSING)
}

fn claim_within(dir: &Path, patience: Duration) -> Claim {
    let file = match fs::create_dir_all(dir)
        .and_then(|()| OpenOptions::new().create(true).truncate(false).write(true).open(dir.join(LOCK)))
    {
        Ok(file) => file,
        Err(e) => return Claim::Unchecked(e),
    };
    let until = Instant::now() + patience;
    loop {
        match file.try_lock() {
            Ok(()) => {
                return match announce(dir) {
                    Ok(raises) => Claim::Mine { guard: Guard(file), raises },
                    Err(e) => Claim::Unchecked(e),
                };
            }
            Err(TryLockError::WouldBlock) if ask(dir) => return Claim::Taken,
            Err(TryLockError::WouldBlock) if Instant::now() < until => std::thread::sleep(Duration::from_millis(200)),
            Err(TryLockError::WouldBlock) => return Claim::Stuck,
            Err(TryLockError::Error(e)) => return Claim::Unchecked(e),
        }
    }
}

/// Listen for later starts and say where.
fn announce(dir: &Path) -> io::Result<async_channel::Receiver<Raise>> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let token = format!("{:032x}", rand::random::<u128>());
    let info = serde_json::json!({"pid":std::process::id(),"port":listener.local_addr()?.port(),"token":token});
    let part = dir.join(format!("{INFO}.part"));
    fs::write(&part, info.to_string())?;
    fs::rename(&part, dir.join(INFO))?;
    let (tx, rx) = async_channel::unbounded();
    std::thread::Builder::new().name("instance".into()).spawn(move || {
        for conn in listener.incoming().flatten() {
            let _ = answer(conn, &token, &tx);
        }
    })?;
    Ok(rx)
}

fn answer(mut conn: TcpStream, token: &str, raises: &async_channel::Sender<Raise>) -> io::Result<()> {
    conn.set_read_timeout(Some(Duration::from_secs(1)))?;
    conn.set_write_timeout(Some(Duration::from_secs(1)))?;
    let mut line = String::new();
    BufReader::new((&conn).take(256)).read_line(&mut line)?;
    if line.trim_end() != format!("raise {token}") {
        return Ok(());
    }
    let (done, wait) = mpsc::channel();
    // a window that is gone or does not answer in time is a closing app: the new start waits for the lock
    let reply = match raises.send_blocking(Raise(done)) {
        Err(_) => "closing",
        Ok(()) if wait.recv_timeout(ANSWER).is_ok() => "ok",
        Ok(()) => "busy",
    };
    writeln!(conn, "{reply}")
}

/// Ask the app that holds the folder to come forward. True when it did.
fn ask(dir: &Path) -> bool {
    let reached = || -> Option<bool> {
        let info: serde_json::Value = serde_json::from_slice(&fs::read(dir.join(INFO)).ok()?).ok()?;
        let port = u16::try_from(info["port"].as_u64()?).ok()?;
        let mut conn = TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, port)), ANSWER).ok()?;
        conn.set_read_timeout(Some(ANSWER * 2)).ok()?;
        conn.set_write_timeout(Some(ANSWER)).ok()?;
        // this start was just made by the person, so Windows lets it hand the foreground to the app that is open
        allow_foreground(info["pid"].as_u64()? as u32);
        writeln!(conn, "raise {}", info["token"].as_str()?).ok()?;
        let mut reply = String::new();
        BufReader::new(conn).read_line(&mut reply).ok()?;
        Some(reply.trim_end() == "ok")
    };
    reached() == Some(true)
}

#[cfg(windows)]
fn allow_foreground(pid: u32) {
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(pid) };
}
#[cfg(not(windows))]
fn allow_foreground(_pid: u32) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn mine(dir: &Path) -> (Guard, async_channel::Receiver<Raise>) {
        match claim_within(dir, Duration::ZERO) {
            Claim::Mine { guard, raises } => (guard, raises),
            _ => panic!("the folder was not free"),
        }
    }
    /// A window that answers every raise, counting them.
    fn window(raises: async_channel::Receiver<Raise>) -> std::thread::JoinHandle<usize> {
        std::thread::spawn(move || {
            let mut n = 0;
            while let Ok(raise) = raises.recv_blocking() {
                n += 1;
                raise.done();
            }
            n
        })
    }

    #[test]
    fn a_second_start_brings_the_open_window_forward_and_does_not_take_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let (guard, raises) = mine(dir.path());
        let open = window(raises);
        assert!(matches!(claim_within(dir.path(), Duration::from_secs(5)), Claim::Taken));
        assert!(matches!(claim_within(dir.path(), Duration::from_secs(5)), Claim::Taken));
        // the folder is still the first one's
        assert!(matches!(claim_within(dir.path(), Duration::ZERO), Claim::Taken));
        drop(guard);
        drop(open);
    }

    #[test]
    fn two_data_folders_are_two_apps() {
        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let _first = mine(a.path());
        let _second = mine(b.path());
    }

    #[test]
    fn what_a_crashed_app_left_behind_does_not_hold_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        // its lock file, and the address of a window nobody listens at now
        let gone = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap().local_addr().unwrap().port();
        fs::write(dir.path().join(LOCK), "").unwrap();
        fs::write(dir.path().join(INFO), format!(r#"{{"pid":1,"port":{gone},"token":"old"}}"#)).unwrap();
        let (guard, _raises) = mine(dir.path());
        drop(guard);
        // unreadable leftovers too. A process another test forks may hold the lock for an instant, so this one waits.
        fs::write(dir.path().join(INFO), "{").unwrap();
        assert!(matches!(claim_within(dir.path(), Duration::from_secs(20)), Claim::Mine { .. }));
    }

    #[test]
    fn a_start_while_the_other_app_closes_waits_for_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let (guard, raises) = mine(dir.path());
        // the window is gone, the app is still shutting down: it says so and the new start keeps trying
        drop(raises);
        assert!(matches!(claim_within(dir.path(), Duration::from_millis(300)), Claim::Stuck));
        let closing = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(600));
            drop(guard);
        });
        assert!(matches!(claim_within(dir.path(), Duration::from_secs(10)), Claim::Mine { .. }));
        closing.join().unwrap();
    }

    #[test]
    fn an_app_that_does_not_answer_is_waited_for_not_taken_over() {
        let dir = tempfile::tempdir().unwrap();
        // its window never answers (the thread is busy)
        let (_guard, _raises) = mine(dir.path());
        assert!(matches!(claim_within(dir.path(), Duration::ZERO), Claim::Stuck));
    }

    #[test]
    fn a_request_without_the_token_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let (_guard, raises) = mine(dir.path());
        let info: serde_json::Value = serde_json::from_slice(&fs::read(dir.path().join(INFO)).unwrap()).unwrap();
        let port = info["port"].as_u64().unwrap() as u16;
        let mut conn = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        writeln!(conn, "raise wrong").unwrap();
        conn.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        let mut reply = String::new();
        BufReader::new(conn).read_line(&mut reply).unwrap();
        assert!(reply.is_empty());
        assert!(raises.is_empty());
    }
}

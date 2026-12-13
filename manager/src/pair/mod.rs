//! Pairing codes and SPAKE2 sessions: a code lasts 10 minutes, works once and dies after 5 attempts.
pub mod spake;

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const CODE_LIFE: Duration = Duration::from_secs(600);
const SESSION_LIFE: Duration = Duration::from_secs(60);
pub const MAX_ATTEMPTS: u32 = 5;

struct Code {
    code: String,
    made: Instant,
    attempts: u32,
}

struct Session {
    ke: [u8; 32],
    name: String,
    made: Instant,
}

#[derive(Default)]
pub struct Pairing {
    code: Mutex<Option<Code>>,
    sessions: Mutex<HashMap<String, Session>>,
}

pub struct Started {
    pub session: String,
    pub y_msg: [u8; 32],
    pub confirm: [u8; 32],
}

impl Pairing {
    /// A new code; it replaces any earlier one.
    pub fn new_code(&self) -> (String, u64) {
        let code = spake::new_code();
        *self.code.lock().unwrap() = Some(Code { code: code.clone(), made: Instant::now(), attempts: 0 });
        (code, CODE_LIFE.as_secs())
    }

    /// The code that is open now with the seconds it has left, or a new one when none is open, it expired or it ran
    /// out of tries.
    pub fn current_code(&self) -> (String, u64) {
        {
            let slot = self.code.lock().unwrap();
            if let Some(c) = slot.as_ref() {
                let age = c.made.elapsed();
                if age < CODE_LIFE && c.attempts < MAX_ATTEMPTS {
                    return (c.code.clone(), (CODE_LIFE - age).as_secs());
                }
            }
        }
        self.new_code()
    }

    /// The first message: counts an attempt, answers Y and the server's confirmation bound to `fingerprint`.
    pub fn start(&self, x_msg: &[u8], name: &str, fingerprint: &[u8; 32]) -> Result<Started, String> {
        let code = {
            let mut slot = self.code.lock().unwrap();
            let c = slot.as_mut().ok_or("no pairing code is open: run `basalt-manager pair` on the machine")?;
            if c.made.elapsed() > CODE_LIFE || c.attempts >= MAX_ATTEMPTS {
                *slot = None;
                return Err(
                    "the pairing code expired or had too many tries: run `basalt-manager pair` for a new one".into()
                );
            }
            c.attempts += 1;
            c.code.clone()
        };
        let server = spake::server_respond(&code, x_msg, spake::random_scalar()).ok_or("X is not a valid point")?;
        let session = basalt_common::util::random_token();
        let confirm = spake::confirm(&server.ke, "server", fingerprint);
        let mut sessions = self.sessions.lock().unwrap();
        sessions.retain(|_, s| s.made.elapsed() < SESSION_LIFE);
        sessions.insert(session.clone(), Session { ke: server.ke, name: name.to_string(), made: Instant::now() });
        Ok(Started { session, y_msg: server.y_msg, confirm })
    }

    /// The app's confirmation. On success the code is spent and the device name is returned.
    pub fn finish(&self, session: &str, confirm: &[u8], fingerprint: &[u8; 32]) -> Result<String, String> {
        let s = self.sessions.lock().unwrap().remove(session).ok_or("unknown or expired pairing session")?;
        if s.made.elapsed() > SESSION_LIFE {
            return Err("the pairing session expired: start again".into());
        }
        if !spake::confirm_matches(&s.ke, "client", fingerprint, confirm) {
            return Err("wrong code, or the connection does not reach this machine directly".into());
        }
        *self.code.lock().unwrap() = None;
        Ok(s.name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(p: &Pairing, code: &str, fp: &[u8; 32]) -> Result<String, String> {
        let x = spake::random_scalar();
        let started = p.start(&spake::client_message(code, x), "laptop", fp)?;
        let ke = spake::client_key(code, x, &started.y_msg).unwrap();
        if !spake::confirm_matches(&ke, "server", fp, &started.confirm) {
            return Err("server confirm".into());
        }
        p.finish(&started.session, &spake::confirm(&ke, "client", fp), fp)
    }

    #[test]
    fn pairs_once_with_the_right_code() {
        let p = Pairing::default();
        let fp = spake::fingerprint(b"c");
        let (code, _) = p.new_code();
        assert_eq!(run(&p, &code, &fp).unwrap(), "laptop");
        assert!(run(&p, &code, &fp).unwrap_err().contains("no pairing code"));
    }

    #[test]
    fn the_current_code_is_kept_until_it_is_spent() {
        let p = Pairing::default();
        let (a, _) = p.current_code();
        assert_eq!(p.current_code().0, a);
        let (b, _) = p.new_code();
        assert_eq!(p.current_code().0, b);
        let fp = [7u8; 32];
        for _ in 0..MAX_ATTEMPTS {
            let _ = run(&p, "WRONGCODE", &fp);
        }
        assert_ne!(p.current_code().0, b);
    }

    #[test]
    fn five_wrong_tries_kill_the_code() {
        let p = Pairing::default();
        let fp = spake::fingerprint(b"c");
        let (code, _) = p.new_code();
        let first = if code.starts_with('2') { "3" } else { "2" };
        let wrong = format!("{first}{}", &code[1..]);
        for _ in 0..MAX_ATTEMPTS {
            assert!(run(&p, &wrong, &fp).is_err());
        }
        assert!(run(&p, &code, &fp).unwrap_err().contains("too many tries"));
    }
}

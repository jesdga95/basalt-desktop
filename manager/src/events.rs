//! The event hub behind the WebSocket stream: every event is one JSON object with a `type`, sent to every client.
//! The newest log lines are kept so a client that connects late sees them.
use std::collections::VecDeque;
use std::sync::Mutex;

use serde_json::{json, Value};
use tokio::sync::broadcast;

const LOG_KEEP: usize = 2000;

pub struct Hub {
    tx: broadcast::Sender<Value>,
    logs: Mutex<(u64, VecDeque<Value>)>,
    last_state: Mutex<Option<Value>>,
}

impl Default for Hub {
    fn default() -> Self {
        Hub { tx: broadcast::channel(1024).0, logs: Mutex::new((0, VecDeque::new())), last_state: Mutex::new(None) }
    }
}

impl Hub {
    pub fn send(&self, event: Value) {
        if event["type"] == "state" {
            *self.last_state.lock().unwrap() = Some(event.clone());
        }
        let _ = self.tx.send(event);
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Value> {
        self.tx.subscribe()
    }

    /// A log line from `source` ("engine" or "manager").
    pub fn log(&self, source: &str, text: &str) {
        let line = {
            let mut g = self.logs.lock().unwrap();
            g.0 += 1;
            let line = json!({"id": g.0, "source": source, "text": text});
            g.1.push_back(line.clone());
            if g.1.len() > LOG_KEEP {
                g.1.pop_front();
            }
            line
        };
        let _ = self.tx.send(json!({"type": "log", "lines": [line]}));
    }

    pub fn recent_logs(&self, n: usize) -> Vec<Value> {
        let g = self.logs.lock().unwrap();
        g.1.iter().skip(g.1.len().saturating_sub(n)).cloned().collect()
    }

    pub fn last_state(&self) -> Option<Value> {
        self.last_state.lock().unwrap().clone()
    }

    pub fn clear_state(&self) {
        *self.last_state.lock().unwrap() = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn logs_are_kept_and_broadcast() {
        let hub = Hub::default();
        let mut rx = hub.subscribe();
        hub.log("engine", "loaded");
        let ev = rx.recv().await.unwrap();
        assert_eq!(ev["lines"][0]["text"], "loaded");
        for i in 0..LOG_KEEP + 5 {
            hub.log("manager", &i.to_string());
        }
        let recent = hub.recent_logs(3);
        assert_eq!(recent.len(), 3);
        assert_eq!(recent[2]["text"], (LOG_KEEP + 4).to_string());
    }
}

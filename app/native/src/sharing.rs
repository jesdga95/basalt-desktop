use crate::state::*;
use serde_json::{Value as V, json};

const ROUTE: &str = "/m/v1/share";

pub fn mask(key: &str) -> String {
    "•".repeat(key.chars().count().min(32))
}
pub fn base(address: &str, port: u64) -> String {
    format!("http://{address}:{port}")
}
pub fn examples(url: &str, model: &str, key: Option<&str>) -> [(&'static str, String); 3] {
    let token = key.filter(|k| !k.is_empty()).unwrap_or("none");
    let python = format!(
        "from openai import OpenAI\nclient = OpenAI(base_url={}, api_key={})\nclient.chat.completions.create(model={}, messages=[{{\"role\": \"user\", \"content\": \"Hi\"}}])",
        json!(format!("{url}/v1")),
        json!(token),
        json!(model)
    );
    let mut web = format!("URL: {url}/v1");
    if let Some(k) = key {
        web.push_str(&format!("\nKey: {k}"))
    }
    [
        ("Claude Code", format!("ANTHROPIC_BASE_URL={url} ANTHROPIC_API_KEY={token} claude")),
        ("OpenAI Python SDK", python),
        ("Open WebUI", web),
    ]
}

impl State {
    pub fn share_saving(&self) -> Option<&str> {
        self.data("share-saving").as_str()
    }
    pub fn sharing(&self) -> &V {
        self.data(ROUTE)
    }
    pub(crate) fn reset_share_view(&mut self) {
        for key in [ROUTE, "share-visible", "share-examples", "share-more"] {
            self.cache.remove(key);
        }
    }
    pub(crate) fn refresh_share(&mut self) {
        if self.share_saving().is_some() {
            return;
        }
        let rev = self.data("share-rev").as_u64().unwrap_or_default() + 1;
        self.cache.insert("share-rev".into(), json!(rev));
        self.get(ROUTE, move |s, v| {
            if s.page == Page::Settings && s.data("share-rev") == rev {
                s.cache.remove("share-visible");
                s.cache.insert(ROUTE.into(), v);
            }
        });
    }
    pub fn share_port(&mut self) {
        if self.sharing()["share_api"] != true || self.share_saving().is_some() {
            return;
        }
        self.fields.insert("share-port", self.sharing()["share_port"].to_string());
        self.focus = Some("share-port");
        self.modal = Some("share-port".into());
        self.error.clear();
    }
    pub fn save_share_port(&mut self) {
        if self.modal.as_deref() != Some("share-port") || self.sharing()["share_api"] != true {
            return;
        }
        let Ok(n @ 1024..=65535) = self.field("share-port").trim().parse::<u32>() else {
            self.error = "Enter a port from 1024 to 65535.".into();
            return;
        };
        self.update_share_port(n);
    }
    pub(crate) fn update_share_port(&mut self, n: u32) {
        if self.sharing()["share_api"] != true || !(1024..=65535).contains(&n) {
            return;
        }
        if self.data("/m/v1/settings")["port"] == n {
            self.error = "The Manager already uses that port.".into();
            return;
        }
        self.write_share("share_port", json!(["PATCH",ROUTE,{"share_port":n}]))
    }
    pub fn toggle_share(&mut self, key: &str) {
        if key != "share_api" && !(key == "share_key" && self.sharing()["share_api"] == true) {
            return;
        }
        let Some(on) = self.sharing()[key].as_bool() else { return };
        self.write_share(key, json!(["PATCH",ROUTE,{(key):!on}]))
    }
    pub fn ask_regenerate(&mut self) {
        if self.sharing()["share_api"] == true && self.sharing()["share_key"] == true && self.share_saving().is_none() {
            self.cache.insert("regen-rev".into(), self.data("share-rev").clone());
            self.modal = Some("share-regenerate".into());
        }
    }
    pub fn regenerate_share_key(&mut self) {
        if self.modal.as_deref() != Some("share-regenerate")
            || self.sharing()["share_key"] != true
            || self.sharing()["share_api"] != true
            || self.data("regen-rev") != self.data("share-rev")
        {
            return;
        }
        self.write_share("regenerate", json!(["POST", "/m/v1/share/key"]));
    }
    fn write_share(&mut self, key: &str, args: V) {
        if self.page != Page::Settings || self.share_saving().is_some() {
            return;
        }
        let modal = self.modal.clone();
        let rev = self.data("share-rev").as_u64().unwrap_or_default() + 1;
        self.cache.insert("share-rev".into(), json!(rev));
        self.cache.insert("share-saving".into(), json!(key));
        self.cache.remove("share-visible");
        self.error.clear();
        self.request("manager:request", args, move |s, r| {
            s.cache.remove("share-saving");
            match r {
                Ok(v) => {
                    if s.page == Page::Settings {
                        s.cache.insert(ROUTE.into(), v);
                        if s.modal == modal {
                            s.modal = None
                        }
                        if modal.as_deref() == Some("share-regenerate") {
                            s.notice = "Made a new key. Paste it into the apps that use this server.".into()
                        }
                    }
                    s.get("/m/v1/server", |s, v| s.server = v);
                }
                Err(e) => {
                    s.error = e;
                    if s.page == Page::Settings {
                        s.refresh_share()
                    }
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> State {
        let mut s = State::default();
        s.page = Page::Settings;
        s.cache.insert(ROUTE.into(), json!({"share_api":true,"share_port":8000,"share_key":true}));
        s.cache.insert("/m/v1/settings".into(), json!({"port":5555}));
        s
    }
    #[test]
    fn toggles_wait_for_confirmation_and_clear_the_pending_switch_on_failure() {
        let mut s = fixture();
        s.toggle_share("share_key");
        s.toggle_share("share_key");
        s.toggle_share("share_api");
        assert_eq!(s.outbox.len(), 1);
        assert_eq!(s.share_saving(), Some("share_key"));
        assert_eq!(s.sharing()["share_key"], true);
        s.receive(json!({"id":1,"reply":{"ok":true,"value":{"share_api":true,"share_key":false}}}));
        assert_eq!(s.share_saving(), None);
        assert_eq!(s.sharing()["share_key"], false);
        s.toggle_share("share_api");
        assert_eq!(s.share_saving(), Some("share_api"));
        let id = s.outbox.last().unwrap()["id"].clone();
        s.receive(json!({"id":id,"reply":{"ok":false,"error":"Server unavailable"}}));
        assert_eq!(s.share_saving(), None);
        assert_eq!(s.sharing()["share_api"], true);
        assert_eq!(s.error, "Server unavailable");
    }

    #[test]
    fn only_valid_ports_send_one_patch_and_reject_stale_reads() {
        let mut s = fixture();
        s.refresh_share();
        s.share_port();
        for v in ["-1", "1023", "5555", "65536"] {
            s.fields.insert("share-port", v.into());
            s.save_share_port();
        }
        assert_eq!(s.outbox.len(), 1);
        s.fields.insert("share-port", "65535".into());
        s.save_share_port();
        s.save_share_port();
        assert_eq!(s.outbox.len(), 2);
        assert_eq!(s.outbox[1]["args"], json!(["PATCH",ROUTE,{"share_port":65535}]));
        s.receive(json!({"id":2,"reply":{"ok":true,"value":{"share_port":65535}}}));
        s.receive(json!({"id":1,"reply":{"ok":true,"value":{"share_port":8000}}}));
        assert_eq!(s.sharing()["share_port"], 65535);
    }
    #[test]
    fn key_rotation_requires_confirmation_and_remasks_the_result() {
        let mut s = fixture();
        s.cache.insert("share-visible".into(), json!(true));
        s.regenerate_share_key();
        s.ask_regenerate();
        assert!(s.outbox.is_empty());
        s.regenerate_share_key();
        s.regenerate_share_key();
        assert_eq!(s.outbox.len(), 1);
        assert_eq!(s.outbox[0]["args"], json!(["POST", "/m/v1/share/key"]));
        assert!(s.data("share-visible").is_null());
        s.go(Page::Chat);
        s.receive(json!({"id":1,"reply":{"ok":true,"value":{"key":"fixture"}}}));
        assert!(s.sharing().is_null());
    }
    #[test]
    fn snippets_distinguish_clients_and_hide_keys() {
        let url = base("127.0.0.1", 8080);
        let bare = examples(&url, "tiny", None);
        assert!(bare[0].1.contains("8080 ANTHROPIC_API_KEY=none"));
        assert!(!bare[2].1.contains("Key:"));
        let shown = examples(&url, "a\"b", Some(&mask("example")));
        assert!(shown[1].1.contains("a\\\"b"));
        assert!(shown.iter().all(|(_, body)| !body.contains("example") && body.contains("•••")));
    }
}

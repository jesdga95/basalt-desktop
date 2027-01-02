//! How much of a reply's work the chat shows. A choice counts for the reply it was made on and for the ones after it;
//! earlier replies stay as they are, so nothing moves above the one that is read.
use crate::state::*;
use serde_json::json;

/// The steps of a reply, and what the model thought before and between them.
pub const STEPS: &str = "steps";
pub const THINKING: &str = "thinking";

/// Where it is kept whether `what` of the reply `key` is open. The steps are the reply's own drawer.
pub fn part(key: &str, what: &str) -> String {
    if what == STEPS { key.to_owned() } else { format!("{key}/{what}") }
}
fn choice(what: &str) -> String {
    format!("{what}_open")
}
impl State {
    pub fn show_work(&mut self, key: &str, what: &'static str, open: bool) {
        if what == STEPS {
            // the parts that were opened or closed by themselves go with the rest again
            let parts = format!("{key}/run/");
            self.cache.retain(|k, _| !k.starts_with(&parts));
        }
        self.cache.insert(part(key, what), json!(open));
        self.store_choice(&choice(what), json!(open));
    }
    /// A reply that starts opens as the last choice was.
    pub fn begin_work(&mut self, key: &str) {
        for what in [STEPS, THINKING] {
            let key = part(key, what);
            if self.data(&key).is_null() {
                let open = *self.choice(&choice(what)) == true;
                self.cache.insert(key, json!(open));
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_choice_holds_for_the_next_reply_and_leaves_earlier_ones() {
        let mut s = State::default();
        s.begin_work("a");
        assert_eq!((s.data("a"), s.data("a/thinking")), (&json!(false), &json!(false)));
        s.cache.insert("b/run/2".into(), json!(false));
        s.show_work("b", STEPS, true);
        assert!(s.data("b/run/2").is_null());
        s.begin_work("c");
        assert_eq!((s.data("a"), s.data("b"), s.data("c")), (&json!(false), &json!(true), &json!(true)));
        assert_eq!(s.data("c/thinking"), false);
        s.show_work("c", THINKING, true);
        s.begin_work("d");
        s.begin_work("a");
        assert_eq!((s.data("d/thinking"), s.data("a")), (&json!(true), &json!(false)));
    }
}

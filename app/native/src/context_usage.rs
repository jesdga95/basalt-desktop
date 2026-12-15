use crate::state::*;

#[derive(Clone, Copy)]
pub struct Usage {
    pub used: u64,
    pub counted: bool,
    pub context: u64,
    pub compact_at: f64,
}
impl Usage {
    pub fn fraction(self) -> f64 {
        (self.used as f64 / (self.context as f64 * self.compact_at)).min(1.)
    }
    pub fn description(self) -> String {
        format!("{}{} of {} tokens", if self.counted { "" } else { "About " }, self.used, self.context)
    }
    pub fn detail(self) -> String {
        format!(
            "Past {:.0} tokens ({:.0}%), the agent shortens old tool results to make room. The ring shows the way to that point.",
            self.context as f64 * self.compact_at,
            100. * self.compact_at
        )
    }
}
impl State {
    pub fn context_usage(&self, salty: bool) -> Option<Usage> {
        let turns = &self.conv(salty).turns;
        let context = self.frame["engine"]["max_context"].as_u64()?;
        let compact_at = self.data("/a/v1/hello")["compact_at"].as_f64()?;
        if turns.is_empty() || context == 0 || compact_at <= 0. || compact_at > 1. {
            return None;
        }
        let usage = turns.iter().rev().find(|t| t["usage"].is_object()).map(|t| &t["usage"]);
        let count = usage.map_or(0, |u| {
            u["prompt"].as_u64().unwrap_or_default().saturating_add(u["completion"].as_u64().unwrap_or_default())
        });
        let used = if count > 0 {
            count
        } else {
            turns
                .iter()
                .flat_map(|t| [text(&t["content"]), text(&t["reasoning"])])
                .map(|v| v.encode_utf16().count() as u64)
                .sum::<u64>()
                .div_ceil(4)
        };
        Some(Usage { used, context, compact_at, counted: count > 0 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn context_uses_the_last_reported_usage_and_agent_threshold() {
        let mut s = State::default();
        s.frame = json!({"engine":{"max_context":100}});
        s.chat.turns = vec![json!({"content":"abcd","reasoning":"x"})];
        assert!(s.context_usage(false).is_none());
        s.cache.insert("/a/v1/hello".into(), json!({"compact_at":0.8}));
        let estimate = s.context_usage(false).unwrap();
        assert!(!estimate.counted);
        assert_eq!(estimate.used, 2);
        assert!(s.context_usage(true).is_none());
        s.chat.turns.extend([json!({"usage":{"prompt":36,"completion":4}}), json!({"content":"next"})]);
        assert_eq!(s.context_usage(false).unwrap().fraction(), 0.5);
        s.chat.turns.push(json!({"usage":{"prompt":86,"completion":8}}));
        assert_eq!(s.context_usage(false).unwrap().fraction(), 1.);
    }
}

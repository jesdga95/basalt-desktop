use crate::state::*;

#[derive(Clone, Copy)]
pub struct Usage {
    pub used: u64,
    pub counted: bool,
    pub context: u64,
    pub summarize_at: f64,
}
fn token_count(n: u64) -> String {
    let (unit, suffix, precision) = match n {
        0..1_000 => return n.to_string(),
        1_000..100_000 => (1_000., "k", 1),
        100_000..999_500 => (1_000., "k", 0),
        _ => (1_000_000., "M", 2),
    };
    let digits = format!("{:.*}", precision, n as f64 / unit);
    let compact = if digits.contains('.') { digits.trim_end_matches('0').trim_end_matches('.') } else { &digits };
    format!("{compact}{suffix}")
}

impl Usage {
    pub fn nearly_full(self) -> bool {
        self.counted && self.used >= self.context - self.context / 10
    }

    pub fn fraction(self) -> f64 {
        (self.used as f64 / (self.context as f64 * self.summarize_at)).min(1.)
    }
    pub fn description(self) -> String {
        format!(
            "{}{} of {} tokens",
            if self.counted { "" } else { "About " },
            token_count(self.used),
            token_count(self.context)
        )
    }
    pub fn detail(self) -> String {
        format!(
            "Past {} tokens ({:.0}%), the agent summarizes the older messages to make room. The ring shows the way to that point.",
            token_count((self.context as f64 * self.summarize_at).round() as u64),
            100. * self.summarize_at
        )
    }
}
impl State {
    pub fn context_usage(&self, salty: bool) -> Option<Usage> {
        let turns = &self.conv(salty).turns;
        let context = self.frame["engine"]["max_context"].as_u64()?;
        let summarize_at = self.data("/a/v1/hello")["summarize_at"].as_f64()?;
        if turns.is_empty() || context == 0 || summarize_at <= 0. || summarize_at > 1. {
            return None;
        }
        // Earlier turns remain readable in the transcript. The Agent sends only the latest summary,
        // the original question for a mid-turn summary, and the turns after the marker.
        let start = turns.iter().rposition(|t| t["role"] == "summary").unwrap_or_default();
        let active = &turns[start..];
        let usage = active.iter().rev().find(|t| t["usage"].is_object()).map(|t| &t["usage"]);
        let count = usage.map_or(0, |u| {
            u["prompt"].as_u64().unwrap_or_default().saturating_add(u["completion"].as_u64().unwrap_or_default())
        });
        let used = if count > 0 {
            count
        } else {
            let question =
                (active[0]["mid"] == true).then(|| turns[..start].iter().rev().find(|t| t["role"] == "user")).flatten();
            active
                .iter()
                .chain(question)
                .flat_map(|t| [text(&t["content"]), text(&t["reasoning"])])
                .map(|v| v.encode_utf16().count() as u64)
                .sum::<u64>()
                .div_ceil(4)
        };
        Some(Usage { used, context, summarize_at, counted: count > 0 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn compact_tooltip_preserves_the_exact_ring_fraction() {
        let usage = Usage { used: 6_222, counted: true, context: 1_048_576, summarize_at: 0.85 };
        assert_eq!(usage.description(), "6.2k of 1.05M tokens");
        assert!(!usage.nearly_full());
        assert!(Usage { used: 8184, context: 8192, ..usage }.nearly_full());
        assert!(!Usage { used: 8184, context: 8192, counted: false, ..usage }.nearly_full());
        assert!(usage.detail().starts_with("Past 891k tokens (85%),"));
        assert_eq!(usage.fraction(), 6_222. / (1_048_576. * 0.85));
        assert_eq!(Usage { counted: false, ..usage }.description(), "About 6.2k of 1.05M tokens");
        for (n, expected) in [
            (0, "0"),
            (999, "999"),
            (1_000, "1k"),
            (700_000, "700k"),
            (999_499, "999k"),
            (999_500, "1M"),
            (1_000_000, "1M"),
            (1_500_000, "1.5M"),
        ] {
            assert_eq!(token_count(n), expected);
        }
    }

    #[test]
    fn a_summary_replaces_old_counts_and_keeps_a_mid_turn_question() {
        let mut s = State::default();
        s.frame = json!({"engine":{"max_context":100}});
        s.cache.insert("/a/v1/hello".into(), json!({"summarize_at":0.8}));
        s.chat.turns = vec![
            json!({"role":"summary","content":"older"}),
            json!({"role":"user","content":"question"}),
            json!({"role":"assistant","usage":{"prompt":95,"completion":4}}),
            json!({"role":"summary","content":"abcd","mid":true}),
            json!({"role":"tool","content":"efgh"}),
        ];
        let usage = s.context_usage(false).unwrap();
        assert!(!usage.counted && !usage.nearly_full());
        assert_eq!(usage.used, 4);
        s.chat.turns[3]["mid"] = json!(false);
        assert_eq!(s.context_usage(false).unwrap().used, 2);
        s.chat.turns.push(json!({"role":"assistant","usage":{"prompt":24,"completion":6}}));
        assert_eq!(s.context_usage(false).unwrap().used, 30);
    }

    #[test]
    fn context_uses_the_last_reported_usage_and_agent_threshold() {
        let mut s = State::default();
        s.frame = json!({"engine":{"max_context":100}});
        s.chat.turns = vec![json!({"content":"abcd","reasoning":"x"})];
        assert!(s.context_usage(false).is_none());
        s.cache.insert("/a/v1/hello".into(), json!({"summarize_at":0.8}));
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

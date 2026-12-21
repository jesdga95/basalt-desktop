//! The context a model entry is written with: the longest the engine's plan starts with the entry's KV format, at most
//! a limit, rounded down to a power of two. The recommended setup, a model added to the config and the model settings'
//! fix for an entry with no context all take it from here.
use serde_json::Value;

/// The longest context an entry is given without the person asking for more.
pub const CEILING: u64 = 262144;

/// The largest power of two at most `n`; 0 for 0.
pub fn floor_pow2(n: u64) -> u64 {
    if n == 0 {
        0
    } else {
        1 << (63 - n.leading_zeros())
    }
}

/// The longest context the plan's `memory` section starts with `kv` KV (its `largest_context`), at most `limit`,
/// rounded down to a power of two; 0 when the plan names none.
pub fn longest(memory: &Value, kv: &str, limit: u64) -> u64 {
    floor_pow2(memory["largest_context"][kv]["starts"].as_u64().unwrap_or(0).min(limit))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_longest_start_capped_and_rounded_down() {
        assert_eq!(floor_pow2(0), 0);
        assert_eq!(floor_pow2(1), 1);
        assert_eq!(floor_pow2(325632), 262144);
        assert_eq!(floor_pow2(65536), 65536);
        let m = json!({"largest_context": {"int8": {"starts": 722944, "fits": 325632}, "fp16": {"starts": 100000}}});
        assert_eq!(longest(&m, "int8", CEILING), 262144, "the cap");
        assert_eq!(longest(&m, "int8", 1 << 20), 524288, "starts, not fits");
        assert_eq!(longest(&m, "fp16", CEILING), 65536, "its own KV format's");
        assert_eq!(longest(&m, "fp8", CEILING), 0, "a format the plan does not name");
        assert_eq!(longest(&json!({}), "int8", CEILING), 0);
    }
}

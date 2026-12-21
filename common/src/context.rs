//! The context a model entry is written with, from the engine's plan and rounded down to a power of two. A model added
//! to the config, the plan of its row and the model settings' offer for an entry with no context use `fitting`; the
//! recommended setup, whose guide names a context, uses `longest`.
use serde_json::Value;

/// The shortest context worth keeping every weight on the cards for, and the shortest a recommended setup has.
pub const FLOOR_CONTEXT: u64 = 32768;
/// The longest context given to a model that does not stay on the cards.
const SPILL_CONTEXT: u64 = 262144;

/// The largest power of two at most `n`; 0 for 0.
pub fn floor_pow2(n: u64) -> u64 {
    if n == 0 {
        0
    } else {
        1 << (63 - n.leading_zeros())
    }
}

/// The longest context the plan's `memory` section starts with `kv` KV (its `largest_context`), experts in RAM or not,
/// at most `limit`, rounded down to a power of two; 0 when the plan names none.
pub fn longest(memory: &Value, kv: &str, limit: u64) -> u64 {
    capped(memory, kv, "starts", limit)
}

/// The context for an entry that names none: the longest that keeps the whole model on the cards (`fits`), at most the
/// model's `limit`, when that reaches `FLOOR_CONTEXT`; else the longest that starts, at most `SPILL_CONTEXT` too.
/// Rounded down to a power of two; 0 when the plan names none.
pub fn fitting(memory: &Value, kv: &str, limit: u64) -> u64 {
    let fits = capped(memory, kv, "fits", limit);
    if fits >= FLOOR_CONTEXT {
        fits
    } else {
        longest(memory, kv, limit.min(SPILL_CONTEXT))
    }
}

fn capped(memory: &Value, kv: &str, key: &str, limit: u64) -> u64 {
    floor_pow2(memory["largest_context"][kv][key].as_u64().unwrap_or(0).min(limit))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn plan(fits: u64, starts: u64) -> Value {
        json!({"largest_context": {"int8": {"fits": fits, "starts": starts}}})
    }

    #[test]
    fn the_longest_start_capped_and_rounded_down() {
        assert_eq!(floor_pow2(0), 0);
        assert_eq!(floor_pow2(1), 1);
        assert_eq!(floor_pow2(65536), 65536);
        let m = plan(325632, 722944);
        assert_eq!(longest(&m, "int8", 131072), 131072, "the limit");
        assert_eq!(longest(&m, "int8", u64::MAX), 524288, "starts, not fits");
        assert_eq!(longest(&m, "fp8", u64::MAX), 0, "a format the plan does not name");
        assert_eq!(longest(&json!({}), "int8", u64::MAX), 0);
    }

    #[test]
    fn a_new_entry_stays_on_the_cards_when_it_can() {
        let m = 1 << 20;
        assert_eq!(fitting(&plan(300000, m), "int8", m), 262144, "experts stay on the card");
        assert_eq!(fitting(&plan(m, m), "int8", m), m, "a dense model that fits at 1M");
        assert_eq!(fitting(&plan(m, m), "int8", 131072), 131072, "the model's limit");
        assert_eq!(fitting(&plan(32768, m), "int8", m), 32768, "the floor itself");
        assert_eq!(fitting(&plan(32767, m), "int8", m), 262144, "too short on the cards: starts, at most 256K");
        assert_eq!(fitting(&plan(0, 100000), "int8", m), 65536);
        assert_eq!(fitting(&plan(0, m), "int8", 131072), 131072);
        assert_eq!(fitting(&plan(m, m), "fp8", m), 0, "a format the plan does not name");
        assert_eq!(fitting(&json!({}), "int8", m), 0);
    }
}

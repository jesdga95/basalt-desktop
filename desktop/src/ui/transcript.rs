//! Which turns make up each row of a conversation, and what the height of each row depends on. Both are worked out when
//! the state changes, so a scrolled frame reads neither.
use super::*;
use replies::groups;
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    ops::Range,
};

#[derive(Default)]
pub(super) struct Outline {
    /// The state change it was made for.
    made: Option<u64>,
    rows: Vec<Range<usize>>,
    keys: Vec<u64>,
    heights: rows::Heights,
}

/// Text long enough that reading all of it on every token of a reply would cost more than drawing it.
const LONG: usize = 256;

/// Adds what tells `v` from another value. Long text goes in by where it is held, its length and its ends: a turn that
/// arrives again is a new string.
fn mark(v: &V, state: &mut DefaultHasher) {
    match v {
        V::String(s) if s.len() > LONG => {
            let b = s.as_bytes();
            (b.as_ptr() as usize, b.len(), &b[..LONG / 2], &b[b.len() - LONG / 2..]).hash(state)
        }
        V::String(s) => s.hash(state),
        V::Array(items) => {
            items.len().hash(state);
            items.iter().for_each(|v| mark(v, state));
        }
        V::Object(fields) => {
            for (key, v) in fields {
                key.hash(state);
                mark(v, state);
            }
        }
        V::Number(n) => n.hash(state),
        V::Bool(on) => on.hash(state),
        V::Null => 0_u8.hash(state),
    }
}

impl Desktop {
    pub(super) fn transcript(&self, salty: bool, width: f32, cx: &Cx) -> rows::Rows {
        let c = self.s.conv(salty);
        let stream = &self.streams[usize::from(salty)];
        let mut outline = stream.outline.borrow_mut();
        let count = c.turns.len();
        if outline.made != Some(self.changes) || outline.rows.last().is_none_or(|r| r.end != count) {
            tally("outlines", 1);
            outline.made = Some(self.changes);
            outline.rows = groups(&c.turns).collect();
            let chat = (&c.id, c.generation, c.streaming, c.queued.is_some(), c.answering);
            outline.keys = outline
                .rows
                .iter()
                .map(|range| {
                    let mut state = DefaultHasher::new();
                    (chat, range.start, c.edit.filter(|i| range.contains(i))).hash(&mut state);
                    c.turns[range.clone()].iter().for_each(|t| mark(t, &mut state));
                    state.finish()
                })
                .collect();
        }
        let working = c.streaming && c.turns.last().is_some_and(|t| t["role"] == "user");
        // the last answer waits a moment before it shows
        let waiting = count > 0 && stream.waiting(count - 1);
        let last = outline.keys.len();
        let keys = (0..last + usize::from(working)).map(|i| {
            let key = outline.keys.get(i).copied().unwrap_or_default();
            if i + 1 == last { key ^ u64::from(waiting) } else { key }
        });
        let pane = usize::from(salty);
        let build = cx.processor(move |ui: &mut Desktop, i: usize, _, cx| {
            let range = ui.streams[pane].outline.borrow().rows.get(i).cloned();
            match range {
                Some(range) => ui.transcript_row(salty, range, width, cx),
                None => ui.working_row(),
            }
            .into_any_element()
        });
        let editing = c.edit.and_then(|i| outline.rows.iter().position(|range| range.contains(&i)));
        rows::measured(&outline.heights, width, keys, build).keep(editing)
    }
}

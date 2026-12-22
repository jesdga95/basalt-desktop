//! Values worked out from the state once and drawn many times.
use serde_json::Value as V;
use std::{
    cell::RefCell,
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    rc::Rc,
};

/// The latest value of each name, with the mark of what it was worked out from.
pub(super) struct Kept<T>(RefCell<HashMap<String, (u64, Rc<T>)>>);

impl<T> Default for Kept<T> {
    fn default() -> Self {
        Self(Default::default())
    }
}

/// Names that are no longer drawn are dropped once this many are held.
const HELD: usize = 64;

impl<T> Kept<T> {
    pub fn get(&self, name: &str, mark: u64, make: impl FnOnce() -> T) -> Rc<T> {
        if let Some((_, value)) = self.0.borrow().get(name).filter(|(of, _)| *of == mark) {
            return value.clone();
        }
        let value = Rc::new(make());
        let mut held = self.0.borrow_mut();
        if held.len() >= HELD && !held.contains_key(name) {
            held.clear();
        }
        held.insert(name.to_owned(), (mark, value.clone()));
        value
    }
}

/// Text long enough that reading all of it on every token of a reply would cost more than drawing it.
const LONG: usize = 256;

/// Adds what tells `v` from another value. Long text goes in by where it is held, its length and its ends: a turn that
/// arrives again is a new string.
pub(super) fn mark(v: &V, state: &mut DefaultHasher) {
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

/// What tells `v` from another value, as one number.
pub(super) fn fingerprint(v: &V) -> u64 {
    let mut state = DefaultHasher::new();
    mark(v, &mut state);
    state.finish()
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_value_is_made_again_only_for_another_mark() {
        let kept = super::Kept::default();
        assert_eq!(*kept.get("a", 1, || 10), 10);
        assert_eq!(*kept.get("a", 1, || 20), 10);
        assert_eq!(*kept.get("b", 1, || 30), 30);
        assert_eq!(*kept.get("a", 2, || 20), 20);
    }
}

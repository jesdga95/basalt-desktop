//! Values worked out from the state once and drawn many times.
use std::{cell::RefCell, collections::HashMap, rc::Rc};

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

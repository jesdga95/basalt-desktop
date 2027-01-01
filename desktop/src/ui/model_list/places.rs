//! The Models page's column of rows: each row's model is found in the state again when it is drawn.
use super::*;
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    rc::Rc,
};

/// Where a listed model's parts are in the state.
pub(in super::super) struct Place {
    catalog: Option<usize>,
    local: Option<usize>,
    active: Option<String>,
    paused: Option<usize>,
    loaded: bool,
    entry: Option<ModelRow>,
    title: String,
    offered: bool,
}
impl Place {
    pub(super) fn of(m: &Model, s: &State) -> Self {
        let at = |all: &V, one: Option<&V>| one.and_then(|v| list(all).iter().position(|x| std::ptr::eq(x, v)));
        Self {
            catalog: at(&s.models["catalog"]["models"], m.catalog),
            local: at(&s.models["local"], m.local),
            active: m.active.map(|(file, _)| file.to_owned()),
            paused: at(&s.models["paused"], m.paused),
            loaded: m.loaded,
            entry: m.entry.clone(),
            title: m.title.clone(),
            offered: m.offered,
        }
    }
    fn model<'a>(&self, s: &'a State) -> Model<'a> {
        let at = |all: &'a V, i: Option<usize>| list(all).get(i?);
        Model {
            catalog: at(&s.models["catalog"]["models"], self.catalog),
            local: at(&s.models["local"], self.local),
            active: self
                .active
                .as_ref()
                .and_then(|f| s.transfers.active.get_key_value(f))
                .map(|(f, v)| (f.as_str(), v)),
            paused: at(&s.models["paused"], self.paused),
            loaded: self.loaded,
            entry: self.entry.clone(),
            title: self.title.clone(),
            offered: self.offered,
        }
    }
}
impl Model<'_> {
    /// What the height of the model's row depends on besides the width.
    fn key(&self, s: &State) -> u64 {
        let mut state = DefaultHasher::new();
        let id = self.id();
        (id, self.loaded, self.local.is_some(), self.paused.is_some(), s.plans.checking.as_deref() == Some(id))
            .hash(&mut state);
        self.entry.hash(&mut state);
        for part in [self.active.map(|(_, v)| v), s.plans.answers.get(id)] {
            kept::mark(part.unwrap_or(&V::Null), &mut state);
        }
        state.finish()
    }
}
impl Desktop {
    pub(super) fn model_column(&self, rows: Rc<Vec<Place>>, width: f32, cx: &Cx) -> rows::Rows {
        let keys: Vec<_> = rows.iter().map(|r| r.model(&self.s).key(&self.s)).collect();
        let (places, weak) = (rows.clone(), cx.weak_entity());
        let build =
            cx.processor(move |ui: &mut Desktop, i: usize, _, cx| ui.model_row(i, &places[i].model(&ui.s), width, cx));
        rows::measured(&self.model_heights, width, keys.into_iter(), build).on_shown(move |shown, w, app| {
            let (rows, weak) = (rows.clone(), weak.clone());
            w.defer(app, move |_, app| {
                let _ = weak.update(app, |ui, _| {
                    let ids = rows[shown].iter().map(|r| r.model(&ui.s).id().to_owned());
                    let visible = ids.filter(|id| !id.is_empty()).collect();
                    ui.s.prioritize_fit(visible);
                });
            });
        })
    }
}

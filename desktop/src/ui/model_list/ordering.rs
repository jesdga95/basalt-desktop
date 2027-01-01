use super::*;

const OPTIONS: [&str; 8] = [
    "Fastest first",
    "Slowest first",
    "Name",
    "Name Z to A",
    "Smallest first",
    "Largest first",
    "Best fit",
    "Worst fit",
];

pub(in super::super) fn sort_control(s: &State, cx: &Cx) -> Div {
    pages::selection(s, cx, "models-sort", &OPTIONS).mb(px(7.))
}

fn selected(s: &State) -> usize {
    OPTIONS.iter().position(|&v| s.data("models-sort") == v).unwrap_or(0)
}

pub(super) fn header(s: &State, cx: &Cx) -> Div {
    let selected = selected(s);
    let mut header = row().gap(px(12.)).mt(px(26.));
    for (name, width, index) in [("Model", 0., 2), ("Model fit", 145., 6), ("Speed", 110., 0), ("Size", 78., 4)] {
        let active = selected / 2 == index / 2;
        let next = if selected == index { index + 1 } else { index };
        let descending = matches!(selected, 0 | 3 | 5 | 7);
        let arrow = if !active {
            ""
        } else if descending {
            " ↓"
        } else {
            " ↑"
        };
        let face = label(format!("{name}{arrow}"), 13., if active { INK } else { SOFT })
            .when(width == 0., |d| d.flex_1())
            .when(width > 0., |d| d.w(px(width)).flex_none());
        header = header.child(action(cx, ("sort-column", index), face, move |s| {
            s.cache.insert("models-sort".into(), json!(OPTIONS[next]));
        }));
    }
    header.child(div().w(px(ACTIONS)).flex_none())
}

fn fit(plan: &V) -> Option<i64> {
    if restart_warning(plan).is_some() {
        return None;
    }
    if packs::reads_ssd(plan) {
        return Some(2);
    }
    match text(&plan["memory"]["verdict"]) {
        "fits" => Some(0),
        "ram" => Some(1),
        "no" => Some(3),
        _ => None,
    }
}

fn order(s: &State, rows: &mut [Model<'_>]) {
    let sort = selected(s);
    if matches!(sort, 2 | 3) {
        if sort == 2 {
            rows.sort_by_cached_key(|m| m.name().to_lowercase());
        } else {
            rows.sort_by_cached_key(|m| std::cmp::Reverse(m.name().to_lowercase()));
        }
        return;
    }
    rows.sort_by_cached_key(|m| {
        let value = match sort {
            4 | 5 => Some(m.bytes(s) as i64).filter(|&n| n > 0),
            6 | 7 => s.plans.answers.get(m.id()).and_then(fit),
            _ => {
                let rate = if m.loaded {
                    m.speed(s).map_or(0., |v| v.0)
                } else if s.plans.ranked_out.contains(m.id()) {
                    0.
                } else {
                    s.placing_speed(m.id())
                };
                (rate > 0.).then(|| fastest(rate).0)
            }
        };
        let n = value.unwrap_or_default();
        (value.is_none(), if matches!(sort, 0 | 5 | 7) { -n } else { n })
    });
}
impl Model<'_> {
    pub(super) fn bytes(&self, s: &State) -> f64 {
        self.local
            .and_then(|p| p["size"].as_f64())
            .filter(|&n| n > 0.)
            .or_else(|| {
                list(&s.setup.choices["setups"])
                    .iter()
                    .find(|v| v["model"] == self.id())
                    .map(|v| number(&v["pack_gib"]) * 1073741824.)
            })
            .unwrap_or_default()
    }
}
pub(super) fn visible_models(s: &State) -> Vec<Model<'_>> {
    let yours = s.tab() == ServerTab::Yours;
    let mut rows = if yours { yours::rows(s) } else { inventory(s) };
    rows.retain(|r| {
        // Get models lists what is not here yet, and what is on its way
        let included = yours || r.local.is_none() || r.active.is_some() || r.paused.is_some();
        included
            && (s.data("gpu-only") != true
                || s.plans.answers.get(r.id()).is_some_and(|p| fit_description(p).2 == GREEN))
    });
    order(s, &mut rows);
    if yours {
        rows.sort_by_key(|m| !yours::leads(s, m));
        rows.extend(yours::offers(s));
    } else {
        rows.sort_by_key(|m| m.active.is_none() && m.paused.is_none());
    }
    rows
}

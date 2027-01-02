//! A column that builds only the rows on screen, inside any scrolling container. It is always as tall as all of its
//! rows, so scroll offsets, following the end and positions work as they do for a plain column.
use super::zoom::{factor, px};
use gpui::*;
use std::{
    cell::{Cell, RefCell},
    ops::Range,
    rc::Rc,
};

thread_local!(static MEASURING: Cell<bool> = const { Cell::new(false) });

/// Whether what is built now is only measured and not shown. It may leave out what does not change its height.
pub(super) fn measuring() -> bool {
    MEASURING.get()
}

type Report = Box<dyn Fn(Range<usize>, &mut Window, &mut App)>;
type Build = Box<dyn Fn(usize, &mut Window, &mut App) -> AnyElement>;

#[derive(Clone, Copy)]
struct Row {
    key: u64,
    height: Option<Pixels>,
}

/// The measured heights of a column's rows, kept between frames. A row off screen is measured again when its key or the
/// column's width or the zoom changes; a row on screen is measured every frame.
#[derive(Clone, Default)]
pub(super) struct Heights(Rc<RefCell<Measured>>);

#[derive(Default)]
struct Measured {
    width: Pixels,
    zoom: f32,
    rows: Vec<Row>,
    shown: Range<usize>,
}

impl Measured {
    fn update(&mut self, width: Pixels, keys: impl ExactSizeIterator<Item = u64>) {
        if (self.width, self.zoom) != (width, factor()) {
            (self.width, self.zoom) = (width, factor());
            self.rows.clear();
        }
        self.rows.truncate(keys.len());
        for (i, key) in keys.enumerate() {
            match self.rows.get_mut(i) {
                Some(row) if row.key == key => {}
                Some(row) => *row = Row { key, height: None },
                None => self.rows.push(Row { key, height: None }),
            }
        }
    }
}

pub(super) struct Rows {
    heights: Heights,
    gap: Pixels,
    keep: Option<usize>,
    all: bool,
    /// Every row has the height it was given, and is not measured.
    even: bool,
    widest: Option<usize>,
    build: Build,
    report: Option<Report>,
    ready: Vec<(usize, AnyElement)>,
}

/// Rows of any height in a column `width` wide. A row's key changes with whatever changes its height.
pub(super) fn measured(
    heights: &Heights,
    width: f32,
    keys: impl ExactSizeIterator<Item = u64>,
    build: impl Fn(usize, &mut Window, &mut App) -> AnyElement + 'static,
) -> Rows {
    heights.0.borrow_mut().update(px(width), keys);
    measured_as(heights.clone(), build)
}

/// `count` rows that are all `height` tall.
pub(super) fn even(
    count: usize,
    height: f32,
    build: impl Fn(usize, &mut Window, &mut App) -> AnyElement + 'static,
) -> Rows {
    let rows = vec![Row { key: 0, height: Some(px(height)) }; count];
    let heights = Heights(Rc::new(RefCell::new(Measured { rows, ..Default::default() })));
    Rows { even: true, ..measured_as(heights, build) }
}
fn measured_as(heights: Heights, build: impl Fn(usize, &mut Window, &mut App) -> AnyElement + 'static) -> Rows {
    Rows {
        heights,
        gap: px(0.),
        keep: None,
        all: false,
        even: false,
        widest: None,
        build: Box::new(build),
        report: None,
        ready: vec![],
    }
}

impl Rows {
    pub fn gap(mut self, gap: f32) -> Self {
        self.gap = px(gap);
        self
    }
    /// Builds this row off screen too: it holds the keyboard focus.
    pub fn keep(mut self, row: Option<usize>) -> Self {
        self.keep = row;
        self
    }
    /// Builds every row, on screen or not.
    pub fn all(mut self, all: bool) -> Self {
        self.all = all;
        self
    }
    /// Makes the column at least as wide as this row's content, for boxes that scroll sideways.
    pub fn widest(mut self, row: Option<usize>) -> Self {
        self.widest = row;
        self
    }
    /// Calls `report` with the rows on screen each time the column is placed.
    pub fn on_shown(mut self, report: impl Fn(Range<usize>, &mut Window, &mut App) + 'static) -> Self {
        self.report = Some(Box::new(report));
        self
    }
    pub fn count(&self) -> usize {
        self.heights.0.borrow().rows.len()
    }
    fn height(&self, i: usize) -> Pixels {
        self.heights.0.borrow().rows[i].height.unwrap_or_default()
    }
    fn row(&self, i: usize, space: Size<AvailableSpace>, w: &mut Window, cx: &mut App) -> (AnyElement, Size<Pixels>) {
        super::tally("rows", 1);
        // margins count inside a column, not at the root of a layout
        let mut row = div().flex().flex_col().w_full().child((self.build)(i, w, cx)).into_any_element();
        let size = row.layout_as_root(space, w, cx);
        (row, size)
    }
    fn space(&self, width: Pixels) -> Size<AvailableSpace> {
        size(AvailableSpace::Definite(width), AvailableSpace::MinContent)
    }
    /// The rows between `top` and `bottom` of the column, and where the first of them starts.
    fn range(&self, top: Pixels, bottom: Pixels) -> (Range<usize>, Pixels) {
        if self.all {
            return (0..self.count(), px(0.));
        }
        let rows = &self.heights.0.borrow().rows;
        let (mut y, mut start, mut first) = (px(0.), rows.len(), px(0.));
        for (i, row) in rows.iter().enumerate() {
            if y >= bottom {
                return (start.min(i)..i, first);
            }
            let end = y + row.height.unwrap_or_default();
            if start == rows.len() && end > top {
                (start, first) = (i, y);
            }
            y = end + self.gap;
        }
        (start..rows.len(), first)
    }
}

/// The line that is widest in a monospaced font, where a character outside Latin text takes up to two columns.
pub(super) fn longest<'a>(lines: impl Iterator<Item = &'a str>) -> Option<usize> {
    let width = |line: &str| line.chars().map(|c| if c < '\u{1100}' { 1 } else { 2 }).sum::<usize>();
    lines.enumerate().max_by_key(|(_, line)| width(line)).map(|(i, _)| i)
}

impl Element for Rows {
    type RequestLayoutState = ();
    type PrepaintState = Vec<AnyElement>;
    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let count = self.count();
        let gaps = self.gap * count.saturating_sub(1);
        let (width, shown) = {
            let m = self.heights.0.borrow();
            (m.width, m.shown.clone())
        };
        let mut height = gaps;
        for i in 0..count {
            let known = self.heights.0.borrow().rows[i].height;
            let on_screen = shown.contains(&i);
            height += if let Some(height) = known.filter(|_| self.even || !on_screen) {
                height
            } else {
                let outer = MEASURING.replace(!on_screen || measuring());
                let (row, size) = self.row(i, self.space(width), window, cx);
                MEASURING.set(outer);
                self.heights.0.borrow_mut().rows[i].height = Some(size.height);
                if on_screen {
                    self.ready.push((i, row));
                }
                size.height
            };
        }
        let size = Size { width: relative(1.).into(), height: height.into() };
        let mut style = Style { size, flex_shrink: 0., ..Default::default() };
        if let Some(i) = self.widest.filter(|i| *i < count) {
            let space = Size { width: AvailableSpace::MaxContent, height: AvailableSpace::MinContent };
            style.min_size.width = self.row(i, space, window, cx).1.width.into();
        }
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        let mask = window.content_mask().bounds;
        let (shown, first) = self.range(mask.top() - bounds.top(), mask.bottom() - bounds.top());
        let scale = window.scale_factor();
        let space = self.space(bounds.size.width);
        let mut ready = std::mem::take(&mut self.ready);
        let mut stale = false;
        let mut placed = vec![];
        let mut y = first;
        for i in shown.clone() {
            let found = ready.iter().position(|(at, _)| *at == i).map(|at| ready.swap_remove(at).1);
            let mut row = match found {
                Some(row) => row,
                None => {
                    let (row, size) = self.row(i, space, window, cx);
                    let height = if self.even { self.height(i) } else { size.height };
                    let known = self.heights.0.borrow_mut().rows[i].height.replace(height);
                    stale |= !self.even && known != Some(size.height);
                    row
                }
            };
            let height = self.height(i);
            // whole device pixels, as a plain column's layout rounds to
            let top = gpui::px((f32::from(y) * scale).round() / scale);
            row.prepaint_at(bounds.origin + point(px(0.), top), window, cx);
            placed.push(row);
            y += height + self.gap;
        }
        if let Some(i) = self.keep.filter(|i| *i < self.count() && !shown.contains(i)) {
            let y = (0..i).fold(px(0.), |y, i| y + self.gap + self.height(i));
            let mut row = self.row(i, space, window, cx).0;
            row.prepaint_at(bounds.origin + point(px(0.), y), window, cx);
            placed.push(row);
        }
        if let Some(report) = &self.report {
            report(shown.clone(), window, cx);
        }
        self.heights.0.borrow_mut().shown = shown;
        if stale {
            window.request_animation_frame();
        }
        placed
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        rows: &mut Vec<AnyElement>,
        window: &mut Window,
        cx: &mut App,
    ) {
        for row in rows {
            row.paint(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Heights, measured};
    use gpui::{Context, ScrollHandle, TestAppContext, VisualTestContext, Window, div, prelude::*, px};
    use std::{cell::RefCell, rc::Rc};

    struct Page {
        scroll: ScrollHandle,
        heights: Heights,
        rows: Vec<(u64, f32)>,
        width: f32,
        keep: Option<usize>,
        built: Rc<RefCell<Vec<usize>>>,
    }
    impl Render for Page {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let (rows, built) = (self.rows.clone(), self.built.clone());
            let keys = self.rows.iter().map(|r| r.0).collect::<Vec<_>>();
            let list = measured(&self.heights, self.width, keys.into_iter(), move |i, _, _| {
                built.borrow_mut().push(i);
                div().h(px(rows[i].1)).flex_none().mt(px(2.)).into_any_element()
            });
            div().w(px(self.width)).h(px(100.)).child(
                div()
                    .id("page")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(list.gap(5.).keep(self.keep)),
            )
        }
    }

    #[gpui::test]
    fn a_column_is_as_tall_as_its_rows_and_builds_only_those_on_screen(cx: &mut TestAppContext) {
        let built = Rc::new(RefCell::new(vec![]));
        let (page, cx) = cx.add_window_view(|_, _| Page {
            scroll: Default::default(),
            heights: Default::default(),
            rows: (0..100).map(|i| (i, 10. + (i % 3) as f32)).collect(),
            width: 300.,
            keep: None,
            built: built.clone(),
        });
        let taken = |cx: &mut VisualTestContext| {
            built.borrow_mut().clear();
            page.update(cx, |_, cx| cx.notify());
            cx.run_until_parked();
            let mut rows = built.borrow().clone();
            rows.sort();
            rows.dedup();
            rows
        };
        cx.run_until_parked();
        let height = |cx: &mut VisualTestContext| page.update(cx, |p, _| p.scroll.max_offset().y);
        let total: f32 = (0..100).map(|i| 12. + (i % 3) as f32).sum::<f32>() + 99. * 5.;
        assert_eq!(height(cx), px(total - 100.));
        assert_eq!(taken(cx), [0, 1, 2, 3, 4, 5]);
        page.update(cx, |p, _| p.scroll.scroll_to_bottom());
        assert_eq!(taken(cx).last(), Some(&99));
        assert_eq!(taken(cx).len(), 6);
        // a row off screen is measured again only with another key
        page.update(cx, |p, _| p.rows[3].1 = 60.);
        assert!(!taken(cx).contains(&3));
        page.update(cx, |p, _| p.rows[3].0 = 1000);
        assert!(taken(cx).contains(&3));
        assert_eq!(height(cx), px(total - 100. + 50.));
        // one on screen always is
        page.update(cx, |p, _| p.scroll.scroll_to_bottom());
        taken(cx);
        page.update(cx, |p, _| p.rows[99].1 = 40.);
        taken(cx);
        assert_eq!(height(cx), px(total - 100. + 80.));
        page.update(cx, |p, _| p.keep = Some(7));
        assert!(taken(cx).contains(&7), "a row with the focus stays");
        // another width wraps text elsewhere
        page.update(cx, |p, _| p.width = 200.);
        assert_eq!(taken(cx).len(), 100);
    }
}

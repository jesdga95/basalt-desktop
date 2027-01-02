//! Text that can be selected and followed: styled text that paints what of it is selected under its letters.
use super::*;

/// What a click on a part of the text does.
pub(in super::super) type Link = Rc<dyn Fn(&mut Window, &mut App)>;

pub(in super::super) struct Words {
    place: Option<Place>,
    base: usize,
    text: SharedString,
    styled: StyledText,
    links: Vec<(Range<usize>, Link)>,
}

impl Words {
    /// `text` as a part of the piece at `place` that starts `base` bytes into it. Without a place it is only text.
    pub(in super::super) fn new<'a>(
        place: impl Into<Option<&'a Place>>,
        base: usize,
        text: impl Into<SharedString>,
    ) -> Self {
        let text = text.into();
        Self { place: place.into().cloned(), base, styled: StyledText::new(text.clone()), text, links: vec![] }
    }
    pub(in super::super) fn runs(mut self, runs: Vec<TextRun>) -> Self {
        self.styled = StyledText::new(self.text.clone()).with_runs(runs);
        self
    }
    pub(in super::super) fn highlights(mut self, parts: Vec<(Range<usize>, HighlightStyle)>) -> Self {
        self.styled = StyledText::new(self.text.clone()).with_highlights(parts);
        self
    }
    /// The parts of the painted text that act on a click.
    pub(in super::super) fn links(mut self, links: Vec<(Range<usize>, Link)>) -> Self {
        self.links = links;
        self
    }
    /// The part of this text that is selected.
    fn selected(&self, place: &Place) -> Range<usize> {
        let Some((first, last)) = place.of.range() else { return 0..0 };
        let key = place.key.as_slice();
        let end = self.base + self.text.len();
        let bound = |spot: &Spot, before: usize, after: usize| match key.cmp(&spot.key) {
            Ordering::Less => after,
            Ordering::Greater => before,
            Ordering::Equal => spot.offset.clamp(self.base, end),
        };
        // a piece after the first spot is selected from its start, one before it not at all
        let from = bound(&first, self.base, end) - self.base;
        let to = bound(&last, self.base, end) - self.base;
        self.text.floor_char_boundary(from)..self.text.floor_char_boundary(to.max(from))
    }
}

/// The offset nearest to a point, as a caret would be placed there.
pub(super) fn index_at(layout: &TextLayout, at: Point<Pixels>) -> usize {
    let (bounds, height) = (layout.bounds(), layout.line_height());
    let lines = layout.line_layouts();
    let (mut top, mut start) = (bounds.top(), 0);
    for (i, line) in lines.iter().enumerate() {
        let tall = line.size(height).height;
        if at.y < top + tall || i + 1 == lines.len() {
            let rows = wrapped::rows(line).collect::<Vec<_>>();
            let row = (((at.y - top) / height).max(0.) as usize).min(rows.len() - 1);
            let (bytes, x) = &rows[row];
            let inside = wrapped::nearest(&line.unwrapped_layout, *x + at.x - bounds.left());
            return start + inside.clamp(bytes.start, bytes.end);
        }
        top += tall;
        start += line.len() + 1;
    }
    0
}

/// A line break in a selection shows as a little more of its row.
const BREAK: f32 = 5.;

fn boxes(layout: &TextLayout, range: Range<usize>) -> Vec<Bounds<Pixels>> {
    let (bounds, height) = (layout.bounds(), layout.line_height());
    let mut out = vec![];
    let (mut top, mut start) = (bounds.top(), 0);
    for line in layout.line_layouts() {
        let rows = wrapped::rows(&line).collect::<Vec<_>>();
        let last = rows.len() - 1;
        for (i, (bytes, x)) in rows.into_iter().enumerate() {
            let row = start + bytes.start..start + bytes.end;
            let broken = i == last && range.contains(&row.end);
            let (from, to) = (range.start.max(row.start), range.end.min(row.end));
            if from < to || broken && from <= to {
                let at = |index: usize| line.unwrapped_layout.x_for_index(index - start) - x;
                let wide = at(to) - at(from) + if broken { px(BREAK) } else { px(0.) };
                out.push(Bounds::new(point(bounds.left() + at(from), top), size(wide, height)));
            }
            top += height;
        }
        start += line.len() + 1;
    }
    out
}

impl Element for Words {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;
    fn id(&self) -> Option<ElementId> {
        let place = self.place.as_ref().filter(|_| !self.links.is_empty())?;
        Some(ElementId::Name(format!("text-{:?}-{}", place.key, self.base).into()))
    }
    fn a11y_role(&self) -> Option<accesskit::Role> {
        Some(accesskit::Role::Label)
    }
    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        node.set_value(self.text.to_string());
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
        self.styled.request_layout(None, None, window, cx)
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Hitbox {
        self.styled.prepaint(None, None, bounds, &mut (), window, cx);
        window.insert_hitbox(bounds, HitboxBehavior::Normal)
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        hitbox: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        let layout = self.styled.layout().clone();
        let _ = layout.paint_background(window, cx);
        let Some(place) = self.place.take() else {
            let _ = layout.paint_foreground(window, cx);
            return;
        };
        let selected = self.selected(&place);
        if !selected.is_empty() {
            let color = input::selection(place.of.focus.is_focused(window));
            for part in boxes(&layout, selected) {
                window.paint_quad(fill(part, color));
            }
        }
        let _ = layout.paint_foreground(window, cx);

        let shown = bounds.intersect(&window.content_mask().bounds);
        if shown.size.height > px(0.) {
            place.of.selection.borrow_mut().hits.push(Hit {
                key: place.key.as_slice().into(),
                base: self.base,
                text: self.text.clone(),
                layout: layout.clone(),
                bounds: shown,
            });
        }
        let links = Rc::new(std::mem::take(&mut self.links));
        let link = {
            let (links, layout) = (links.clone(), layout.clone());
            move |at: Point<Pixels>| {
                let i = layout.index_for_position(at).ok()?;
                links.iter().position(|(range, _)| range.contains(&i))
            }
        };
        let over = hitbox.is_hovered(window).then(|| link(window.mouse_position())).flatten();
        window.set_cursor_style(if over.is_some() { CursorStyle::PointingHand } else { CursorStyle::IBeam }, hitbox);
        if links.is_empty() {
            return;
        }
        let view = window.current_view();
        let (inside, found) = (hitbox.clone(), link.clone());
        window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble && inside.is_hovered(window) && found(e.position) != over {
                cx.notify(view);
            }
        });
        let (inside, base) = (hitbox.clone(), self.base);
        window.on_mouse_event(move |e: &MouseUpEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble || e.button != MouseButton::Left || !inside.is_hovered(window) {
                return;
            }
            let Some(i) = link(e.position) else { return };
            // a click, pressed on the same link, and not the end of a selection
            let pressed = place.of.selection.borrow().pressed.clone();
            let same = pressed
                .is_some_and(|p| *p.key == *place.key && p.offset >= base && links[i].0.contains(&(p.offset - base)));
            if same && place.of.is_empty() {
                links[i].1(window, cx)
            }
        });
    }
}

// Text measurement, selection, hit testing and IME bounds share one set of wrapped rows.
use super::Input;
use gpui::*;
use std::{cell::RefCell, ops::Range, rc::Rc};

#[cfg(test)]
const LINE: Pixels = px(24.);
const CARET: Pixels = px(1.5);

pub(super) struct Field(pub Entity<Input>);

/// Shaped text and the rows it wraps to at one width.
struct Shaped {
    width: Pixels,
    lines: Vec<WrappedLine>,
    rows: Vec<Row>,
    longest: Pixels,
}

impl Shaped {
    fn new(lines: Vec<WrappedLine>, width: Pixels) -> Self {
        let mut rows = vec![];
        let mut longest = Pixels::ZERO;
        let mut offset = 0;
        for (i, line) in lines.iter().enumerate() {
            for (bytes, x) in super::super::wrapped::rows(line) {
                rows.push(Row { line: i, offset, bytes: offset + bytes.start..offset + bytes.end, x });
            }
            offset += line.len() + 1;
            longest = longest.max(line.width());
        }
        Self { width, lines, rows, longest }
    }
}

struct Row {
    line: usize,
    offset: usize,
    bytes: Range<usize>,
    x: Pixels,
}

pub(super) struct Layout {
    height: Pixels,
    bounds: Bounds<Pixels>,
    text: Rc<Shaped>,
    pub scroll: Point<Pixels>,
    max_scroll: Point<Pixels>,
}

impl Layout {
    fn new(text: Rc<Shaped>, bounds: Bounds<Pixels>, previous: Point<Pixels>, height: Pixels) -> Self {
        let max_scroll = point(
            (text.longest + CARET - bounds.size.width).max(px(0.)),
            (height * text.rows.len() - bounds.size.height).max(px(0.)),
        );
        let scroll = point(previous.x.min(max_scroll.x), previous.y.min(max_scroll.y));
        Self { bounds, text, scroll, max_scroll, height }
    }

    pub fn scroll_by(&mut self, delta: Point<Pixels>) -> bool {
        let old = self.scroll;
        self.scroll.x = (old.x - delta.x).clamp(px(0.), self.max_scroll.x);
        self.scroll.y = (old.y - delta.y).clamp(px(0.), self.max_scroll.y);
        old != self.scroll
    }

    pub fn at_end(&self) -> bool {
        self.scroll.y + self.height >= self.max_scroll.y
    }

    fn row_for(&self, index: usize) -> usize {
        self.text.rows.partition_point(|row| row.bytes.start <= index).saturating_sub(1)
    }

    fn x(&self, row: &Row, index: usize) -> Pixels {
        let line = &self.text.lines[row.line].unwrapped_layout;
        line.x_for_index(index.saturating_sub(row.offset)) - row.x
    }

    fn position(&self, index: usize) -> Point<Pixels> {
        let i = self.row_for(index);
        point(self.x(&self.text.rows[i], index), self.height * i)
    }

    /// Where the caret at `index` stands in the window; the text may have grown since it was laid out.
    pub fn caret_x(&self, index: usize) -> Pixels {
        let end = self.text.rows.last().map_or(0, |row| row.bytes.end);
        self.bounds.left() + self.position(index.min(end)).x - self.scroll.x
    }

    fn reveal(&mut self, index: usize) {
        let p = self.position(index);
        self.scroll.x = follow(self.scroll.x, p.x, CARET, self.bounds.size.width).min(self.max_scroll.x);
        self.scroll.y = follow(self.scroll.y, p.y, self.height, self.bounds.size.height).min(self.max_scroll.y);
    }

    /// Scrolls so that the row of `index` is in the upper part.
    fn jump(&mut self, index: usize) {
        let top = self.height * self.row_for(index) - self.bounds.size.height / 4.;
        self.scroll = point(px(0.), top.clamp(px(0.), self.max_scroll.y));
    }

    pub fn range_bounds(&self, range: Range<usize>) -> Bounds<Pixels> {
        let start = self.position(range.start);
        let end = self.position(range.end);
        let right = if start.y == end.y { end.x } else { self.bounds.size.width };
        Bounds::new(self.bounds.origin + start - self.scroll, size((right - start.x).max(CARET), self.height))
    }

    fn index_at(&self, i: usize, x: Pixels) -> usize {
        let row = &self.text.rows[i];
        let line = &self.text.lines[row.line].unwrapped_layout;
        let local = super::super::wrapped::nearest(line, row.x + x);
        (row.offset + local).clamp(row.bytes.start, row.bytes.end)
    }

    pub fn hit(&self, position: Point<Pixels>) -> usize {
        let p = position - self.bounds.origin + self.scroll;
        if p.y < px(0.) {
            return 0;
        }
        let i = (p.y / self.height) as usize;
        if i >= self.text.rows.len() {
            return self.text.rows.last().map_or(0, |r| r.bytes.end);
        }
        self.index_at(i, p.x)
    }

    pub fn vertical(&self, caret: usize, down: bool, goal: &mut Option<Pixels>) -> usize {
        let i = self.row_for(caret);
        let x = *goal.get_or_insert_with(|| self.x(&self.text.rows[i], caret));
        if down {
            if i + 1 == self.text.rows.len() { self.text.rows[i].bytes.end } else { self.index_at(i + 1, x) }
        } else if i == 0 {
            0
        } else {
            self.index_at(i - 1, x)
        }
    }

    /// Whether the caret stands in the last (`down`) or the first row.
    pub fn vertical_edge(&self, caret: usize, down: bool) -> bool {
        self.row_for(caret) == if down { self.text.rows.len() - 1 } else { 0 }
    }

    pub fn edge(&self, caret: usize, end: bool) -> usize {
        let row = &self.text.rows[self.row_for(caret)];
        if end { row.bytes.end } else { row.bytes.start }
    }

    fn draw(&self, input: &Input, window: &mut Window, cx: &mut App) {
        let focused = input.focus.is_focused(window);
        let range = input.buffer.selection();
        let origin = self.bounds.origin - self.scroll;
        let rows = &self.text.rows;
        let end = (self.scroll.y + self.bounds.size.height) / self.height;
        let shown = ((self.scroll.y / self.height) as usize).min(rows.len())..(end as usize + 1).min(rows.len());
        if !range.is_empty() {
            for (i, r) in self.text.rows.iter().enumerate().take(shown.end).skip(shown.start) {
                if range.start > r.bytes.end || range.end <= r.bytes.start {
                    continue;
                }
                let left = self.x(r, range.start.max(r.bytes.start));
                let right = self.x(r, range.end.min(r.bytes.end));
                let pos = origin + point(left, self.height * i);
                let selection = Bounds::new(pos, size((right - left).max(px(3.)), self.height));
                window.paint_quad(fill(selection, super::selection(focused)));
            }
        }
        // start with the line that the first row on screen belongs to
        let Some(top) = rows.get(shown.start) else { return };
        let first = rows[..shown.start].iter().rposition(|r| r.line != top.line).map_or(0, |i| i + 1);
        let mut pos = origin + point(px(0.), self.height * first);
        for (index, line) in self.text.lines.iter().enumerate().skip(top.line) {
            let height = line.size(self.height).height;
            if pos.y > self.bounds.bottom() {
                break;
            }
            if input.read_only && pos.y + height >= self.bounds.top() {
                let value: SharedString = (index + 1).to_string().into();
                let mut run = window.text_style().to_run(value.len());
                run.color = rgb(0x84878e).into();
                let number = window.text_system().shape_line(value, px(input.font_size), &[run], None);
                let _ = number.paint(
                    point(self.bounds.left() - px(14.) - number.width, pos.y),
                    self.height,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            }
            if pos.y + height >= self.bounds.top()
                && let Err(e) = line.paint(pos, self.height, TextAlign::Left, None, window, cx)
            {
                eprintln!("Could not paint input: {e}");
            }
            pos.y += height;
        }
        if !input.read_only && focused && range.is_empty() && input.caret_visible {
            let pos = origin + self.position(input.buffer.caret());
            window.paint_quad(fill(
                Bounds::new(pos + point(px(0.), px(1.)), size(CARET, self.height - px(2.))),
                rgb(0xe9eaec),
            ));
        }
    }
}

fn follow(scroll: Pixels, position: Pixels, extent: Pixels, viewport: Pixels) -> Pixels {
    scroll.min(position).max(position + extent - viewport)
}

/// The text of an input as it is drawn, kept while what it depends on stays the same.
pub(super) struct DisplayText {
    from: Source,
    value: SharedString,
    runs: Vec<TextRun>,
    multiline: bool,
    shaped: RefCell<Vec<Rc<Shaped>>>,
}

#[derive(PartialEq)]
struct Source {
    revision: u64,
    marked: Option<Range<usize>>,
    placeholder: Option<SharedString>,
    size: Pixels,
    run: TextRun,
    wraps: (bool, bool),
}

/// The widths a text stays shaped at: layout asks for a few in one frame.
const WIDTHS: usize = 4;

impl DisplayText {
    fn of(input: &mut Input, window: &Window) -> Rc<Self> {
        let empty = input.text().is_empty();
        let from = Source {
            revision: input.buffer.revision,
            marked: input.buffer.marked.clone(),
            placeholder: empty.then(|| input.placeholder.clone()),
            size: px(input.font_size),
            run: window.text_style().to_run(0),
            wraps: (input.buffer.multiline, input.read_only),
        };
        if let Some(kept) = input.display.as_ref().filter(|kept| kept.from == from) {
            return kept.clone();
        }
        let text = Rc::new(Self::new(input, from));
        input.display = Some(text.clone());
        text
    }

    fn new(input: &Input, from: Source) -> Self {
        // Keep the same byte offsets for caret placement and marked ranges.
        let value = from.placeholder.clone().unwrap_or_else(|| {
            if input.secret { "*".repeat(input.text().len()).into() } else { input.text().to_owned().into() }
        });
        let mut run = TextRun { len: value.len(), ..from.run.clone() };
        if from.placeholder.is_some() {
            run.color = rgb(0x84878e).into();
        }
        let mut runs = vec![];
        if let Some(marked) = &input.buffer.marked {
            if marked.start != 0 {
                runs.push(TextRun { len: marked.start, ..run.clone() });
            }
            let underline = UnderlineStyle { thickness: px(1.), color: Some(run.color), wavy: false };
            runs.push(TextRun { len: marked.len(), underline: Some(underline), ..run.clone() });
            run.len = value.len() - marked.end;
        }
        let plain = from.placeholder.is_some() || input.buffer.marked.is_some();
        match &input.language {
            Some(language) if !plain => runs = super::super::code::runs(&value, language, run),
            _ => runs.push(run),
        }
        let multiline = input.buffer.multiline && !input.code;
        Self { from, value, runs, multiline, shaped: Default::default() }
    }

    fn shaped(&self, width: Pixels, window: &Window) -> Rc<Shaped> {
        if let Some(kept) = self.shaped.borrow().iter().find(|s| s.width == width) {
            return kept.clone();
        }
        let shaped = Rc::new(Shaped::new(self.shape(width, window), width));
        let mut kept = self.shaped.borrow_mut();
        if kept.len() == WIDTHS {
            kept.remove(0);
        }
        kept.push(shaped.clone());
        shaped
    }

    fn shape(&self, width: Pixels, window: &Window) -> Vec<WrappedLine> {
        super::super::tally("input shapings", 1);
        let (size, source) = (self.from.size, self.from.wraps.1);
        let wrap = (self.multiline && !source).then_some((width - CARET).max(size));
        let mut lines = window
            .text_system()
            .shape_text(self.value.clone(), size, &self.runs, wrap, None)
            .expect("valid UTF-8 input text and runs")
            .into_vec();
        if source {
            for line in &mut lines {
                if line.width() > width {
                    **line = std::sync::Arc::new(wrap_source(line, width));
                }
            }
        }
        lines
    }
}

// Match pre-wrap in the source viewer. Prefer Unicode line breaks and split an
// oversized token only when needed. Keep the original offsets for selection.
fn wrap_source(line: &WrappedLine, width: Pixels) -> WrappedLineLayout {
    let mut layout = WrappedLineLayout {
        unwrapped_layout: line.unwrapped_layout.clone(),
        wrap_width: Some(width),
        ..Default::default()
    };
    let text = line.text.as_bytes();
    let mut breaks = unicode_linebreak::linebreaks(&line.text)
        .map(|(i, _)| i)
        .filter(|&i| i < text.len() && !(text[i - 1].is_ascii() && text[i].is_ascii()))
        .peekable();
    let mut glyphs = line
        .runs()
        .iter()
        .enumerate()
        .flat_map(|(run_ix, run)| {
            run.glyphs.iter().enumerate().map(move |(glyph_ix, g)| (WrapBoundary { run_ix, glyph_ix }, g))
        })
        .peekable();
    let mut start = px(0.);
    let mut candidate = None;
    while let Some((boundary, glyph)) = glyphs.next() {
        let x = glyph.position.x;
        // In markup, keep paths and attribute values intact. Adjacent tags
        // may break between the closing and opening angle brackets.
        let i = glyph.index;
        let ascii = i > 0
            && (text[i - 1].is_ascii_whitespace() || text[i - 1] == b'-' || (text[i - 1] == b'>' && text[i] == b'<'));
        let mut legal = ascii;
        while breaks.next_if(|i| *i <= glyph.index).is_some() {
            legal = true;
        }
        if legal && x > start {
            candidate = Some((boundary, x))
        }
        let end = glyphs.peek().map_or(line.unwrapped_layout.width, |(_, g)| g.position.x);
        if end - start > width && x > start && line.text.as_bytes()[glyph.index] != b' ' {
            let (at, left) = candidate.take().unwrap_or((boundary, x));
            layout.wrap_boundaries.push(at);
            start = left;
        }
    }
    layout
}

impl Element for Field {
    type RequestLayoutState = Rc<DisplayText>;
    type PrepaintState = Option<Layout>;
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
    ) -> (LayoutId, Rc<DisplayText>) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        let text = self.0.update(cx, |input, _| DisplayText::of(input, window));
        let height = self.0.read(cx).line_height;
        if self.0.read(cx).read_only || self.0.read(cx).code {
            style.size.height = relative(1.).into();
            return (window.request_layout(style, [], cx), text);
        }
        if !text.multiline {
            style.size.height = height.into();
            return (window.request_layout(style, [], cx), text);
        }
        let (min, max) = self.0.read(cx).row_limits;
        let measure = text.clone();
        let id = window.request_measured_layout(style, move |known, available, w, _| {
            let width = known.width.unwrap_or(match available.width {
                AvailableSpace::Definite(width) => width,
                _ => Pixels::MAX,
            });
            let shaped = measure.shaped(width, w);
            size(known.width.unwrap_or(shaped.longest), height * shaped.rows.len().clamp(min, max))
        });
        (id, text)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        text: &mut Rc<DisplayText>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Layout> {
        let input = self.0.read(cx);
        let previous = input.layout.as_ref().map_or(Point::default(), |l| l.scroll);
        let mut content = bounds;
        if input.read_only {
            content.origin.x += px(54.);
            content.size.width = (bounds.size.width - px(68.)).max(px(1.));
        }
        let shaped = text.shaped(content.size.width, window);
        if input.right_aligned
            && let Some(line) = shaped.lines.first()
        {
            let offset = (content.size.width - line.width() - CARET).max(px(0.));
            content.origin.x += offset;
            content.size.width -= offset;
        }
        let mut layout = Layout::new(shaped, content, previous, input.line_height);
        if input.follow || input.layout.as_ref().is_none_or(|l| l.bounds.size != content.size) {
            layout.reveal(input.buffer.caret());
        }
        if input.jump {
            layout.jump(input.buffer.caret());
        }
        Some(layout)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Rc<DisplayText>,
        layout: &mut Option<Layout>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(layout) = layout.take() else { return };
        let focus = self.0.read(cx).focus.clone();
        // A selection drag must keep working outside the input's hitbox.
        if self.0.read(cx).dragging {
            let entity = self.0.clone();
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture && e.pressed_button == Some(MouseButton::Left) {
                    entity.update(cx, |input, cx| {
                        if input.dragging {
                            input.buffer.move_to(input.hit(e.position), true);
                            input.reveal(cx);
                        }
                    });
                }
            });
        }
        if !self.0.read(cx).read_only {
            window.handle_input(&focus, ElementInputHandler::new(bounds, self.0.clone()), cx);
        }
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            self.0.update(cx, |input, cx| {
                layout.draw(input, window, cx);
                input.layout = Some(layout);
                input.follow = false;
                input.jump = false;
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{Bounds, LINE, Layout, Point, Rc, Shaped, WrappedLine, follow, point, px, size};

    #[test]
    fn empty_paragraphs_preserve_newline_offsets_and_scrolled_ime_coordinates() {
        let bounds = Bounds::new(point(px(10.), px(20.)), size(px(180.), LINE * 2));
        let mut layout = Layout::new(
            Rc::new(Shaped::new((0..4).map(|_| WrappedLine::default()).collect(), px(180.))),
            bounds,
            Point::default(),
            LINE,
        );
        assert_eq!(layout.hit(point(px(25.), px(45.))), 1);
        layout.reveal(3);
        assert_eq!(layout.scroll.y, LINE * 2);
        assert_eq!(layout.range_bounds(3..3).origin, point(px(10.), px(44.)));
        assert_eq!(layout.hit(point(px(25.), px(21.))), 2);
        assert_eq!(layout.vertical(2, false, &mut None), 1);
        assert_eq!(layout.vertical(2, true, &mut None), 3);
        assert!(!layout.scroll_by(point(px(0.), -LINE)));
        assert!(layout.scroll_by(point(px(0.), LINE * 5)));
        assert_eq!(layout.scroll.y, px(0.));
    }

    #[test]
    fn caret_scrolls_only_at_edges() {
        assert_eq!(follow(px(0.), px(140.), px(2.), px(100.)), px(42.));
        assert_eq!(follow(px(42.), px(87.), px(2.), px(100.)), px(42.));
        assert_eq!(follow(px(42.), px(8.), px(2.), px(100.)), px(8.));
    }
}

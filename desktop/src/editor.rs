//! A multi-line text editor for GPUI: soft wrapping, selection, IME marked text, and submit/change events for
//! the owning view. Adapted from GPUI's own `input` example to many lines, because the chat composer and the
//! config editor both need real text areas, and GPUI core ships no widget for them.

use std::ops::Range;

use gpui::prelude::*;
use gpui::{
    actions, div, px, App, Bounds, ClipboardItem, Context, CursorStyle, Element, ElementId, ElementInputHandler,
    Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId, InspectorElementId, KeyBinding,
    LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point, Render, ShapedLine,
    SharedString, Style, TextRun, UTF16Selection, UnderlineStyle, Window,
};
use unicode_segmentation::UnicodeSegmentation;

actions!(
    editor,
    [
        EditorBackspace,
        EditorDelete,
        EditorLeft,
        EditorRight,
        EditorUp,
        EditorDown,
        EditorSelectLeft,
        EditorSelectRight,
        EditorSelectUp,
        EditorSelectDown,
        EditorSelectAll,
        EditorHome,
        EditorEnd,
        EditorSubmit,
        EditorNewline,
        EditorPaste,
        EditorCut,
        EditorCopy
    ]
);

/// Register the editor's keybindings once, at app start.
pub fn register_keys(cx: &mut App) {
    let ctx = Some("Editor");
    cx.bind_keys([
        KeyBinding::new("backspace", EditorBackspace, ctx),
        KeyBinding::new("delete", EditorDelete, ctx),
        KeyBinding::new("left", EditorLeft, ctx),
        KeyBinding::new("right", EditorRight, ctx),
        KeyBinding::new("up", EditorUp, ctx),
        KeyBinding::new("down", EditorDown, ctx),
        KeyBinding::new("shift-left", EditorSelectLeft, ctx),
        KeyBinding::new("shift-right", EditorSelectRight, ctx),
        KeyBinding::new("shift-up", EditorSelectUp, ctx),
        KeyBinding::new("shift-down", EditorSelectDown, ctx),
        KeyBinding::new("ctrl-a", EditorSelectAll, ctx),
        KeyBinding::new("cmd-a", EditorSelectAll, ctx),
        KeyBinding::new("home", EditorHome, ctx),
        KeyBinding::new("end", EditorEnd, ctx),
        KeyBinding::new("enter", EditorSubmit, ctx),
        KeyBinding::new("shift-enter", EditorNewline, ctx),
        KeyBinding::new("ctrl-v", EditorPaste, ctx),
        KeyBinding::new("cmd-v", EditorPaste, ctx),
        KeyBinding::new("ctrl-x", EditorCut, ctx),
        KeyBinding::new("cmd-x", EditorCut, ctx),
        KeyBinding::new("ctrl-c", EditorCopy, ctx),
        KeyBinding::new("cmd-c", EditorCopy, ctx),
    ]);
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditorEvent {
    Changed,
    Submit,
}

struct LaidLine {
    start: usize,
    end: usize,
    line: ShapedLine,
}

pub struct Editor {
    focus_handle: FocusHandle,
    content: String,
    placeholder: SharedString,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    last_layout: Vec<LaidLine>,
    last_bounds: Option<Bounds<Pixels>>,
    last_line_height: Pixels,
    is_selecting: bool,
    /// One line only: Enter submits and pasted or IME newlines become spaces.
    single_line: bool,
    /// Multi-line, but Enter submits (the chat composer); Shift+Enter inserts the newline.
    enter_submits: bool,
}

impl EventEmitter<EditorEvent> for Editor {}

impl Editor {
    pub fn new(cx: &mut Context<Self>, placeholder: impl Into<SharedString>) -> Self {
        Editor {
            focus_handle: cx.focus_handle(),
            content: String::new(),
            placeholder: placeholder.into(),
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            last_layout: Vec::new(),
            last_bounds: None,
            last_line_height: px(20.0),
            is_selecting: false,
            single_line: false,
            enter_submits: false,
        }
    }

    pub fn single_line(mut self, yes: bool) -> Self {
        self.single_line = yes;
        self
    }

    pub fn enter_submits(mut self, yes: bool) -> Self {
        self.enter_submits = yes;
        self
    }

    pub fn content(&self) -> &str {
        &self.content
    }

    pub fn set_content(&mut self, text: &str, cx: &mut Context<Self>) {
        self.content = if self.single_line { text.replace('\n', " ") } else { text.to_string() };
        self.move_to(self.content.len(), cx);
    }

    pub fn select_everything(&mut self, cx: &mut Context<Self>) {
        self.selected_range = 0..self.content.len();
        self.selection_reversed = false;
        cx.notify();
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.content.clear();
        self.selected_range = 0..0;
        self.marked_range = None;
        cx.notify();
        cx.emit(EditorEvent::Changed);
    }

    fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        let offset = offset.min(self.content.len());
        self.selected_range = offset..offset;
        self.selection_reversed = false;
        cx.notify();
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    fn select_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        let offset = offset.min(self.content.len());
        if self.selection_reversed {
            self.selected_range.start = offset;
        } else {
            self.selected_range.end = offset;
        }
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        cx.notify();
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.content.grapheme_indices(true).rev().find_map(|(idx, _)| (idx < offset).then_some(idx)).unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .find_map(|(idx, _)| (idx > offset).then_some(idx))
            .unwrap_or(self.content.len())
    }

    fn line_index_for_offset(&self, offset: usize) -> usize {
        self.last_layout.iter().position(|l| offset >= l.start && offset <= l.end).unwrap_or_else(|| {
            if offset == 0 {
                0
            } else {
                self.last_layout.len().saturating_sub(1)
            }
        })
    }

    fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        let Some(bounds) = self.last_bounds else { return 0 };
        if self.last_layout.is_empty() {
            return 0;
        }
        if position.y < bounds.top() {
            return self.last_layout[0].start;
        }
        let row = ((position.y - bounds.top()) / self.last_line_height.max(px(1.0))) as i64;
        let idx = (row.max(0) as usize).min(self.last_layout.len() - 1);
        let laid = &self.last_layout[idx];
        let rel = laid.line.closest_index_for_x((position.x - bounds.left()).max(px(0.0)));
        (laid.start + rel).min(laid.end).min(self.content.len())
    }

    fn on_mouse_down(&mut self, event: &MouseDownEvent, _w: &mut Window, cx: &mut Context<Self>) {
        self.is_selecting = true;
        self.focus_handle.focus(_w);
        if event.modifiers.shift {
            self.select_to(self.index_for_mouse_position(event.position), cx);
        } else {
            self.move_to(self.index_for_mouse_position(event.position), cx);
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.is_selecting {
            self.select_to(self.index_for_mouse_position(event.position), cx);
        }
    }

    fn left(&mut self, _: &EditorLeft, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.previous_boundary(self.cursor_offset()), cx);
        } else {
            self.move_to(self.selected_range.start, cx);
        }
    }

    fn right(&mut self, _: &EditorRight, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.next_boundary(self.cursor_offset()), cx);
        } else {
            self.move_to(self.selected_range.end, cx);
        }
    }

    fn up(&mut self, _: &EditorUp, _: &mut Window, cx: &mut Context<Self>) {
        self.move_vertical(-1, false, cx);
    }

    fn down(&mut self, _: &EditorDown, _: &mut Window, cx: &mut Context<Self>) {
        self.move_vertical(1, false, cx);
    }

    fn select_up(&mut self, _: &EditorSelectUp, _: &mut Window, cx: &mut Context<Self>) {
        self.move_vertical(-1, true, cx);
    }

    fn select_down(&mut self, _: &EditorSelectDown, _: &mut Window, cx: &mut Context<Self>) {
        self.move_vertical(1, true, cx);
    }

    fn move_vertical(&mut self, delta: i64, extend: bool, cx: &mut Context<Self>) {
        if self.last_layout.is_empty() {
            return;
        }
        let cursor = self.cursor_offset();
        let cur = self.line_index_for_offset(cursor);
        let laid = &self.last_layout[cur];
        let x = laid.line.x_for_index(cursor - laid.start);
        let target = (cur as i64 + delta).clamp(0, self.last_layout.len() as i64 - 1) as usize;
        let t = &self.last_layout[target];
        let rel = t.line.closest_index_for_x(x);
        let offset = (t.start + rel).min(t.end);
        if extend {
            self.select_to(offset, cx);
        } else {
            self.move_to(offset, cx);
        }
    }

    fn select_left(&mut self, _: &EditorSelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous_boundary(self.cursor_offset()), cx);
    }

    fn select_right(&mut self, _: &EditorSelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_boundary(self.cursor_offset()), cx);
    }

    fn select_all(&mut self, _: &EditorSelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, cx);
        self.select_to(self.content.len(), cx);
    }

    fn home(&mut self, _: &EditorHome, _: &mut Window, cx: &mut Context<Self>) {
        let at = if self.single_line || self.last_layout.is_empty() {
            0
        } else {
            self.last_layout[self.line_index_for_offset(self.cursor_offset())].start
        };
        self.move_to(at, cx);
    }

    fn end(&mut self, _: &EditorEnd, _: &mut Window, cx: &mut Context<Self>) {
        let at = if self.single_line || self.last_layout.is_empty() {
            self.content.len()
        } else {
            self.last_layout[self.line_index_for_offset(self.cursor_offset())].end
        };
        self.move_to(at, cx);
    }

    fn backspace(&mut self, _: &EditorBackspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.select_to(self.previous_boundary(self.cursor_offset()), cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn delete(&mut self, _: &EditorDelete, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.select_to(self.next_boundary(self.cursor_offset()), cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn submit(&mut self, _: &EditorSubmit, window: &mut Window, cx: &mut Context<Self>) {
        if self.single_line || self.enter_submits {
            cx.emit(EditorEvent::Submit);
        } else {
            self.replace_text_in_range(None, "\n", window, cx);
        }
    }

    fn newline(&mut self, _: &EditorNewline, window: &mut Window, cx: &mut Context<Self>) {
        if !self.single_line {
            self.replace_text_in_range(None, "\n", window, cx);
        }
    }

    fn paste(&mut self, _: &EditorPaste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let text = if self.single_line { text.replace('\n', " ") } else { text };
            self.replace_text_in_range(None, &text, window, cx);
        }
    }

    fn copy(&mut self, _: &EditorCopy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.content[self.selected_range.clone()].to_string()));
        }
    }

    fn cut(&mut self, _: &EditorCut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.content[self.selected_range.clone()].to_string()));
            self.replace_text_in_range(None, "", window, cx);
        }
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf8_offset = 0;
        let mut utf16_count = 0;
        for ch in self.content.chars() {
            if utf16_count >= offset {
                break;
            }
            utf16_count += ch.len_utf16();
            utf8_offset += ch.len_utf8();
        }
        utf8_offset
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let mut utf16_offset = 0;
        let mut utf8_count = 0;
        for ch in self.content.chars() {
            if utf8_count >= offset {
                break;
            }
            utf16_offset += ch.len_utf16();
            utf8_count += ch.len_utf8();
        }
        utf16_offset
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range_utf16: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range_utf16.start)..self.offset_from_utf16(range_utf16.end)
    }
}

impl EntityInputHandler for Editor {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.content.get(range)?.to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: self.range_to_utf16(&self.selected_range), reversed: self.selection_reversed })
    }

    fn marked_text_range(&self, _window: &mut Window, _cx: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked_range.as_ref().map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {
        self.marked_range = None;
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());
        let range = range.start.min(self.content.len())..range.end.min(self.content.len());
        let new_text = if self.single_line { new_text.replace('\n', " ") } else { new_text.to_string() };
        let mut content = String::with_capacity(self.content.len() + new_text.len());
        content.push_str(&self.content[..range.start]);
        content.push_str(&new_text);
        content.push_str(&self.content[range.end..]);
        self.content = content;
        let at = range.start + new_text.len();
        self.selected_range = at..at;
        self.selection_reversed = false;
        self.marked_range.take();
        cx.notify();
        cx.emit(EditorEvent::Changed);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());
        let range = range.start.min(self.content.len())..range.end.min(self.content.len());
        let new_text = if self.single_line { new_text.replace('\n', " ") } else { new_text.to_string() };
        let mut content = String::with_capacity(self.content.len() + new_text.len());
        content.push_str(&self.content[..range.start]);
        content.push_str(&new_text);
        content.push_str(&self.content[range.end..]);
        self.content = content;
        self.marked_range = if new_text.is_empty() { None } else { Some(range.start..range.start + new_text.len()) };
        self.selected_range = new_selected_range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .map(|new_range| new_range.start + range.start..new_range.end + range.end - new_text.len() + new_text.len())
            .unwrap_or_else(|| range.start + new_text.len()..range.start + new_text.len());
        self.selected_range.start = self.selected_range.start.min(self.content.len());
        self.selected_range.end = self.selected_range.end.min(self.content.len());
        cx.notify();
        cx.emit(EditorEvent::Changed);
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.range_from_utf16(&range_utf16);
        let first = self.last_layout.iter().find(|l| range.start >= l.start && range.start <= l.end)?;
        let row = self.last_layout.iter().position(|l| std::ptr::eq(l, first))?;
        let top = bounds.top() + self.last_line_height * row as f32;
        Some(Bounds::from_corners(
            gpui::point(bounds.left() + first.line.x_for_index(range.start - first.start), top),
            gpui::point(
                bounds.left() + first.line.x_for_index((range.end.min(first.end)) - first.start),
                top + self.last_line_height,
            ),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let bounds = self.last_bounds?;
        if self.last_layout.is_empty() {
            return None;
        }
        let row = ((point.y - bounds.top()) / self.last_line_height.max(px(1.0))) as i64;
        let idx = (row.max(0) as usize).min(self.last_layout.len() - 1);
        let laid = &self.last_layout[idx];
        let utf8_index = laid.line.index_for_x(point.x - bounds.left())?;
        Some(self.offset_to_utf16(laid.start + utf8_index))
    }
}

fn clip_runs(runs: &[TextRun], start: usize, end: usize) -> Vec<TextRun> {
    let mut out = Vec::new();
    let mut at = 0usize;
    for run in runs {
        let run_end = at + run.len;
        let lo = start.max(at);
        let hi = end.min(run_end);
        if hi > lo {
            out.push(TextRun { len: hi - lo, ..run.clone() });
        }
        at = run_end;
        if at >= end {
            break;
        }
    }
    out
}

struct EditorElement {
    editor: Entity<Editor>,
}

struct PrepaintState {
    lines: Vec<(ShapedLine, Pixels)>,
    quads: Vec<PaintQuad>,
    cursor: Option<PaintQuad>,
    laid: Vec<(usize, usize, ShapedLine)>,
}

impl IntoElement for EditorElement {
    type Element = Self;
    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for EditorElement {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let editor = self.editor.read(cx);
        let rows = editor.last_layout.len().max(1) as f32;
        let mut style = Style::default();
        style.size.width = gpui::auto();
        style.flex_grow = 1.0;
        style.size.height = (window.line_height() * rows).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let editor = self.editor.read(cx);
        let content = editor.content.clone();
        let placeholder = editor.placeholder.to_string();
        let display_owned: String = if content.is_empty() { placeholder } else { content.clone() };
        let display: &str = &display_owned;
        let style = window.text_style();
        let line_height = window.line_height();
        let font_size = style.font_size.to_pixels(window.rem_size());

        let base_color = if content.is_empty() { gpui::hsla(0.0, 0.0, 1.0, 0.35) } else { style.color };
        let base = TextRun {
            len: display.len(),
            font: style.font(),
            color: base_color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs: Vec<TextRun> = if content.is_empty() {
            vec![base]
        } else if let Some(marked) = &editor.marked_range {
            vec![
                TextRun { len: marked.start, ..base.clone() },
                TextRun {
                    len: marked.end - marked.start,
                    underline: Some(UnderlineStyle { color: Some(base.color), thickness: px(1.0), wavy: false }),
                    ..base.clone()
                },
                TextRun { len: display.len() - marked.end, ..base },
            ]
            .into_iter()
            .filter(|r| r.len > 0)
            .collect()
        } else {
            vec![base]
        };

        // Hard lines (split at '\n', ranges exclude it), each soft-wrapped to the element width.
        let mut laid: Vec<(usize, usize, ShapedLine)> = Vec::new();
        let width = bounds.size.width;
        let mut hard_start = 0usize;
        let mut hard_lines: Vec<(usize, usize)> = Vec::new();
        for (i, ch) in display.char_indices() {
            if ch == '\n' {
                hard_lines.push((hard_start, i));
                hard_start = i + 1;
            }
        }
        hard_lines.push((hard_start, display.len()));

        let text_system = window.text_system();
        for (hs, he) in hard_lines {
            if hs >= he {
                let line = text_system.shape_line("".into(), font_size, &[], None);
                laid.push((hs, he, line));
                continue;
            }
            let seg_runs = clip_runs(&runs, hs, he);
            let full = text_system.shape_line(display[hs..he].to_string().into(), font_size, &seg_runs, None);
            if !editor.single_line && width > px(0.0) && full.width > width {
                let mut at = hs;
                while at < he {
                    let rest = text_system.shape_line(
                        display[at..he].to_string().into(),
                        font_size,
                        &clip_runs(&runs, at, he),
                        None,
                    );
                    if rest.width <= width {
                        laid.push((at, he, rest));
                        break;
                    }
                    // Largest grapheme boundary that fits, backed off to a space when one is in reach.
                    let mut lo = at;
                    let mut hi = he;
                    while lo < hi {
                        let mid = (lo + hi).div_ceil(2);
                        let mid = snap_to_grapheme(display, mid, he);
                        if mid <= lo {
                            break;
                        }
                        if rest.x_for_index(mid - at) <= width {
                            lo = mid;
                        } else {
                            hi = mid.saturating_sub(1).max(at);
                        }
                    }
                    let mut brk = lo.max(at + 1).min(he);
                    if let Some(space) = display[at..brk].rfind(' ') {
                        if space > 0 {
                            brk = at + space;
                        }
                    }
                    let seg = text_system.shape_line(
                        display[at..brk].to_string().into(),
                        font_size,
                        &clip_runs(&runs, at, brk),
                        None,
                    );
                    let next = if brk < he && display.as_bytes().get(brk) == Some(&b' ') { brk + 1 } else { brk };
                    laid.push((at, brk, seg));
                    at = next;
                }
            } else {
                laid.push((hs, he, full));
            }
        }
        if laid.is_empty() {
            laid.push((0, 0, text_system.shape_line("".into(), font_size, &[], None)));
        }

        let selected = editor.selected_range.clone();
        let cursor = editor.cursor_offset();
        let mut quads = Vec::new();
        let mut cursor_quad = None;
        for (row, (start, end, line)) in laid.iter().enumerate() {
            let y = bounds.top() + line_height * row as f32;
            if !selected.is_empty() {
                let lo = selected.start.max(*start);
                let hi = selected.end.min(*end);
                if hi > lo {
                    quads.push(gpui::fill(
                        Bounds::from_corners(
                            gpui::point(bounds.left() + line.x_for_index(lo - start), y),
                            gpui::point(bounds.left() + line.x_for_index(hi - start), y + line_height),
                        ),
                        gpui::rgba(0x3311ff30),
                    ));
                }
            }
            if content.is_empty() {
                // placeholder: no cursor paint needed beyond an empty selection at 0
            } else if cursor >= *start
                && cursor <= *end
                && (row + 1 == laid.len() || cursor < *end || display.as_bytes().get(*end) == Some(&b'\n'))
            {
                // The cursor sits on this line when it is inside it, or at its end before a hard newline.
                if cursor_quad.is_none() {
                    let x = bounds.left() + line.x_for_index(cursor - start);
                    cursor_quad = Some(gpui::fill(
                        Bounds::new(gpui::point(x, y), gpui::size(px(2.0), line_height)),
                        gpui::white(),
                    ));
                }
            }
        }

        let lines: Vec<(ShapedLine, Pixels)> = laid
            .iter()
            .enumerate()
            .map(|(row, (_, _, line))| (line.clone(), bounds.top() + line_height * row as f32))
            .collect();
        PrepaintState { lines, quads, cursor: cursor_quad, laid }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.editor.read(cx).focus_handle.clone();
        window.handle_input(&focus_handle, ElementInputHandler::new(bounds, self.editor.clone()), cx);
        for quad in prepaint.quads.drain(..) {
            window.paint_quad(quad);
        }
        for (line, y) in prepaint.lines.drain(..) {
            let _ = line.paint(gpui::point(bounds.left(), y), window.line_height(), window, cx);
        }
        if focus_handle.is_focused(window) {
            if let Some(cursor) = prepaint.cursor.take() {
                window.paint_quad(cursor);
            }
        }
        let laid: Vec<LaidLine> =
            prepaint.laid.drain(..).map(|(start, end, line)| LaidLine { start, end, line }).collect();
        let line_height = window.line_height();
        self.editor.update(cx, |editor, _cx| {
            editor.last_layout = laid;
            editor.last_bounds = Some(bounds);
            editor.last_line_height = line_height;
        });
    }
}

/// The largest grapheme boundary at or before `at` (never past `end`), so wrapping never splits a cluster.
fn snap_to_grapheme(text: &str, at: usize, end: usize) -> usize {
    let at = at.min(end);
    let mut best = 0;
    for (idx, _) in text[..end].grapheme_indices(true) {
        if idx > at {
            break;
        }
        best = idx;
    }
    if end <= at {
        end
    } else {
        best
    }
}

impl Focusable for Editor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for Editor {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .key_context("Editor")
            .track_focus(&self.focus_handle(cx))
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::submit))
            .on_action(cx.listener(Self::newline))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .w_full()
            .child(EditorElement { editor: cx.entity() })
    }
}

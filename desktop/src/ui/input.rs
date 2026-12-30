// GPUI owns focus, key dispatch and the platform input session. The parent owns form submission.
mod buffer;
mod layout;

use super::zoom::px;
use basalt_desktop::highlight::Lexer;
use buffer::Buffer;
use gpui::{prelude::*, *};
use layout::{DisplayText, Field, Layout};
use std::{ops::Range, rc::Rc, time::Duration};

#[derive(Clone, Debug)]
pub enum InputEvent {
    PasteImage(Image),
    Changed,
    Submit,
    Escape,
    Tab(bool),
    EmptyBackspace,
    Navigate(bool),
    /// The caret moved while a list belongs to the text before it (`set_menu`).
    Moved,
    /// Enter or Tab while a list is open (`set_menu`): its chosen row is taken.
    Pick,
    /// Up at the start of an empty field, or Up and Down while it shows an earlier text (`set_recall`).
    Recall {
        older: bool,
    },
    /// A paste longer than `set_long_paste` allows. It is not inserted.
    LongPaste(String),
    /// Undo right after a long paste.
    UndoPaste,
}

/// What Up and Down do at the edges of a field that can show earlier texts.
#[derive(Clone, Copy, Default, PartialEq)]
pub enum Recall {
    #[default]
    Off,
    /// Up in the empty field asks for the last text.
    Ready,
    /// The field shows an earlier text, as it was: both keys go on from it.
    Shown,
}

actions!(basalt_input, [Copy, Cut, Paste, SelectAll, Undo, Redo, CharacterPalette]);

/// A shortcut with the platform's main modifier: Command on macOS, Control elsewhere.
macro_rules! primary {
    ($key:literal) => {
        if cfg!(target_os = "macos") { concat!("cmd-", $key) } else { concat!("ctrl-", $key) }
    };
}
pub(super) use primary;

/// The colour behind selected text, with and without the focus.
pub(super) fn selection(focused: bool) -> Rgba {
    rgba(if focused { 0xff7a3d59 } else { 0x59616b85 })
}

pub fn bindings(cx: &mut App) {
    let context = Some("BasaltInput");
    cx.bind_keys([
        KeyBinding::new(primary!("a"), SelectAll, context),
        KeyBinding::new(primary!("x"), Cut, context),
        KeyBinding::new(primary!("c"), Copy, context),
        KeyBinding::new(primary!("v"), Paste, context),
        KeyBinding::new(primary!("z"), Undo, context),
        KeyBinding::new(primary!("shift-z"), Redo, context),
        KeyBinding::new("ctrl-cmd-space", CharacterPalette, context),
    ]);
    #[cfg(not(target_os = "macos"))]
    cx.bind_keys([KeyBinding::new("ctrl-y", Redo, context)]);
}

pub struct Input {
    /// A code editor: it does not wrap, and Tab indents.
    code: bool,
    language: Option<Lexer>,
    right_aligned: bool,
    focus: FocusHandle,
    buffer: Buffer,
    placeholder: SharedString,
    read_only: bool,
    newline_on_enter: bool,
    mono: bool,
    replace_on_paste: bool,
    /// A list of choices for the text at the caret is open.
    menu: bool,
    edit_menu: Option<Point<Pixels>>,
    recall: Recall,
    long_paste: Option<usize>,
    /// The text's revision when a long paste went elsewhere: Undo takes that back first.
    pasted: Option<u64>,
    font_size: f32,
    row_limits: (usize, usize),
    line_height: f32,
    layout: Option<Layout>,
    display: Option<Rc<DisplayText>>,
    dragging: bool,
    follow: bool,
    /// The caret is on a line that was asked for: it goes to the upper part of the field.
    jump: bool,
    goal: Option<Pixels>,
    caret_visible: bool,
    blink: Option<Task<()>>,
}

impl EventEmitter<InputEvent> for Input {}

impl Focusable for Input {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Input {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            buffer: Buffer::default(),
            placeholder: SharedString::default(),
            read_only: false,
            code: false,
            language: None,
            right_aligned: false,
            newline_on_enter: false,
            mono: false,
            replace_on_paste: false,
            menu: false,
            edit_menu: None,
            recall: Recall::Off,
            long_paste: None,
            pasted: None,
            font_size: 15.,
            row_limits: (2, 8),
            line_height: 24.,
            layout: None,
            display: None,
            dragging: false,
            follow: true,
            jump: false,
            goal: None,
            caret_visible: true,
            blink: None,
        }
    }

    pub fn source(cx: &mut Context<Self>) -> Self {
        let mut input = Self::new(cx);
        input.set_multiline(true);
        input.read_only = true;
        input.mono = true;
        input.font_size = 12.5;
        input.line_height = 21.25;
        input
    }
    pub fn text(&self) -> &str {
        self.buffer.text()
    }

    /// Where the caret was drawn last, from the left of the window.
    pub fn caret_x(&self) -> Option<Pixels> {
        Some(self.layout.as_ref()?.caret_x(self.buffer.caret()))
    }
    // Silent writes allow forms to normalize a value in response to Changed.
    pub fn set_text(&mut self, value: impl Into<String>, cx: &mut Context<Self>) {
        if self.buffer.reset(value.into()) {
            self.own_text();
            if self.read_only || self.code {
                self.buffer.select(0..0);
            }
            self.layout = None;
            self.reveal(cx);
        }
    }

    /// The text up to the caret; None while something is selected or composed.
    pub fn before_caret(&self) -> Option<&str> {
        let plain = self.buffer.selection().is_empty() && self.buffer.marked.is_none();
        plain.then(|| &self.text()[..self.buffer.caret()])
    }
    /// Put `text` in the place of `range`, as an edit that Undo takes back.
    pub fn splice(&mut self, range: Range<usize>, text: &str, cx: &mut Context<Self>) {
        let range = self.buffer.utf16(range);
        if self.buffer.replace(Some(range), text, false, None) {
            self.edited(cx)
        }
    }
    pub fn set_menu(&mut self, open: bool) {
        self.menu = open;
    }
    /// Let Up bring back earlier texts.
    pub fn recalls(&mut self) {
        self.recall = Recall::Ready;
    }
    /// Show an earlier text (or none again), the caret at its end.
    pub fn show_recalled(&mut self, value: String, cx: &mut Context<Self>) {
        let shown = if value.is_empty() { Recall::Ready } else { Recall::Shown };
        self.set_text(value, cx);
        self.recall = shown;
    }
    pub fn set_long_paste(&mut self, characters: Option<usize>) {
        self.long_paste = characters;
    }
    #[cfg(test)]
    pub fn scrolled(&self) -> gpui::Pixels {
        self.layout.as_ref().map_or_default(|l| l.scroll.y)
    }
    /// The same text after a change: the view stays where it was scrolled to.
    pub fn refresh_text(&mut self, value: impl Into<String>, cx: &mut Context<Self>) {
        if self.buffer.reset(value.into()) {
            self.buffer.select(0..0);
            self.reveal(cx);
            self.follow = false;
        }
    }
    /// Text that is read from its end, as the output of a command is: it opens there. When it grew (`more`), the view
    /// goes along only if it was at the end.
    pub fn set_output(&mut self, value: impl Into<String>, more: bool, cx: &mut Context<Self>) {
        let stays = more && self.layout.as_ref().is_some_and(|l| !l.at_end());
        if self.buffer.reset(value.into()) || !more {
            if !more {
                self.layout = None;
            }
            self.reveal(cx);
            self.follow = !stays;
        }
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.buffer.select(0..self.text().len());
        self.reveal(cx);
    }
    pub fn placeholder(&mut self, hint: impl Into<String>, cx: &mut Context<Self>) {
        let hint = hint.into();
        if self.placeholder.as_ref() != hint {
            self.placeholder = hint.into();
            cx.notify();
        }
    }

    pub fn align_right(&mut self) {
        self.right_aligned = true;
    }
    pub fn code_editor(&mut self, language: &str) {
        self.newline_on_enter();
        self.mono = true;
        self.code = true;
        self.language = Lexer::new(language);
    }
    /// The colours of the text from now on.
    pub fn set_language(&mut self, language: Option<Lexer>) {
        self.language = language;
        self.display = None;
    }
    pub fn scroll_y(&self) -> Pixels {
        self.layout.as_ref().map_or(px(0.), |l| l.scroll.y)
    }
    pub fn jump_to_line(&mut self, line: usize, cx: &mut Context<Self>) {
        let start: usize = self.text().split_inclusive('\n').take(line.saturating_sub(1)).map(str::len).sum();
        // where nothing is typed the caret does not show: the whole line does
        let long = self.text()[start..].find('\n').unwrap_or(self.text().len() - start);
        self.buffer.select(if self.read_only { start + long..start } else { start..start });
        self.reveal(cx);
        self.jump = true;
    }
    pub fn set_row_limits(&mut self, min: usize, max: usize, height: f32) {
        self.line_height = height;
        self.row_limits = (min, max)
    }
    pub fn set_multiline(&mut self, enabled: bool) {
        if self.buffer.multiline != enabled {
            self.buffer.multiline = enabled;
            if !enabled && self.text().contains('\n') {
                self.buffer.reset(self.text().into());
            }
            self.layout = None;
        }
    }

    pub fn newline_on_enter(&mut self) {
        self.set_multiline(true);
        self.newline_on_enter = true;
    }

    pub fn replace_on_paste(&mut self) {
        self.replace_on_paste = true;
    }
    pub fn set_mono(&mut self, enabled: bool) {
        self.mono = enabled
    }
    pub fn set_font_size(&mut self, size: f32) {
        self.font_size = size
    }

    fn reveal(&mut self, cx: &mut Context<Self>) {
        self.follow = true;
        self.goal = None;
        self.caret_visible = true;
        self.blink = None;
        cx.notify();
    }

    /// The text is no longer an earlier one as it was.
    fn own_text(&mut self) {
        if self.recall == Recall::Shown {
            self.recall = Recall::Ready;
        }
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        self.own_text();
        self.reveal(cx);
        if self.buffer.marked.is_none() {
            cx.emit(InputEvent::Changed);
        }
    }

    /// Put `text` at the caret, as typing would.
    pub fn insert(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.buffer.replace(None, text, false, None) {
            self.edited(cx)
        }
    }

    fn copy(&self, cx: &mut Context<Self>) -> bool {
        let selection = self.buffer.selection();
        if selection.is_empty() {
            return false;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(self.text()[selection].to_owned()));
        true
    }

    pub fn history(&mut self, redo: bool, cx: &mut Context<Self>) {
        if !redo && self.pasted.take() == Some(self.buffer.revision) {
            cx.emit(InputEvent::UndoPaste);
            return;
        }
        if self.buffer.undo(redo) {
            self.edited(cx)
        }
    }

    fn hit(&self, p: Point<Pixels>) -> usize {
        let offset = self.layout.as_ref().map_or(0, |l| l.hit(p));
        self.text().floor_char_boundary(offset.min(self.text().len()))
    }

    pub(super) fn message_box(field: Div, input: &Entity<Self>) -> Div {
        let input = input.clone();
        field.child(input.clone()).on_mouse_down(MouseButton::Right, move |event, w, cx| {
            input.update(cx, |input, cx| {
                input.focus.focus(w, cx);
                if input.buffer.selection().is_empty() {
                    input.buffer.move_to(input.hit(event.position), false);
                    input.reveal(cx);
                    input.moved(cx);
                }
                input.edit_menu = Some(event.position);
                cx.notify();
                cx.stop_propagation();
            });
        })
    }

    fn edit_options(&self, at: Point<Pixels>, cx: &Context<Self>) -> impl IntoElement + use<> {
        let selected = !self.buffer.selection().is_empty();
        let options: [(&str, Box<dyn Action>, bool); 4] = [
            ("Cut", Box::new(Cut), selected),
            ("Copy", Box::new(Copy), selected),
            ("Paste", Box::new(Paste), true),
            ("Select all", Box::new(SelectAll), !self.text().is_empty()),
        ];
        let mut menu = super::col()
            .w(px(158.))
            .p(px(4.))
            .rounded(px(6.))
            .bg(rgb(super::shell::SIDE))
            .border_1()
            .border_color(rgb(super::LINE))
            .occlude()
            .on_mouse_down_out(cx.listener(|input, _, _, cx| {
                input.edit_menu = None;
                cx.notify();
            }));
        for (title, action, enabled) in options {
            let item = super::label(title, 14., super::FG)
                .px(px(10.))
                .py(px(6.))
                .w_full()
                .debug_selector(move || format!("edit-{title}"));
            menu = if enabled {
                menu.child(
                    item.id(title)
                        .cursor_pointer()
                        .hover(|d| d.bg(rgb(super::shell::HOVER)))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |input, _, w, cx| {
                            input.edit_menu = None;
                            input.focus.focus(w, cx);
                            w.dispatch_action(action.boxed_clone(), cx);
                            cx.notify();
                            cx.stop_propagation();
                        })),
                )
            } else {
                menu.child(item.opacity(0.45))
            };
        }
        deferred(anchored().position(at).snap_to_window_with_margin(Edges::all(px(8.))).child(menu))
    }

    fn down(&mut self, e: &MouseDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(w, cx);
        let index = self.hit(e.position);
        self.dragging = true;
        match e.click_count {
            2 => self.buffer.select(self.buffer.word_at(index)),
            3.. => self.buffer.select(self.buffer.paragraph_at(index)),
            _ => self.buffer.move_to(index, e.modifiers.shift),
        }
        self.reveal(cx);
        self.moved(cx);
        cx.stop_propagation();
    }

    fn moved(&self, cx: &mut Context<Self>) {
        if self.menu {
            cx.emit(InputEvent::Moved)
        }
    }

    /// Whether this Up or Down asks for an earlier (or the next) text instead of moving the caret.
    fn asks_recall(&self, down: bool) -> bool {
        let caret = self.buffer.caret();
        // the caret is in the first or the last of the rows drawn
        let edge = self.layout.as_ref().is_none_or(|l| l.vertical_edge(caret, down));
        match self.recall {
            Recall::Off => false,
            Recall::Ready => !down && self.text().is_empty(),
            Recall::Shown => edge,
        }
    }

    fn scroll(&mut self, e: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(l) = &mut self.layout
            && l.scroll_by(e.delta.pixel_delta(px(self.line_height)))
        {
            self.follow = false;
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn edge(&self, end: bool) -> usize {
        self.layout.as_ref().map_or(if end { self.text().len() } else { 0 }, |l| l.edge(self.buffer.caret(), end))
    }

    fn key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let m = k.modifiers;
        let key = k.key.as_str();
        if self.edit_menu.take().is_some() {
            cx.notify();
            if key == "escape" {
                cx.stop_propagation();
                return;
            }
        }
        if self.read_only && matches!(key, "enter" | "backspace" | "delete" | "tab" | "escape") {
            return;
        }
        let word = if cfg!(target_os = "macos") { m.alt } else { m.control };
        let line = cfg!(target_os = "macos") && m.platform;
        let mut goal = self.goal;
        let plain = !(m.control || m.alt || m.shift || m.platform);
        match key {
            "up" | "down" if self.menu && plain => {
                cx.emit(InputEvent::Navigate(key == "down"));
                cx.stop_propagation();
                return;
            }
            "enter" | "tab" if self.menu && plain => {
                cx.emit(InputEvent::Pick);
                cx.stop_propagation();
                return;
            }
            "up" | "down" if plain && self.asks_recall(key == "down") => {
                cx.emit(InputEvent::Recall { older: key == "up" });
                cx.stop_propagation();
                return;
            }
            "enter" if (self.newline_on_enter || m.shift) && self.buffer.multiline => self.insert("\n", cx),
            "enter" => cx.emit(InputEvent::Submit),
            "escape" => cx.emit(InputEvent::Escape),
            "tab" if self.code && !m.shift => self.insert("  ", cx),
            "tab" => cx.emit(InputEvent::Tab(m.shift)),
            "backspace" if self.text().is_empty() => cx.emit(InputEvent::EmptyBackspace),
            "backspace" | "delete" => {
                let forward = key == "delete";
                if self.buffer.selection().is_empty() {
                    let index = if line { self.edge(forward) } else { self.buffer.adjacent(forward, word) };
                    self.buffer.move_to(index, true);
                }
                self.insert("", cx);
            }
            "left" | "right" if !line => self.buffer.horizontal(key == "right", word, m.shift),
            "home" | "end" | "left" | "right" => {
                let end = matches!(key, "right" | "end");
                let index = if m.control { if end { self.text().len() } else { 0 } } else { self.edge(end) };
                self.buffer.move_to(index, m.shift);
            }
            "up" | "down" if !self.buffer.multiline => cx.emit(InputEvent::Navigate(key == "down")),
            "up" | "down" => {
                let down = key == "down";
                let index = if line {
                    if down { self.text().len() } else { 0 }
                } else if let Some(layout) = &self.layout {
                    layout.vertical(self.buffer.caret(), down, &mut goal)
                } else {
                    return;
                };
                self.buffer.move_to(index, m.shift);
            }
            _ => return,
        }
        cx.stop_propagation();
        self.reveal(cx);
        if matches!(key, "up" | "down") {
            self.goal = goal;
        }
        if matches!(key, "left" | "right" | "home" | "end" | "up" | "down") {
            self.moved(cx);
        }
    }

    fn blink(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !self.focus.is_focused(window) || !self.buffer.selection().is_empty() {
            self.blink = None;
            self.caret_visible = true;
        } else if self.blink.is_none() {
            self.blink = Some(cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(530)).await;
                let _ = this.update_in(cx, |input, w, cx| {
                    input.blink = None;
                    if input.focus.is_focused(w) && w.is_window_active() {
                        input.caret_visible = !input.caret_visible;
                        cx.notify();
                    }
                });
            }));
        }
    }
}

impl Render for Input {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.focus.is_focused(window) {
            self.edit_menu = None;
        }
        if !self.read_only {
            self.blink(window, cx);
        }
        div()
            .w_full()
            .min_w_0()
            .min_h(px(self.line_height))
            .overflow_hidden()
            .cursor_text()
            .font_family(if self.mono { "Geist Mono" } else { "Geist" })
            .text_size(px(self.font_size))
            .text_color(rgb(if self.read_only { 0xd7d9dc } else { 0xe9eaec }))
            .when(self.read_only || self.code, |d| d.h_full())
            .key_context("BasaltInput")
            .track_focus(&self.focus)
            .on_action(cx.listener(|input, _: &Copy, _, cx| {
                // with nothing selected here, what is selected in the conversation is meant
                if !input.copy(cx) {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|input, _: &Cut, _, cx| {
                if !input.read_only && input.copy(cx) {
                    input.insert("", cx)
                }
            }))
            .on_action(cx.listener(|input, _: &Paste, _, cx| {
                if input.read_only {
                    return;
                }
                let Some(item) = cx.read_from_clipboard() else { return };
                // An image can come with the path of its file, which `text` would return.
                let typed = item.entries().iter().any(|e| matches!(e, ClipboardEntry::String(_)));
                let image = item.entries().iter().find_map(|e| match e {
                    ClipboardEntry::Image(image) if !typed => Some(image.clone()),
                    _ => None,
                });
                if let Some(image) = image {
                    cx.emit(InputEvent::PasteImage(image));
                } else if let Some(value) = item.text() {
                    if input.long_paste.is_some_and(|most| value.chars().nth(most).is_some()) {
                        input.pasted = Some(input.buffer.revision);
                        cx.emit(InputEvent::LongPaste(value));
                        return;
                    }
                    if input.replace_on_paste {
                        input.buffer.select(0..input.text().len());
                    }
                    input.insert(&value, cx)
                }
            }))
            .on_action(cx.listener(|input, _: &SelectAll, _, cx| {
                input.buffer.select(0..input.text().len());
                input.reveal(cx);
            }))
            .on_action(cx.listener(|input, _: &Undo, _, cx| input.history(false, cx)))
            .on_action(cx.listener(|input, _: &Redo, _, cx| input.history(true, cx)))
            .on_action(cx.listener(|_, _: &CharacterPalette, window, _| window.show_character_palette()))
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::down))
            .on_mouse_up(MouseButton::Left, cx.listener(|input, _, _, _| input.dragging = false))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|input, _, _, _| input.dragging = false))
            .on_scroll(cx.listener(Self::scroll))
            .child(Field(cx.entity()))
            .when_some(self.edit_menu, |d, at| d.child(self.edit_options(at, cx)))
    }
}

impl EntityInputHandler for Input {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let bytes = self.buffer.utf8(range);
        *actual = Some(self.buffer.utf16(bytes.clone()));
        Some(self.text()[bytes].into())
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        let selection = self.buffer.selection();
        Some(UTF16Selection { reversed: self.buffer.caret() < selection.end, range: self.buffer.utf16(selection) })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.buffer.marked.clone().map(|range| self.buffer.utf16(range))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.buffer.marked.take().is_some() {
            self.edited(cx)
        }
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.read_only && self.buffer.replace(range, text, false, None) {
            self.edited(cx)
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selection: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.read_only && self.buffer.replace(range, text, true, selection) {
            self.edited(cx)
        }
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(self.layout.as_ref()?.range_bounds(self.buffer.utf8(range)))
    }

    fn character_index_for_point(&mut self, p: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        self.layout.as_ref()?;
        let i = self.hit(p);
        Some(self.buffer.utf16(i..i).start)
    }
}

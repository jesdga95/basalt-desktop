//! A file the model is still writing: its name, how long it is, and its end as it grows. A drawing shows what of it is
//! drawn so far. Nothing of this is on the disk: the call that writes the file runs once it is whole and allowed.
use super::{file_image::SvgTarget, shell::*, *};
use basalt_desktop::{chat::Conversation, highlight::Lexer, svg};
use std::{cell::RefCell, time::Duration};

/// A call that is over sooner shows no file: a box that opens and closes at once only flickers.
const HOLD: Duration = Duration::from_millis(250);
/// The rows a file has at the most, and below a drawing.
const ROWS: usize = 12;
const ROWS_BELOW: usize = 4;
const ROW: f32 = 19.5;
const PAD: f32 = 14.;
const DRAWING: f32 = 280.;
/// The pause between two drawings of one file is as long as the last took, within these bounds.
const PAUSE: (Duration, Duration) = (Duration::from_millis(80), Duration::from_secs(1));
/// A drawing that takes longer is not worth following.
const SLOW: Duration = Duration::from_millis(1500);
/// As many starts of a file that cannot be drawn in a row, and it is shown as text.
const FAILURES: usize = 12;

/// A line longer than this is shown as several: a file that is one long line costs no more to draw than any other.
const LONGEST: usize = 400;
/// Of a change, as many lines of its end are shown. All of it is on the card that asks about it.
const CHANGED: usize = 200;

/// The text of a new file as it is shown. It only grows, and each character is looked at once.
struct Shown {
    path: String,
    text: String,
    code: code::Code,
    seen: usize,
    lines: usize,
    /// Characters in the last line.
    used: usize,
}
impl Shown {
    fn new(path: &str) -> Self {
        let code = code::Code::with(Lexer::of_file(path), "");
        Self { path: path.into(), text: String::new(), code, seen: 0, lines: 0, used: 0 }
    }
    fn grow(&mut self, path: &str, text: &str) {
        if self.path != path || !text.is_char_boundary(self.seen) {
            *self = Self::new(path);
        }
        if self.seen == text.len() {
            return;
        }
        for c in text[self.seen..].chars() {
            if c == '\n' {
                self.lines += 1;
                self.used = 0;
            } else {
                if self.used == LONGEST {
                    self.text.push('\n');
                    self.used = 0;
                }
                self.used += 1;
            }
            self.text.push(c);
        }
        self.seen = text.len();
        // a line begins with its first character
        self.code.grow(self.text.strip_suffix('\n').unwrap_or(&self.text));
    }
    fn lines(&self) -> usize {
        self.lines + usize::from(self.used > 0)
    }
}

/// The end of a change as a diff, and how many lines it takes away and puts there.
fn change(old: &str, new: &str) -> (String, usize, usize) {
    let (gone, come) = (old.lines().count(), new.lines().count());
    let lines = old.lines().map(|l| ('-', l)).chain(new.lines().map(|l| ('+', l)));
    let mut out = String::new();
    for (sign, line) in lines.skip((gone + come).saturating_sub(CHANGED)) {
        out.push(sign);
        out.extend(line.chars().take(LONGEST));
        out.push('\n');
    }
    (out, gone, come)
}

/// The file on screen: which it is, and what is kept of it between two frames.
#[derive(Default)]
pub(super) struct Live {
    /// The chat, its generation, the turn, and the call on it.
    file: Option<(String, u64, usize, usize)>,
    /// Counts the files, for what comes back after its file is gone.
    ticket: u64,
    hold: Option<Task<()>>,
    text: RefCell<Option<Shown>>,
    heights: rows::Heights,
    scroll: ScrollHandle,
    density: f32,
    picture: Option<file_image::Picture>,
    /// How much of the source was drawn last.
    drawn: usize,
    drawing: Option<Task<()>>,
    failures: usize,
    /// It is shown as text: too large, too slow, or no drawing at all.
    plain: bool,
}

/// The files the latest turn that writes has.
fn calls(chat: &Conversation) -> &[V] {
    chat.writing.turns().next_back().map_or(&[], |(_, calls)| calls)
}

impl Desktop {
    /// Follow the file the open chat's reply writes.
    pub(super) fn sync_writing(&mut self, density: f32, cx: &mut Cx) {
        let chat = &self.s.chat;
        let last = chat.writing.turns().next_back();
        let file = last.map(|(turn, calls)| (chat.id.clone(), chat.generation, turn, calls.len().saturating_sub(1)));
        let live = &mut self.writing;
        live.density = density;
        if file != live.file {
            // the files of one round follow each other: only the first waits
            let goes_on = matches!((&live.file, &file), (Some(a), Some(b)) if (&a.0, a.1, a.2) == (&b.0, b.1, b.2));
            let hold = if goes_on { live.hold.take() } else { None };
            if let Some(old) = live.picture.take() {
                cx.drop_image(old.image, None);
            }
            let ticket = live.ticket + 1;
            *live = Live { file, ticket, hold, density, ..Default::default() };
            if live.file.is_some() && !goes_on {
                let timer = cx.background_executor().timer(HOLD);
                live.hold = Some(cx.spawn(async move |this, cx| {
                    timer.await;
                    let _ = this.update(cx, |ui, cx| {
                        ui.writing.hold = None;
                        ui.draw_writing(cx);
                        cx.notify();
                    });
                }));
            }
        }
        self.draw_writing(cx);
    }

    /// Draw the drawing that is being written as far as it is there, one time after the other.
    fn draw_writing(&mut self, cx: &mut Cx) {
        let live = &mut self.writing;
        if live.hold.is_some() || live.drawing.is_some() || live.plain || self.s.page != Page::Chat {
            return;
        }
        let Some(call) = calls(&self.s.chat).last().filter(|c| draws(c)) else { return };
        let source = text(&call["text"]);
        if source.len() == live.drawn {
            return;
        }
        live.drawn = source.len();
        live.plain = source.len() > svg::SKETCH.bytes;
        let source = source.to_owned();
        let room = size(WIDEST, DRAWING);
        let target = SvgTarget { density: live.density.max(1.), room: Some(room) };
        let work = cx.background_executor().spawn(async move {
            let started = Instant::now();
            let picture = svg::sketch(&source).map(|whole| file_image::vector(&whole, target, &svg::SKETCH));
            (picture, started.elapsed())
        });
        let ticket = live.ticket;
        live.drawing = Some(cx.spawn(async move |this, cx| {
            let (picture, took) = work.await;
            let _ = this.update(cx, |ui, cx| ui.writing.show(ticket, picture, took, cx));
            cx.background_executor().timer(took.clamp(PAUSE.0, PAUSE.1)).await;
            let _ = this.update(cx, |ui, cx| {
                if ui.writing.ticket == ticket {
                    ui.writing.drawing = None;
                    ui.draw_writing(cx);
                }
            });
        }));
    }

    /// Whether the reply that runs has a file to show.
    pub(super) fn writes(&self, salty: bool) -> bool {
        !salty && self.writing.hold.is_none() && self.writing.file.is_some() && !calls(&self.s.chat).is_empty()
    }

    /// What the reply does with the file it writes, and which that is.
    pub(super) fn written(&self) -> Option<(&'static str, String)> {
        let call = calls(&self.s.chat).last()?;
        Some((if edits(call) { "Editing" } else { "Writing" }, text(&call["path"]).to_owned()))
    }
    /// Whether it only changes files that are there, and writes no new one.
    pub(super) fn writes_change(&self) -> bool {
        calls(&self.s.chat).iter().all(edits)
    }

    /// What the height of the files on screen depends on.
    pub(super) fn writing_mark(&self, salty: bool) -> u64 {
        if !self.writes(salty) {
            return 0;
        }
        let calls = calls(&self.s.chat);
        let long = calls.last().map_or(0, |c| text(&c["old"]).len() + text(&c["text"]).len());
        // the box has its full height long before this
        let long = (long / 32).min(256);
        kept::fingerprint(&json!([self.s.chat.writing.named(), calls.len(), long, self.writing.picture.is_some()]))
    }

    /// The files of the round that runs, the last of them open. `width` is the column's; `told` that another line says
    /// already how the reply stands.
    pub(super) fn writing_view(&self, width: f32, told: bool, cx: &Cx) -> Div {
        let calls = calls(&self.s.chat);
        let does = || row().gap(px(8.)).child(steps::spinner()).child(label("Writing", 13., SOFT));
        let mut d = col().w_full().min_w_0().flex_none().gap(px(8.)).measure("writing", cx);
        d = d.when(!told, |d| d.child(does()));
        let Some((last, before)) = calls.split_last() else { return d };
        for call in before {
            let lines = if edits(call) { String::new() } else { count(text(&call["text"]).lines().count()) };
            d = d.child(title(call, lines).rounded(px(8.)));
        }
        let live = &self.writing;
        let most = if draws(last) && !live.plain { ROWS_BELOW } else { ROWS };
        // the end stays in sight until the reader scrolls away from it
        if live.scroll.max_offset().y + live.scroll.offset().y <= px(1.) {
            live.scroll.scroll_to_bottom();
        }
        // a diff brings its own space above and below
        let space = if edits(last) { 0. } else { 10. };
        let body = div()
            .id("writing-text")
            .max_h(px(most as f32 * ROW + 20. - 2. * space))
            .overflow_y_scroll()
            .track_scroll(&live.scroll)
            .debug_selector(|| "writing-text".into());
        let (body, length) = if edits(last) {
            let (diff, gone, come) = change(text(&last["old"]), text(&last["text"]));
            let length = [(come, '+'), (gone, '−')].into_iter().filter(|(n, _)| *n > 0);
            let length = length.map(|(n, sign)| format!("{sign}{n}")).collect::<Vec<_>>().join(" ");
            let diff = (!diff.is_empty()).then(|| code::Diff::new(&diff, text(&last["path"])).block(None));
            (diff.map(|diff| body.child(diff)), length)
        } else {
            let mut shown = live.text.borrow_mut();
            let shown = shown.get_or_insert_with(|| Shown::new(""));
            shown.grow(text(&last["path"]), text(&last["text"]));
            let code = shown.code.rows(None, &live.heights, width - 2. * PAD);
            let body = body
                .px(px(PAD))
                .font_family("Geist Mono")
                .text_size(px(13.))
                .line_height(px(ROW))
                .text_color(rgb(0xd7d9dc))
                .child(code);
            ((shown.lines() > 0).then_some(body), count(shown.lines()))
        };
        let picture = live.picture.as_ref().map(|p| {
            let fitted = p.fitted(width.min(WIDEST), DRAWING, 2.);
            row().w_full().justify_center().bg(rgb(0x151618)).child(
                div()
                    .relative()
                    .flex_none()
                    .overflow_hidden()
                    .w(fitted.width)
                    .h(fitted.height)
                    .child(file_image::checks())
                    .child(p.display(fitted))
                    .measure("writing-picture", cx),
            )
        });
        d = d.child(
            sheet()
                .child(title(last, length).rounded_t(px(8.)))
                .children(picture)
                .children(body.map(|body| div().py(px(space)).child(body))),
        );
        d
    }
}

/// The widest a drawing is painted while it is written: the column of the chat.
const WIDEST: f32 = 704.;

fn edits(call: &V) -> bool {
    call["tool"] == "edit"
}
/// A new drawing is drawn; of an edited one only the changed lines are known.
fn draws(call: &V) -> bool {
    !edits(call) && svg::is_svg(text(&call["path"]))
}
fn count(lines: usize) -> String {
    format!("{lines} line{}", if lines == 1 { "" } else { "s" })
}
/// The ground of the open file.
fn sheet() -> Div {
    col().w_full().min_w_0().flex_none().overflow_hidden().rounded(px(8.)).bg(rgb(0x121315))
}
/// The name of a file and how long it is. The corners are its own: a clipped child stays square.
fn title(call: &V, length: String) -> Div {
    let path = text(&call["path"]);
    let symbol = if draws(call) { "image" } else { "edit" };
    let name = if path.is_empty() { "…" } else { path };
    row()
        .flex_none()
        .min_w_0()
        .gap(px(8.))
        .px(px(PAD))
        .py(px(8.))
        .bg(rgb(0x1c1d20))
        .child(icon(symbol).size(px(15.)))
        .child(row().min_w_0().flex_1().child(ellipsized_middle(name.to_owned(), "Geist Mono", 12.5, 0xe9eaec)))
        .child(label(length, 12.5, 0x84878e).flex_none())
}

#[cfg(test)]
impl Live {
    pub(super) fn scroll(&self) -> &ScrollHandle {
        &self.scroll
    }
    pub(super) fn image(&self) -> Option<&RenderImage> {
        self.picture.as_ref().map(|p| &*p.image)
    }
}

impl Live {
    /// Take a finished drawing, unless its file is gone.
    fn show(
        &mut self,
        ticket: u64,
        picture: Option<anyhow::Result<(Arc<RenderImage>, u32, u32)>>,
        took: Duration,
        cx: &mut Cx,
    ) {
        if self.ticket != ticket {
            return;
        }
        let old = match picture {
            // nothing to draw yet, or a start that cannot be: what is on screen stays
            None => None,
            Some(Err(_)) => {
                self.failures += 1;
                None
            }
            Some(Ok((image, width, height))) => {
                self.failures = 0;
                self.picture.replace(file_image::Picture { image, width, height, bytes: self.drawn })
            }
        };
        self.plain |= took > SLOW || self.failures >= FAILURES;
        let gone = if self.plain { self.picture.take() } else { None };
        for p in [old, gone].into_iter().flatten() {
            cx.drop_image(p.image, None);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{CHANGED, LONGEST, Shown, change};

    #[test]
    fn a_growing_text_is_shown_as_the_whole_one_and_long_lines_are_cut() {
        let text = format!("fn main() {{\r\n\n\t// 漢字 é 😀\n}}\n\n{}\nlast", "x".repeat(2 * LONGEST + 5));
        let (mut grown, mut whole) = (Shown::new("a.rs"), Shown::new("a.rs"));
        for (at, c) in text.char_indices() {
            grown.grow("a.rs", &text[..at + c.len_utf8()]);
        }
        whole.grow("a.rs", &text);
        assert_eq!(grown.text, whole.text);
        assert_eq!((grown.lines(), whole.lines()), (7, 7));
        assert!(whole.text.lines().all(|line| line.chars().count() <= LONGEST));
        assert_eq!(whole.text.lines().count(), 9);
        assert_eq!(whole.text.replace('\n', ""), text.replace('\n', ""));
        // a line is there with its first character, and another file starts over
        let mut lines = Shown::new("");
        for (text, n) in [("", 0), ("a", 1), ("a\n", 1), ("a\n\n", 2), ("a\n\nb", 3)] {
            lines.grow("", text);
            assert_eq!(lines.lines(), n, "{text:?}");
        }
        lines.grow("b.rs", "c");
        assert_eq!((lines.lines(), &*lines.text), (1, "c"));
    }

    #[test]
    fn a_change_shows_its_end_and_counts_all_of_it() {
        assert_eq!(change("a\nb\n", "c"), ("-a\n-b\n+c\n".into(), 2, 1));
        assert_eq!(change("", ""), (String::new(), 0, 0));
        let (diff, gone, come) = change("old\n", &"new\n".repeat(CHANGED + 7));
        assert_eq!((diff.lines().count(), gone, come), (CHANGED, 1, CHANGED + 7));
        assert!(diff.ends_with("+new\n") && !diff.contains("-old"));
    }
}

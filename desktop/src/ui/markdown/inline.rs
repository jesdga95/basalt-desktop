//! Paragraphs with inline code in a panel.
use super::*;

// A GPUI text run shares its paragraph's font size. Inline code needs a smaller
// face and horizontal padding that participate in the same wrapping decisions.
pub(super) struct InlineParagraph {
    pub(super) text: Paragraph,
    pub(super) place: Place,
}

const LEADING: f32 = 21.7;
const PAD: f32 = 6.;

pub(super) struct InlineGlyph {
    bytes: Range<usize>,
    run: usize,
    width: Pixels,
    break_after: bool,
    space: bool,
    newline: bool,
    /// Closing punctuation never starts a row: it goes with the text before it.
    closing: bool,
}

/// Punctuation that closes what came before it: line breaking forbids a row to begin with it.
fn closing(cluster: &str) -> bool {
    use unicode_linebreak::{BreakClass, break_property};
    cluster.chars().next().is_some_and(|c| {
        matches!(
            break_property(c as u32),
            BreakClass::ClosePunctuation
                | BreakClass::CloseParenthesis
                | BreakClass::Exclamation
                | BreakClass::InfixSeparator
        )
    })
}

fn rows(glyphs: &[InlineGlyph], width: Pixels) -> Vec<Range<usize>> {
    let mut rows = Vec::new();
    let (mut start, mut next) = (0, 0);
    let mut x = px(0.);
    let mut boundary = None;
    while next < glyphs.len() {
        let glyph = &glyphs[next];
        if glyph.newline {
            rows.push(start..next);
            next += 1;
            start = next;
            x = px(0.);
            boundary = None;
            continue;
        }
        if !glyph.space && next > start && x + glyph.width > width {
            let mut end = boundary.take().unwrap_or(next);
            while end > start + 1 && glyphs.get(end).is_some_and(|g| g.closing) {
                end -= 1;
            }
            rows.push(start..end);
            start = end;
            next = end;
            x = px(0.);
            continue;
        }
        x += glyph.width;
        next += 1;
        if glyph.break_after {
            boundary = Some(next);
        }
    }
    rows.push(start..next);
    rows
}

impl InlineParagraph {
    fn code(&self, index: usize) -> bool {
        self.text.inline_code.binary_search(&index).is_ok()
    }

    fn glyphs(&self, window: &Window) -> Vec<InlineGlyph> {
        use unicode_segmentation::UnicodeSegmentation;
        let mut glyphs = vec![];
        let mut breaks = unicode_linebreak::linebreaks(&self.text.body).map(|(i, _)| i).peekable();
        let mut offset = 0;
        for (run, style) in self.text.runs.iter().enumerate() {
            let code = self.code(run);
            let end = offset + style.len;
            let content = &self.text.body[offset..end];
            if content == "\n" {
                glyphs.push(InlineGlyph {
                    bytes: offset..end,
                    run,
                    width: px(0.),
                    break_after: true,
                    space: false,
                    newline: true,
                    closing: false,
                });
                offset = end;
                continue;
            }
            let mut style = style.clone();
            if code {
                style.font.weight = FontWeight::NORMAL
            }
            let shape = window.text_system().shape_line(
                content.replace('\n', " ").into(),
                px(if code { 13. } else { 14. }),
                &[style],
                None,
            );
            let mut positions = shape.runs.iter().flat_map(|r| r.glyphs.iter()).peekable();
            let mut left = px(0.);
            for (i, cluster) in content.grapheme_indices(true) {
                let stop = i + cluster.len();
                while positions.next_if(|g| g.index < stop).is_some() {}
                let right = positions.peek().map_or(shape.width, |g| g.position.x);
                let mut width = right - left;
                left = right;
                if code && i == 0 {
                    width += px(PAD);
                }
                if code && stop == content.len() {
                    width += px(PAD);
                }
                let bytes = offset + i..offset + stop;
                while breaks.next_if(|b| *b < bytes.end).is_some() {}
                let break_after = breaks.next_if_eq(&bytes.end).is_some();
                glyphs.push(InlineGlyph {
                    bytes,
                    run,
                    width,
                    break_after,
                    space: cluster == " ",
                    newline: cluster == "\n",
                    closing: closing(cluster),
                });
            }
            offset = end;
        }
        glyphs
    }
}

impl Element for InlineParagraph {
    type RequestLayoutState = Arc<Vec<InlineGlyph>>;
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
        _: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let glyphs = Arc::new(self.glyphs(window));
        let measure = glyphs.clone();
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        let layout = window.request_measured_layout(style, move |known, available, _, _| {
            let width = known.width.unwrap_or_else(|| match available.width {
                AvailableSpace::Definite(width) => width,
                _ => measure.iter().fold(px(0.), |sum, g| sum + g.width),
            });
            size(width, px(LEADING) * rows(&measure, width).len())
        });
        (layout, glyphs)
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        glyphs: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let mut elements = vec![];
        for (i, row) in rows(glyphs, bounds.size.width).into_iter().enumerate() {
            let mut origin = bounds.origin + point(px(0.), px(LEADING) * i);
            let mut at = row.start;
            while at < row.end {
                let run = glyphs[at].run;
                let start = glyphs[at].bytes.start;
                let first = at == 0 || glyphs[at - 1].run != run;
                let mut width = px(0.);
                while at < row.end && glyphs[at].run == run {
                    width += glyphs[at].width;
                    at += 1;
                }
                let end = glyphs[at - 1].bytes.end;
                let mut style = self.text.runs[run].clone();
                let code = self.code(run);
                style.len = end - start;
                style.background_color = None;
                if code {
                    style.font.weight = FontWeight::NORMAL;
                }
                if style.color == rgb(FG).into() {
                    style.color = rgb(0xe9eaec).into();
                }
                let text = Words::new(&self.place, start, self.text.body[start..end].to_owned())
                    .runs(vec![style])
                    .links(self.text.links_in(start..end, &self.place));
                let mut part = div()
                    .w(width)
                    .whitespace_nowrap()
                    .text_size(px(if code { 13. } else { 14. }))
                    .line_height(px(LEADING))
                    .when(code, |d| {
                        d.rounded(px(5.)).bg(rgb(CARD)).h(px(19.)).line_height(px(19.)).when(first, |d| d.pl(px(PAD)))
                    })
                    .child(text)
                    .into_any_element();
                let pos = if code { origin + point(px(0.), px(1.5)) } else { origin };
                part.prepaint_as_root(
                    pos,
                    size(AvailableSpace::Definite(width), AvailableSpace::Definite(px(LEADING))),
                    window,
                    cx,
                );
                elements.push(part);
                origin.x += width;
            }
        }
        elements
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        elements: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        for element in elements {
            element.paint(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::select;
    use super::{
        super::{Block, blocks},
        InlineGlyph, InlineParagraph, rows,
    };
    use gpui::{TestAppContext, px};

    #[gpui::test]
    fn compact_code_draws_at_measured_width_with_both_insets(cx: &mut TestAppContext) {
        use gpui::{AvailableSpace, point, size};
        let cx = cx.add_empty_window();
        let source = "Use `peer` or `split`.\nNext line.";
        let Block::Text(text) = blocks(source).remove(0) else { panic!() };
        let style = text.runs[1].clone();
        let expected = cx
            .update(|window, _| window.text_system().shape_line("peer".into(), px(13.), &[style], None).width)
            + px(12.);
        for width in [360., 320., 50.] {
            let Block::Text(text) = blocks(source).remove(0) else { panic!() };
            let (glyphs, parts) = cx.draw(
                point(px(0.), px(0.)),
                size(AvailableSpace::Definite(px(width)), AvailableSpace::MaxContent),
                |_, app| InlineParagraph { text, place: select::Selecting::new(app).place(0) },
            );
            let measured = glyphs.iter().filter(|g| g.run == 1).fold(px(0.), |sum, g| sum + g.width);
            assert!((measured - expected).abs() < px(0.01));
            assert!(parts.len() >= 5);
            assert!(rows(&glyphs, px(width)).len() >= 2);
        }
    }

    #[test]
    fn closing_punctuation_stays_with_the_code_before_it_when_a_row_breaks_there() {
        let glyph = |bytes: std::ops::Range<usize>, width: f32, closing: bool| InlineGlyph {
            bytes,
            run: 0,
            width: px(width),
            break_after: false,
            space: false,
            newline: false,
            closing,
        };
        // "abc" fills a 30 px row; ")" and "." would start the next one alone
        let glyphs = vec![
            glyph(0..1, 10., false),
            glyph(1..2, 10., false),
            glyph(2..3, 10., false),
            glyph(3..4, 5., true),
            glyph(4..5, 5., true),
        ];
        assert_eq!(rows(&glyphs, px(30.)), [0..2, 2..5]);
        // text without closing punctuation breaks where it did
        let glyphs =
            vec![glyph(0..1, 10., false), glyph(1..2, 10., false), glyph(2..3, 10., false), glyph(3..4, 10., false)];
        assert_eq!(rows(&glyphs, px(30.)), [0..3, 3..4]);
    }

    #[test]
    fn inline_wrapping_prefers_spaces_then_breaks_long_words() {
        let chars = "ab cdef\nx";
        let glyphs = chars
            .char_indices()
            .map(|(i, c)| InlineGlyph {
                bytes: i..i + 1,
                run: 0,
                width: px(5.),
                break_after: c == ' ',
                space: c == ' ',
                newline: c == '\n',
                closing: false,
            })
            .collect::<Vec<_>>();
        assert_eq!(rows(&glyphs, px(15.)), [0..3, 3..6, 6..7, 8..9]);
        assert_eq!(rows(&glyphs, px(35.)), [0..7, 8..9]);
        assert_eq!(rows(&glyphs, px(0.)).last(), Some(&(8..9)));
    }
}

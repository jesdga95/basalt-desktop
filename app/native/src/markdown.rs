// Text from the model is always painted as text. Inline images keep their alt text.
use super::{shell::*, *};
use basalt_desktop::entry::{Suggestion, suggestion};
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use std::ops::Range;

pub fn split<'a>(reasoning: &'a str, content: &'a str) -> (&'a str, &'a str, bool) {
    if !reasoning.is_empty() {
        return (reasoning, content, !content.is_empty());
    }
    if let Some(rest) = content.trim_start().strip_prefix("<think>") {
        return match rest.split_once("</think>") {
            Some((thought, body)) => (thought.trim(), body.trim_start(), true),
            None => (rest.trim(), "", false),
        };
    }
    ("", content, true)
}

#[derive(Default)]
struct Format {
    bold: usize,
    italic: usize,
    strike: usize,
    quote: usize,
    lists: Vec<Option<u64>>,
    link: Option<String>,
    image: usize,
}
#[derive(Default)]
struct Paragraph {
    body: String,
    runs: Vec<TextRun>,
    links: Vec<(Range<usize>, String)>,
    depth: usize,
    quote: bool,
}
impl Paragraph {
    fn add(&mut self, s: &str, fmt: &Format, code: bool) {
        if s.is_empty() {
            return;
        }
        let start = self.body.len();
        self.body.push_str(s);
        let mut face = font(if code { "Geist Mono" } else { "Geist" });
        if fmt.bold > 0 {
            face.weight = FontWeight::SEMIBOLD
        }
        if fmt.italic > 0 {
            face.style = FontStyle::Italic
        }
        self.quote = fmt.quote > 0;
        self.depth = fmt.lists.len().saturating_sub(1);
        let color = if let Some(link) = &fmt.link {
            self.links.push((start..self.body.len(), link.clone()));
            ACCENT
        } else if self.quote {
            SOFT
        } else {
            FG
        };
        self.runs.push(TextRun {
            len: s.len(),
            font: face,
            color: rgb(color).into(),
            background_color: code.then(|| rgb(HOVER).into()),
            underline: None,
            strikethrough: (fmt.strike > 0).then(StrikethroughStyle::default),
        })
    }
    fn view(self, id: String, compact: bool) -> Div {
        let styled = StyledText::new(self.body).with_runs(self.runs);
        let d = div()
            .text_size(px(if compact { 14. } else { 15. }))
            .line_height(px(if compact { 21.7 } else { 24. }))
            .min_w_0()
            .ml(px(18. * self.depth as f32))
            .when(self.quote, |d| d.pl(px(12.)).border_l_2().border_color(rgb(HOVER)));
        if self.links.is_empty() {
            return d.child(styled);
        }
        let (ranges, links): (Vec<_>, Vec<_>) = self.links.into_iter().unzip();
        d.child(
            InteractiveText::new(SharedString::from(id), styled)
                .on_click(ranges, move |i, _, cx| cx.open_url(&links[i])),
        )
    }
}
enum Block {
    Text(Paragraph),
    Code { lang: String, raw: String },
    Rule,
    Row(Vec<Paragraph>, bool),
}
fn flush(out: &mut Vec<Block>, line: &mut Paragraph) {
    if !line.body.is_empty() {
        out.push(Block::Text(std::mem::take(line)))
    }
}
fn blocks(source: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let mut fmt = Format::default();
    let mut line = Paragraph::default();
    let mut code: Option<(String, String)> = None;
    let mut cells = Vec::new();
    let opt = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    for event in Parser::new_ext(source, opt) {
        match event {
            Event::Start(tag) => match tag {
                Tag::Strong | Tag::Heading { .. } => fmt.bold += 1,
                Tag::Emphasis => fmt.italic += 1,
                Tag::Strikethrough => fmt.strike += 1,
                Tag::BlockQuote(_) => {
                    flush(&mut out, &mut line);
                    fmt.quote += 1
                }
                Tag::Link { dest_url, .. } => {
                    let lower = dest_url.to_ascii_lowercase();
                    if fmt.image == 0 && (lower.starts_with("http://") || lower.starts_with("https://")) {
                        fmt.link = Some(dest_url.to_string())
                    }
                }
                Tag::Image { .. } => fmt.image += 1,
                Tag::CodeBlock(kind) => {
                    flush(&mut out, &mut line);
                    let lang = match kind {
                        CodeBlockKind::Fenced(info) => info.split_whitespace().next().unwrap_or_default().to_string(),
                        _ => String::new(),
                    };
                    code = Some((lang, String::new()));
                }
                Tag::List(start) => {
                    flush(&mut out, &mut line);
                    fmt.lists.push(start)
                }
                Tag::Item => {
                    let marker = match fmt.lists.last_mut() {
                        Some(Some(n)) => {
                            let s = format!("{n}.  ");
                            *n = n.saturating_add(1);
                            s
                        }
                        _ => "•  ".into(),
                    };
                    line.add(&marker, &fmt, false)
                }
                Tag::TableHead => fmt.bold += 1,
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Heading(_) => {
                    fmt.bold -= 1;
                    flush(&mut out, &mut line)
                }
                TagEnd::Strong => fmt.bold -= 1,
                TagEnd::Emphasis => fmt.italic -= 1,
                TagEnd::Strikethrough => fmt.strike -= 1,
                TagEnd::BlockQuote(_) => {
                    flush(&mut out, &mut line);
                    fmt.quote -= 1
                }
                TagEnd::List(_) => {
                    fmt.lists.pop();
                }
                TagEnd::Link => fmt.link = None,
                TagEnd::Image => fmt.image -= 1,
                TagEnd::Paragraph | TagEnd::Item | TagEnd::HtmlBlock => flush(&mut out, &mut line),
                TagEnd::TableCell => cells.push(std::mem::take(&mut line)),
                TagEnd::TableHead | TagEnd::TableRow => {
                    let header = tag == TagEnd::TableHead;
                    if header {
                        fmt.bold -= 1
                    }
                    out.push(Block::Row(std::mem::take(&mut cells), header));
                }
                TagEnd::CodeBlock => {
                    if let Some((lang, mut raw)) = code.take() {
                        if raw.ends_with('\n') {
                            raw.pop();
                        }
                        out.push(Block::Code { lang, raw });
                    }
                }
                _ => {}
            },
            Event::Text(s) => {
                if let Some((_, raw)) = &mut code {
                    raw.push_str(&s)
                } else {
                    line.add(&s, &fmt, false)
                }
            }
            Event::Html(s) | Event::InlineHtml(s) => line.add(&s, &fmt, false),
            Event::Code(s) => line.add(&s, &fmt, true),
            Event::SoftBreak | Event::HardBreak => line.add("\n", &fmt, false),
            Event::Rule => {
                flush(&mut out, &mut line);
                out.push(Block::Rule)
            }
            Event::TaskListMarker(done) => line.add(if done { "[x] " } else { "[ ] " }, &fmt, true),
            _ => {}
        }
    }
    flush(&mut out, &mut line);
    out
}
fn fence(id: String, lang: String, raw: String, cx: &Cx) -> Div {
    let config = suggestion(&raw);
    let code = if matches!(lang.as_str(), "diff" | "patch") {
        code_block(&raw)
    } else {
        label(raw.clone(), 13., FG).font_family("Geist Mono").p(px(12.)).bg(rgb(0x121315))
    };
    let copy = control("copy", "Copy")
        .id(SharedString::from(format!("{id}-copy")))
        .cursor_pointer()
        .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(raw.clone())));
    let bar = row()
        .gap(px(8.))
        .px(px(8.))
        .py(px(4.))
        .child(label(lang, 12., SOFT).flex_1().truncate())
        .child(copy)
        .when_some(config, |d, cfg| {
            let title = match cfg {
                Suggestion::Config(_) => "Use in the editor",
                Suggestion::Entry(_) => "Save to config",
            };
            d.child(action(cx, SharedString::from(format!("{id}-review")), control("", title), move |s| s.review(&cfg)))
        });
    col().overflow_hidden().rounded_md().bg(rgb(CARD)).child(code).child(bar)
}
pub fn render(source: &str, turn: &str, cx: &Cx) -> Div {
    message(source, turn, false, cx)
}
pub fn message(source: &str, turn: &str, compact: bool, cx: &Cx) -> Div {
    col().w_full().min_w_0().gap(px(8.)).children(blocks(source).into_iter().enumerate().map(|(i, b)| {
        let id = format!("{turn}-{i}");
        match b {
            Block::Text(p) => p.view(id, compact),
            Block::Code { lang, raw } => fence(id, lang, raw, cx),
            Block::Rule => div().h(px(1.)).bg(rgb(HOVER)),
            Block::Row(cells, header) => {
                row().items_start().border_b_1().border_color(rgb(HOVER)).when(header, |d| d.bg(rgb(CARD))).children(
                    cells
                        .into_iter()
                        .enumerate()
                        .map(|(j, p)| div().min_w_0().flex_1().px(px(6.)).child(p.view(format!("{id}-{j}"), compact))),
                )
            }
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::{Block, blocks, split};
    #[test]
    fn only_http_links_are_active_and_html_remains_literal() {
        let data = blocks(
            "**Test** [ok](https://example.org) [no](file:///tmp/a) ![label](https://example.org/image) <b>literal</b>",
        );
        let Block::Text(p) = &data[0] else { panic!() };
        assert_eq!(p.links.len(), 1);
        assert_eq!(&p.body[p.links[0].0.clone()], "ok");
        assert_eq!(p.body, "Test ok no label <b>literal</b>");
        assert_eq!(p.runs.iter().map(|r| r.len).sum::<usize>(), p.body.len());
    }
    #[test]
    fn code_is_kept_verbatim_and_tables_remain_structured() {
        let data = blocks("~~~diff example\n-a\n+b\n~~~\n\n|A|B|\n|---|---|\n|1|2|");
        assert!(matches!(&data[0],Block::Code{lang,raw} if lang=="diff"&&raw=="-a\n+b"));
        assert!(matches!(&data[1],Block::Row(row,true) if row.len()==2));
        assert!(matches!(&data[2],Block::Row(row,false) if row[0].body=="1"));
    }
    #[test]
    fn leading_thoughts_never_leak_into_the_answer() {
        assert_eq!(split("", "  <think> x"), ("x", "", false));
        assert_eq!(split("", "<think> x </think>\nY"), ("x", "Y", true));
        assert_eq!(split("explicit", ""), ("explicit", "", false));
    }
}

//! Markdown for chat answers: CommonMark parsed to a short block list the chat page draws with GPUI text.
//! Code fences keep their lines verbatim; links keep their target for the status line (opening them needs a
//! browser, which the GPUI app does not embed).

use pulldown_cmark::{Event, Parser, Tag, TagEnd};

#[derive(Debug, Clone, Default)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub link: Option<String>,
}

#[derive(Debug, Clone)]
pub enum Block {
    Paragraph(Vec<Span>),
    Heading(u8, Vec<Span>),
    Code(String),
    Item(Vec<Span>),
    Quote(Vec<Span>),
    Rule,
}

#[derive(Default, Clone, Copy)]
struct Style {
    bold: bool,
    italic: bool,
    code: bool,
}

fn push_text(out: &mut Vec<Span>, style: Style, link: &Option<String>, text: &str) {
    if text.is_empty() {
        return;
    }
    out.push(Span {
        text: text.to_string(),
        bold: style.bold,
        italic: style.italic,
        code: style.code,
        link: link.clone(),
    });
}

/// Parse markdown into blocks. Inline styles are flat per span (bold inside a link stays bold, and so on).
pub fn parse(markdown: &str) -> Vec<Block> {
    let mut blocks: Vec<Block> = Vec::new();
    let mut current: Vec<Span> = Vec::new();
    let mut style = Style::default();
    let mut link: Option<String> = None;
    let mut heading: Option<u8> = None;
    let mut in_code = false;
    let mut code_buf = String::new();
    let mut in_list_item = false;
    let mut in_quote = false;

    let flush =
        |blocks: &mut Vec<Block>, current: &mut Vec<Span>, heading: &Option<u8>, in_list_item: bool, in_quote: bool| {
            if current.is_empty() {
                return;
            }
            let spans = std::mem::take(current);
            if let Some(level) = heading {
                blocks.push(Block::Heading(*level, spans));
            } else if in_list_item {
                blocks.push(Block::Item(spans));
            } else if in_quote {
                blocks.push(Block::Quote(spans));
            } else {
                blocks.push(Block::Paragraph(spans));
            }
        };

    for event in Parser::new(markdown) {
        match event {
            Event::Start(Tag::Paragraph) => {}
            Event::End(TagEnd::Paragraph) => flush(&mut blocks, &mut current, &heading, in_list_item, in_quote),
            Event::Start(Tag::Heading { level, .. }) => {
                heading = Some(match level {
                    pulldown_cmark::HeadingLevel::H1 => 1,
                    pulldown_cmark::HeadingLevel::H2 => 2,
                    pulldown_cmark::HeadingLevel::H3 => 3,
                    _ => 4,
                })
            }
            Event::End(TagEnd::Heading(_)) => {
                flush(&mut blocks, &mut current, &heading, in_list_item, in_quote);
                heading = None;
            }
            Event::Start(Tag::CodeBlock(_)) => {
                in_code = true;
                code_buf.clear();
            }
            Event::End(TagEnd::CodeBlock) => {
                if in_code {
                    blocks.push(Block::Code(code_buf.trim_end_matches('\n').to_string()));
                }
                in_code = false;
            }
            Event::Start(Tag::List(_)) => {}
            Event::Start(Tag::Item) => {
                in_list_item = true;
            }
            Event::End(TagEnd::Item) => flush(&mut blocks, &mut current, &heading, true, in_quote),
            Event::Start(Tag::BlockQuote(_)) => in_quote = true,
            Event::End(TagEnd::BlockQuote(_)) => {
                flush(&mut blocks, &mut current, &heading, in_list_item, true);
                in_quote = false;
            }
            Event::Start(Tag::Strong) => style.bold = true,
            Event::End(TagEnd::Strong) => style.bold = false,
            Event::Start(Tag::Emphasis) => style.italic = true,
            Event::End(TagEnd::Emphasis) => style.italic = false,
            Event::Start(Tag::Link { dest_url, .. }) => link = Some(dest_url.to_string()),
            Event::End(TagEnd::Link) => link = None,
            Event::Start(Tag::Strikethrough) => style.italic = true,
            Event::End(TagEnd::Strikethrough) => style.italic = false,
            Event::Start(Tag::Image { .. }) => {}
            Event::End(TagEnd::Image) => {}
            Event::Rule => blocks.push(Block::Rule),
            Event::SoftBreak => push_text(&mut current, style, &link, " "),
            Event::HardBreak => push_text(&mut current, style, &link, "\n"),
            Event::Text(text) => {
                if in_code {
                    code_buf.push_str(&text);
                } else {
                    push_text(&mut current, style, &link, &text);
                }
            }
            Event::Code(text) => push_text(&mut current, Style { code: true, ..style }, &link, &text),
            Event::InlineMath(text) | Event::DisplayMath(text) => push_text(&mut current, style, &link, &text),
            Event::Html(_) | Event::InlineHtml(_) | Event::FootnoteReference(_) => {}
            Event::Start(_) | Event::End(_) => {}
            Event::TaskListMarker(_) => {}
        }
    }
    flush(&mut blocks, &mut current, &heading, in_list_item, in_quote);
    if in_code && !code_buf.is_empty() {
        blocks.push(Block::Code(code_buf.trim_end_matches('\n').to_string()));
    }
    blocks
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(blocks: &[Block]) -> Vec<String> {
        blocks
            .iter()
            .flat_map(|b| match b {
                Block::Paragraph(s) | Block::Item(s) | Block::Quote(s) | Block::Heading(_, s) => {
                    s.iter().map(|x| x.text.clone()).collect()
                }
                Block::Code(c) => vec![c.clone()],
                Block::Rule => vec!["---".into()],
            })
            .collect()
    }

    #[test]
    fn parses_blocks_and_styles() {
        let blocks = parse("# Title\n\nHello **bold** and `code`.\n\n- one\n- two\n\n```rust\nfn main() {}\n```\n");
        assert!(matches!(blocks[0], Block::Heading(1, _)));
        assert!(texts(&blocks).iter().any(|t| t == "bold"));
        assert!(blocks.iter().any(|b| matches!(b, Block::Code(c) if c.contains("fn main"))));
        assert_eq!(blocks.iter().filter(|b| matches!(b, Block::Item(_))).count(), 2);
    }
}

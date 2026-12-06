use pulldown_cmark::{Event, Options, Parser, Tag};
use std::ops::Range;

pub(super) enum Block {
    Paragraph(Vec<Inline>),
    Heading(u8, Vec<Inline>),
    Rule,
    Literal(String),
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct InlineStyle {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
}

pub(super) struct Inline {
    pub text: String,
    pub style: InlineStyle,
}

struct Element<'a> {
    event: Event<'a>,
    range: Range<usize>,
    children: Vec<Element<'a>>,
}

pub(super) fn document(source: &str) -> Vec<Block> {
    let mut stack = Vec::<Element<'_>>::new();
    let mut roots = Vec::new();
    for (event, range) in Parser::new_ext(source, Options::ENABLE_STRIKETHROUGH).into_offset_iter()
    {
        let element = match event {
            Event::Start(_) => {
                stack.push(Element {
                    event,
                    range,
                    children: Vec::new(),
                });
                continue;
            }
            Event::End(_) => {
                let mut element = stack
                    .pop()
                    .unwrap_or_else(|| panic!("Markdown end tag has no start"));
                element.range.end = element.range.end.max(range.end);
                element
            }
            _ => Element {
                event,
                range,
                children: Vec::new(),
            },
        };
        if let Some(parent) = stack.last_mut() {
            parent.children.push(element);
        } else {
            roots.push(element);
        }
    }
    assert!(stack.is_empty(), "Markdown parser left unclosed elements");
    roots.iter().map(|element| block(element, source)).collect()
}

fn block(element: &Element<'_>, source: &str) -> Block {
    let inline = || {
        let mut runs = Vec::new();
        inlines(&element.children, source, InlineStyle::default(), &mut runs);
        runs
    };
    match &element.event {
        Event::Start(Tag::Paragraph) => Block::Paragraph(inline()),
        Event::Start(Tag::Heading { level, .. }) => Block::Heading(*level as u8, inline()),
        Event::Rule => Block::Rule,
        _ => Block::Literal(source[element.range.clone()].to_owned()),
    }
}

fn inlines(elements: &[Element<'_>], source: &str, style: InlineStyle, runs: &mut Vec<Inline>) {
    for element in elements {
        let mut local = style;
        let text = match &element.event {
            Event::Start(tag @ (Tag::Strong | Tag::Emphasis | Tag::Strikethrough)) => {
                match tag {
                    Tag::Strong => local.bold = true,
                    Tag::Emphasis => local.italic = true,
                    Tag::Strikethrough => local.strike = true,
                    _ => unreachable!("Expected an inline style"),
                }
                inlines(&element.children, source, local, runs);
                continue;
            }
            Event::Text(text) | Event::InlineHtml(text) | Event::Html(text) => text.as_ref(),
            Event::Code(text) => {
                local.code = true;
                text.as_ref()
            }
            Event::SoftBreak => " ",
            Event::HardBreak => "\n",
            _ => &source[element.range.clone()],
        };
        if let Some(previous) = runs.last_mut().filter(|previous| previous.style == local) {
            previous.text.push_str(text);
        } else if !text.is_empty() {
            runs.push(Inline {
                text: text.to_owned(),
                style: local,
            });
        }
    }
}

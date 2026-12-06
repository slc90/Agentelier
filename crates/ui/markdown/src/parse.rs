use pulldown_cmark::{Alignment, Event, Options, Parser, Tag};
use std::ops::Range;
use std::sync::Arc;

pub(super) enum Block {
    Paragraph(Vec<Inline>),
    Heading(u8, Vec<Inline>),
    Rule,
    Literal(String),
    Code(String),
    Table(Table),
    Quote(Vec<Block>),
    List {
        start: Option<u64>,
        items: Vec<ListItem>,
    },
}

pub(super) struct Table {
    pub alignments: Vec<Alignment>,
    pub rows: Vec<Vec<Vec<Inline>>>,
}

pub(super) struct ListItem {
    pub checked: Option<bool>,
    pub blocks: Vec<Block>,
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
    pub link: Option<Arc<crate::link::Link>>,
}

struct Element<'a> {
    event: Event<'a>,
    range: Range<usize>,
    children: Vec<Element<'a>>,
}

pub(super) fn document(source: &str) -> Vec<Block> {
    let mut stack = Vec::<Element<'_>>::new();
    let mut roots = Vec::new();
    let options =
        Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS | Options::ENABLE_TABLES;
    for (event, range) in Parser::new_ext(source, options).into_offset_iter() {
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
    blocks(&roots, source)
}

fn blocks(mut elements: &[Element<'_>], source: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    while let Some((first, rest)) = elements.split_first() {
        if inline_event(&first.event) {
            // Tight lists omit paragraph events around their text.
            let end = elements
                .iter()
                .take_while(|element| inline_event(&element.event))
                .count();
            let (paragraph, rest) = elements.split_at(end);
            let mut runs = Vec::new();
            inlines(paragraph, source, InlineStyle::default(), None, &mut runs);
            if !runs.is_empty() {
                blocks.push(Block::Paragraph(runs));
            }
            elements = rest;
        } else {
            blocks.push(block(first, source));
            elements = rest;
        }
    }
    blocks
}

fn inline_event(event: &Event<'_>) -> bool {
    matches!(
        event,
        Event::Text(_)
            | Event::Code(_)
            | Event::InlineHtml(_)
            | Event::SoftBreak
            | Event::HardBreak
            | Event::TaskListMarker(_)
            | Event::Start(
                Tag::Strong
                    | Tag::Emphasis
                    | Tag::Strikethrough
                    | Tag::Link { .. }
                    | Tag::Image { .. }
            )
    )
}

fn block(element: &Element<'_>, source: &str) -> Block {
    let inline = || {
        let mut runs = Vec::new();
        inlines(
            &element.children,
            source,
            InlineStyle::default(),
            None,
            &mut runs,
        );
        runs
    };
    match &element.event {
        Event::Start(Tag::Paragraph) => Block::Paragraph(inline()),
        Event::Start(Tag::Heading { level, .. }) => Block::Heading(*level as u8, inline()),
        Event::Start(Tag::BlockQuote(_)) => Block::Quote(blocks(&element.children, source)),
        Event::Start(Tag::Table(alignments)) => Block::Table(Table {
            alignments: alignments.clone(),
            rows: element
                .children
                .iter()
                .map(|row| {
                    row.children
                        .iter()
                        .map(|cell| {
                            let mut runs = Vec::new();
                            inlines(
                                &cell.children,
                                source,
                                InlineStyle::default(),
                                None,
                                &mut runs,
                            );
                            runs
                        })
                        .collect()
                })
                .collect(),
        }),
        Event::Start(Tag::CodeBlock(_)) => Block::Code(
            element
                .children
                .iter()
                .filter_map(|element| match &element.event {
                    Event::Text(text) => Some(text.as_ref()),
                    _ => None,
                })
                .collect(),
        ),
        Event::Start(Tag::List(start)) => Block::List {
            start: *start,
            items: element
                .children
                .iter()
                .map(|item| list_item(item, source))
                .collect(),
        },
        Event::Rule => Block::Rule,
        _ => Block::Literal(source[element.range.clone()].to_owned()),
    }
}

fn list_item(item: &Element<'_>, source: &str) -> ListItem {
    assert!(
        matches!(item.event, Event::Start(Tag::Item)),
        "List contains a non-item element"
    );
    let checked = item.children.first().and_then(|first| {
        let marker = if matches!(first.event, Event::Start(Tag::Paragraph)) {
            first.children.first()?
        } else {
            first
        };
        match marker.event {
            Event::TaskListMarker(checked) => Some(checked),
            _ => None,
        }
    });
    ListItem {
        checked,
        blocks: blocks(&item.children, source),
    }
}

fn inlines(
    elements: &[Element<'_>],
    source: &str,
    style: InlineStyle,
    link: Option<&Arc<crate::link::Link>>,
    runs: &mut Vec<Inline>,
) {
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
                inlines(&element.children, source, local, link, runs);
                continue;
            }
            Event::Start(Tag::Link { dest_url, .. }) => {
                let target = dest_url.as_ref();
                let active = crate::link::supported(target).then(|| {
                    Arc::new(crate::link::Link {
                        offset: element.range.start,
                        target: target.to_owned(),
                    })
                });
                let mut label = Vec::new();
                inlines(
                    &element.children,
                    source,
                    local,
                    active.as_ref(),
                    &mut label,
                );
                if label.is_empty() {
                    push_inline(runs, target, local, active.as_ref());
                } else {
                    let already_visible = label.len() == 1 && label[0].text == target;
                    runs.extend(label);
                    if active.is_none() && !already_visible {
                        push_inline(runs, &format!(" ({target})"), local, None);
                    }
                }
                continue;
            }
            Event::Text(text) | Event::InlineHtml(text) | Event::Html(text) => text.as_ref(),
            Event::Code(text) => {
                local.code = true;
                text.as_ref()
            }
            Event::SoftBreak => " ",
            Event::HardBreak => "\n",
            Event::TaskListMarker(_) => continue,
            _ => &source[element.range.clone()],
        };
        push_inline(runs, text, local, link);
    }
}

fn push_inline(
    runs: &mut Vec<Inline>,
    text: &str,
    style: InlineStyle,
    link: Option<&Arc<crate::link::Link>>,
) {
    if let Some(previous) = runs
        .last_mut()
        .filter(|previous| previous.style == style && previous.link.as_ref() == link)
    {
        previous.text.push_str(text);
    } else if !text.is_empty() {
        runs.push(Inline {
            text: text.to_owned(),
            style,
            link: link.cloned(),
        });
    }
}

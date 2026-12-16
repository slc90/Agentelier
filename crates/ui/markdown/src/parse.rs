use pulldown_cmark::{Alignment, CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use std::borrow::Cow;
use std::ops::Range;
use std::sync::Arc;

const OPTIONS: Options = Options::ENABLE_STRIKETHROUGH
    .union(Options::ENABLE_TASKLISTS)
    .union(Options::ENABLE_TABLES)
    .union(Options::ENABLE_MATH)
    .union(Options::ENABLE_CJK_FRIENDLY_EMPHASIS);

pub(super) enum Block {
    Paragraph(Vec<Inline>),
    Heading(u8, Vec<Inline>),
    Rule,
    Literal(String),
    Code(String),
    Mermaid(String),
    Formula {
        latex: String,
        original: String,
    },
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
    pub latex: Option<String>,
    pub image: Option<crate::ImageReference>,
}

struct Element<'a> {
    event: Event<'a>,
    range: Range<usize>,
    children: Vec<Element<'a>>,
}

pub(super) fn document(source: &str, visible: Range<usize>) -> Vec<Block> {
    let input = bracket_math(source);
    let mut stack = Vec::<Element<'_>>::new();
    let mut roots = Vec::new();
    for (event, range) in Parser::new_ext(&input, OPTIONS).into_offset_iter() {
        let event = match event {
            Event::DisplayMath(latex) if source[range.clone()].starts_with("\\(") => {
                Event::InlineMath(latex)
            }
            event => event,
        };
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
    roots.retain(|root| root.range.start >= visible.start && root.range.end <= visible.end);
    blocks(&roots, source)
}

pub fn top_level_paragraphs(source: &str) -> Vec<Range<usize>> {
    let input = bracket_math(source);
    let mut depth = 0;
    let mut paragraphs = Vec::new();
    for (event, range) in Parser::new_ext(&input, OPTIONS).into_offset_iter() {
        match event {
            Event::Start(tag) => {
                if depth == 0 && matches!(tag, Tag::Paragraph) {
                    paragraphs.push(range);
                }
                depth += 1;
            }
            Event::End(_) => depth -= 1,
            _ => {}
        }
    }
    paragraphs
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
            push_paragraph(paragraph, source, &mut blocks);
            elements = rest;
        } else {
            if matches!(first.event, Event::Start(Tag::Paragraph)) {
                push_paragraph(&first.children, source, &mut blocks);
            } else {
                blocks.push(block(first, source));
            }
            elements = rest;
        }
    }
    blocks
}

fn push_paragraph(nodes: &[Element<'_>], source: &str, blocks: &mut Vec<Block>) {
    let mut start = 0;
    for (index, node) in nodes.iter().enumerate() {
        if let Event::DisplayMath(latex) = &node.event {
            push_prose(&nodes[start..index], source, blocks);
            blocks.push(Block::Formula {
                latex: latex.to_string(),
                original: source[node.range.clone()].to_owned(),
            });
            start = index + 1;
        }
    }
    push_prose(&nodes[start..], source, blocks);
}

fn push_prose(nodes: &[Element<'_>], source: &str, blocks: &mut Vec<Block>) {
    let mut runs = Vec::new();
    inlines(nodes, source, InlineStyle::default(), None, &mut runs);
    if !runs.is_empty() {
        blocks.push(Block::Paragraph(runs));
    }
}

fn inline_event(event: &Event<'_>) -> bool {
    matches!(
        event,
        Event::Text(_)
            | Event::Code(_)
            | Event::InlineMath(_)
            | Event::DisplayMath(_)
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
        Event::Start(Tag::CodeBlock(kind)) => {
            let text = element
                .children
                .iter()
                .filter_map(|element| match &element.event {
                    Event::Text(text) => Some(text.as_ref()),
                    _ => None,
                })
                .collect();
            if matches!(kind, CodeBlockKind::Fenced(language)
                if language.split_ascii_whitespace().next().is_some_and(|name| name.eq_ignore_ascii_case("mermaid")))
            {
                Block::Mermaid(text)
            } else {
                Block::Code(text)
            }
        }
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
            Event::Start(Tag::Link {
                dest_url, title, ..
            }) => {
                let target = dest_url.as_ref();
                let active = crate::link::supported(target).then(|| {
                    Arc::new(crate::link::Link {
                        offset: element.range.start,
                        target: target.to_owned(),
                        preview: crate::link::preview_text(target, title),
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
                let local_path = crate::link::local_path(target);
                if local_path {
                    for run in &mut label {
                        if run.text.contains("%20") {
                            run.text = run.text.replace("%20", " ");
                        }
                    }
                }
                if label.is_empty() {
                    let visible = if local_path {
                        Cow::Owned(target.replace("%20", " "))
                    } else {
                        Cow::Borrowed(target)
                    };
                    push_inline(runs, &visible, local, active.as_ref());
                } else {
                    let already_visible = label.len() == 1 && label[0].text == target;
                    runs.extend(label);
                    if !local_path && active.is_none() && !already_visible {
                        push_inline(runs, &format!(" ({target})"), local, None);
                    }
                }
                continue;
            }
            Event::Start(Tag::Image { dest_url, .. }) => {
                let mut description = Vec::new();
                inlines(
                    &element.children,
                    source,
                    InlineStyle::default(),
                    None,
                    &mut description,
                );
                let description = description.into_iter().map(|part| part.text).collect();
                runs.push(Inline {
                    text: String::new(),
                    style: local,
                    link: None,
                    latex: None,
                    image: Some(crate::ImageReference {
                        target: dest_url.to_string(),
                        description,
                    }),
                });
                continue;
            }
            Event::Text(text) | Event::InlineHtml(text) | Event::Html(text) => text.as_ref(),
            Event::Code(text) => {
                local.code = true;
                text.as_ref()
            }
            Event::InlineMath(latex) => {
                let original = &source[element.range.clone()];
                if original.starts_with('$')
                    && source
                        .as_bytes()
                        .get(element.range.end)
                        .is_some_and(u8::is_ascii_digit)
                {
                    original
                } else {
                    runs.push(Inline {
                        text: original.to_owned(),
                        style: local,
                        link: link.cloned(),
                        latex: Some(latex.to_string()),
                        image: None,
                    });
                    continue;
                }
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
    if let Some(previous) = runs.last_mut().filter(|previous| {
        previous.style == style
            && previous.link.as_ref() == link
            && previous.latex.is_none()
            && previous.image.is_none()
    }) {
        previous.text.push_str(text);
    } else if !text.is_empty() {
        runs.push(Inline {
            text: text.to_owned(),
            style,
            link: link.cloned(),
            latex: None,
            image: None,
        });
    }
}

fn bracket_math(source: &str) -> Cow<'_, str> {
    let mut result = Cow::Borrowed(source);
    if !source.contains("\\[") && !source.contains("\\(") {
        return result;
    }
    let bytes = source.as_bytes();
    let mut opening = None;
    let mut substitutions = Vec::new();
    let mut literal = 0_usize;
    for (event, range) in Parser::new_ext(source, OPTIONS).into_offset_iter() {
        match event {
            Event::Start(
                Tag::CodeBlock(_) | Tag::HtmlBlock | Tag::Link { .. } | Tag::Image { .. },
            ) => {
                literal += 1;
                opening = None;
            }
            Event::End(TagEnd::CodeBlock | TagEnd::HtmlBlock | TagEnd::Link | TagEnd::Image) => {
                literal = literal.saturating_sub(1);
            }
            Event::End(
                TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::Item | TagEnd::TableCell,
            )
            | Event::Code(_)
            | Event::InlineHtml(_)
            | Event::InlineMath(_)
            | Event::DisplayMath(_)
            | Event::Rule => opening = None,
            Event::Text(_) if literal == 0 => {
                let Some(start) = range.start.checked_sub(1) else {
                    continue;
                };
                if bytes.get(start) != Some(&b'\\') || escaped(bytes, start) {
                    continue;
                }
                match bytes.get(range.start).copied() {
                    Some(b'[') => opening = Some((start, b']')),
                    Some(b'(') => opening = Some((start, b')')),
                    Some(close @ (b']' | b')'))
                        if let Some((open, expected)) = opening
                            && close == expected =>
                    {
                        // Equal-length replacements keep the parser offsets aligned with the reply source.
                        opening = None;
                        let normalized = result.to_mut();
                        normalized.replace_range(open..open + 2, "$$");
                        normalized.replace_range(start..start + 2, "$$");
                        substitutions.push(open..start + 2);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    if let Cow::Owned(normalized) = &mut result {
        let mut confirmed = Parser::new_ext(normalized, OPTIONS)
            .into_offset_iter()
            .filter_map(|(event, range)| matches!(event, Event::DisplayMath(_)).then_some(range))
            .peekable();
        let mut rejected = Vec::new();
        for range in substitutions {
            while confirmed
                .next_if(|candidate| candidate.start < range.start)
                .is_some()
            {}
            if confirmed.next_if(|candidate| *candidate == range).is_none() {
                rejected.push(range);
            }
        }
        drop(confirmed);
        for range in rejected {
            let open = range.start..range.start + 2;
            let close = range.end - 2..range.end;
            normalized.replace_range(open.clone(), &source[open]);
            normalized.replace_range(close.clone(), &source[close]);
        }
    }
    result
}

fn escaped(bytes: &[u8], start: usize) -> bool {
    bytes[..start]
        .iter()
        .rev()
        .take_while(|byte| **byte == b'\\')
        .count()
        % 2
        != 0
}

#[test]
fn bold_quoted_text_next_to_chinese_characters() {
    let source = "个**「Lumi 的工作现场」**。";
    let blocks = document(source, 0..source.len());
    let [Block::Paragraph(runs)] = blocks.as_slice() else {
        panic!("expected one paragraph");
    };
    assert_eq!(
        runs.iter()
            .map(|run| (run.text.as_str(), run.style.bold))
            .collect::<Vec<_>>(),
        [("个", false), ("「Lumi 的工作现场」", true), ("。", false)]
    );
}

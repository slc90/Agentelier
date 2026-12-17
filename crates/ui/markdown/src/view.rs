use crate::{
    image_reference::{ResolvedImage, resolved_image_scene},
    math,
    parse::{self, Block, Inline, InlineStyle, ListItem, Table},
};
use bevy::prelude::*;
use bevy::text::{
    FontSource, FontStyle, FontWeight, Justify, LineBreak, LineHeight, Strikethrough,
};
use bevy_widgetry::text::{
    WidgetryText, WidgetryTextColorOverrides, WidgetryTextStateColorOverrides,
};
use latex_rust::MathStyle;
use pulldown_cmark::Alignment;
use std::collections::BTreeMap;

pub(super) const BODY_SIZE: f32 = 20.0;
const HEADING_SIZES: [f32; 6] = [32.0, 28.0, 24.0, 22.0, 22.0, 22.0];
const PARAGRAPH_GAP: f32 = 10.0;
const BLOCK_GAP: f32 = 14.0;
const RULE_SPACE: f32 = 8.0;
const RULE_WIDTH: f32 = 1.0;
pub(super) const INK: Color = Color::srgb_u8(0x2B, 0x21, 0x38);
const INLINE_CODE: Color = Color::srgb_u8(0x77, 0x24, 0x49);
const RULE_INK: Color = Color::srgb_u8(0xB9, 0x97, 0xAA);
const QUOTE_INSET: f32 = 16.0;
const QUOTE_BORDER: f32 = 3.0;
const QUOTE_GAP: f32 = 8.0;
const LIST_INDENT: f32 = 20.0;
const MARKER_GAP: f32 = 8.0;
const LIST_ITEM_GAP: f32 = 6.0;
const TASK_BOX: f32 = LIST_INDENT - MARKER_GAP;
const TASK_BOX_TOP: f32 = 3.0;
const TASK_BORDER: f32 = 1.0;
const CELL_INSET_X: f32 = 8.0;
const CELL_INSET_Y: f32 = 4.0;
const DISPLAY_FORMULA_SIZE: f32 = 24.0;

pub fn message_ink() -> impl Scene {
    let colors = WidgetryTextColorOverrides {
        normal: WidgetryTextStateColorOverrides {
            foreground: Some(INK),
        },
        ..default()
    };
    bsn! { @WidgetryText { @colors: colors } }
}

pub fn scene(source: &str, font: &Handle<Font>) -> impl Scene + use<> {
    scene_range(source, 0..source.len(), font)
}

pub fn scene_range(
    source: &str,
    range: std::ops::Range<usize>,
    font: &Handle<Font>,
) -> impl Scene + use<> {
    styled_scene(source, range, RenderStyle::ordinary(font))
}

pub fn embedded_scene(
    source: &str,
    range: std::ops::Range<usize>,
    font: &Handle<Font>,
    embeds: &crate::EmbedResolver,
) -> impl Scene + use<> {
    styled_scene(
        source,
        range,
        RenderStyle {
            embeds: Some(embeds),
            ..RenderStyle::ordinary(font)
        },
    )
}

#[derive(Component)]
pub struct PlainSource(pub String);

pub fn plain_embedded_scene(
    text: String,
    font: &Handle<Font>,
    embeds: &crate::EmbedResolver,
) -> impl Scene + use<> {
    let run = Inline {
        text: text.clone(),
        style: InlineStyle::default(),
        link: None,
        latex: None,
        image: None,
    };
    let flow = paragraph(
        vec![run],
        RenderStyle {
            embeds: Some(embeds),
            ..RenderStyle::ordinary(font)
        },
        BODY_SIZE,
        false,
    );
    bsn! { Name("ChatUserNote") template(move |_|Ok(PlainSource(text.clone()))) @{flow} }
}

pub fn artifact_scene(
    source: &str,
    font: &Handle<Font>,
    ink: Option<Color>,
    images: &BTreeMap<String, ResolvedImage>,
) -> impl Scene + use<> {
    let style = RenderStyle {
        font,
        ink: ink.unwrap_or(INK),
        images: Some(images),
        embeds: None,
    };
    styled_scene(source, 0..source.len(), style)
}

#[derive(Clone, Copy)]
struct RenderStyle<'a> {
    font: &'a Handle<Font>,
    ink: Color,
    embeds: Option<&'a crate::EmbedResolver<'a>>,
    images: Option<&'a BTreeMap<String, ResolvedImage>>,
}

impl<'a> RenderStyle<'a> {
    fn ordinary(font: &'a Handle<Font>) -> Self {
        Self {
            font,
            ink: INK,
            images: None,
            embeds: None,
        }
    }
}

#[derive(Component)]
pub struct SingleParagraph;

fn styled_scene(
    source: &str,
    range: std::ops::Range<usize>,
    style: RenderStyle,
) -> impl Scene + use<> {
    let document = parse::document(source, range);
    // Let a single paragraph contribute its intrinsic width to a compact chat bubble.
    let compact = style.images.is_none()
        && matches!(document.as_slice(),
        [Block::Paragraph(runs)] if runs.iter().all(|run| run.image.is_none()));
    let single = compact.then_some(bsn! { template(|_| Ok(SingleParagraph)) });
    let blocks = block_scenes(document, style);
    bsn! {
        Name("ChatMarkdown")
        @column() @single
        Children [{blocks}]
    }
}

fn column() -> impl Scene {
    bsn! {
        Node { width: percent(100), min_width: px(0), flex_direction: FlexDirection::Column }
    }
}

fn block_scenes(blocks: Vec<Block>, style: RenderStyle) -> Vec<Box<dyn Scene>> {
    let mut after_paragraph = false;
    blocks
        .into_iter()
        .enumerate()
        .map(|(index, block)| {
            let paragraph = matches!(&block, Block::Paragraph(_));
            let gap = if index == 0 {
                0.0
            } else if after_paragraph && paragraph {
                PARAGRAPH_GAP
            } else {
                BLOCK_GAP
            };
            after_paragraph = paragraph;
            let content = block_scene(block, style);
            Box::new(bsn! { @{content} Node { margin: UiRect::top(px(gap)) } }) as Box<dyn Scene>
        })
        .collect()
}

fn block_scene(block: Block, style: RenderStyle) -> Box<dyn Scene> {
    match block {
        Block::Paragraph(runs) => paragraph(runs, style, BODY_SIZE, false),
        Block::Heading(level, runs) => {
            paragraph(runs, style, HEADING_SIZES[usize::from(level - 1)], true)
        }
        Block::Literal(text) => literal_scene(text, style),
        Block::Formula { latex, original } => {
            math::render(&latex, DISPLAY_FORMULA_SIZE, MathStyle::Display)
                .map_or_else(|| literal_scene(original, style), math::display)
        }
        Block::Code(text) => Box::new(crate::code::scene(text, style.font)),
        Block::Mermaid(text) => Box::new(crate::diagram::scene(text, style.font)),
        Block::Table(table) => table_scene(table, style),
        Block::Rule => Box::new(bsn! {
            Name("MarkdownRule")
            Node { width: percent(100), padding: UiRect::vertical(px(RULE_SPACE)) }
            Children [
                Node { height: px(RULE_WIDTH), width: percent(100) }
                BackgroundColor(RULE_INK)
            ]
        }),
        Block::Quote(blocks) => {
            let blocks = block_scenes(blocks, style);
            Box::new(bsn! {
                Name("MarkdownQuote")
                @column()
                Node { padding: UiRect::left(px(QUOTE_INSET)) }
                Children [
                    Name("MarkdownQuoteBody")
                    @column()
                    Node { border: UiRect::left(px(QUOTE_BORDER)), padding: UiRect::left(px(QUOTE_GAP)) }
                    BorderColor::all(RULE_INK)
                    Children [{blocks}]
                ]
            })
        }
        Block::List { start, items } => list(start, items, style),
    }
}

pub(super) fn literal(text: String, font: &Handle<Font>) -> Box<dyn Scene> {
    literal_scene(text, RenderStyle::ordinary(font))
}

fn literal_scene(text: String, style: RenderStyle) -> Box<dyn Scene> {
    paragraph(
        vec![Inline {
            text,
            style: InlineStyle::default(),
            link: None,
            latex: None,
            image: None,
        }],
        style,
        BODY_SIZE,
        false,
    )
}

fn list(start: Option<u64>, items: Vec<ListItem>, style: RenderStyle) -> Box<dyn Scene> {
    let columns = vec![
        GridTrack::auto(),
        GridTrack::minmax(
            MinTrackSizingFunction::Px(0.0),
            MaxTrackSizingFunction::Fraction(1.0),
        ),
    ];
    let mut children = Vec::<Box<dyn Scene>>::with_capacity(items.len() * 2);
    for (index, item) in items.into_iter().enumerate() {
        let marker = match item.checked {
            Some(checked) => task_box(checked, style.ink),
            None => list_marker(
                start.map_or_else(
                    || "•".to_owned(),
                    |start| format!("{}.", u128::from(start) + index as u128),
                ),
                style,
            ),
        };
        children.push(marker);
        let blocks = block_scenes(item.blocks, style);
        children.push(Box::new(bsn! {
            Name("MarkdownListItem")
            @column()
            Children [{blocks}]
        }));
    }
    Box::new(bsn! {
        Name("MarkdownList")
        Node { display: Display::Grid, width: percent(100), min_width: px(0),
            grid_template_columns: columns, row_gap: px(LIST_ITEM_GAP), column_gap: px(MARKER_GAP) }
        Children [{children}]
    })
}

fn list_marker(marker: String, style: RenderStyle) -> Box<dyn Scene> {
    let ink = style.ink;
    let marker_font = text_font(style.font, BODY_SIZE, false, InlineStyle::default());
    Box::new(bsn! {
        Name("MarkdownListMarker")
        Text(marker)
        TextColor(ink)
        template(move |_| Ok(marker_font.clone()))
        TextLayout { justify: Justify::Right, linebreak: LineBreak::NoWrap }
        Node { min_width: px(LIST_INDENT - MARKER_GAP), align_self: AlignSelf::Start }
    })
}

fn task_box(checked: bool, ink: Color) -> Box<dyn Scene> {
    let (name, color) = if checked {
        ("MarkdownTaskChecked", Color::srgb_u8(0x29, 0x73, 0x69))
    } else {
        ("MarkdownTaskUnchecked", ink)
    };
    let check_width = px(TASK_BOX / 3.0);
    let check_height = px(TASK_BOX * 0.6);
    let check_border = UiRect {
        right: px(TASK_BORDER),
        bottom: px(TASK_BORDER),
        ..default()
    };
    let check = checked.then_some(bsn! {
        Node { width: check_width, height: check_height, border: check_border }
        UiTransform::from_rotation(Rot2::degrees(45.0))
        BorderColor::all(color)
    });
    Box::new(bsn! {
        Name(name)
        Node { width: px(TASK_BOX), height: px(TASK_BOX), align_self: AlignSelf::Start,
            justify_self: JustifySelf::End, margin: UiRect::top(px(TASK_BOX_TOP)),
            border: UiRect::all(px(TASK_BORDER)), align_items: AlignItems::Center, justify_content: JustifyContent::Center }
        BorderColor::all(color)
        Children [@check]
    })
}

fn paragraph(runs: Vec<Inline>, style: RenderStyle, size: f32, heading: bool) -> Box<dyn Scene> {
    text_flow(runs, style, size, heading, Justify::Left)
}

fn table_scene(table: Table, style: RenderStyle) -> Box<dyn Scene> {
    let columns: Vec<_> = table
        .alignments
        .iter()
        .map(|_| {
            GridTrack::minmax(
                MinTrackSizingFunction::Px(0.0),
                MaxTrackSizingFunction::Fraction(1.0),
            )
        })
        .collect();
    let row_count = table.rows.len();
    let mut cells = Vec::<Box<dyn Scene>>::with_capacity(row_count * columns.len());
    for (row, entries) in table.rows.into_iter().enumerate() {
        assert_eq!(
            entries.len(),
            columns.len(),
            "Markdown table row has mismatched columns"
        );
        let divider = if row + 1 < row_count { RULE_WIDTH } else { 0.0 };
        for (runs, alignment) in entries.into_iter().zip(&table.alignments) {
            let justify = match alignment {
                Alignment::None | Alignment::Left => Justify::Left,
                Alignment::Center => Justify::Center,
                Alignment::Right => Justify::Right,
            };
            let text = text_flow(runs, style, BODY_SIZE, row == 0, justify);
            cells.push(Box::new(bsn! {
                Name("MarkdownTableCell")
                Node { min_width: px(0), padding: UiRect::axes(px(CELL_INSET_X), px(CELL_INSET_Y)),
                    border: UiRect::bottom(px(divider)) }
                BorderColor::all(RULE_INK)
                Children [@{text}]
            }));
        }
    }
    Box::new(bsn! {
        Name("MarkdownTable")
        Node { display: Display::Grid, width: percent(100), min_width: px(0), grid_template_columns: columns }
        Children [{cells}]
    })
}

fn text_flow(
    runs: Vec<Inline>,
    style: RenderStyle,
    size: f32,
    heading: bool,
    justify: Justify,
) -> Box<dyn Scene> {
    if !runs.iter().any(|run| run.image.is_some()) {
        return text_line(runs, style, size, heading, justify);
    }
    let mut reading = Vec::new();
    let mut parts = Vec::new();
    for mut run in runs {
        if let Some(image) = run.image.take() {
            if !reading.is_empty() {
                parts.push(text_line(
                    std::mem::take(&mut reading),
                    style,
                    size,
                    heading,
                    justify,
                ));
            }
            let scene = match style.images {
                None => crate::image_reference::scene(image, style.font),
                Some(images) => match images.get(&image.target) {
                    Some(resolved) => {
                        Box::new(resolved_image_scene(resolved.clone(), image.description))
                    }
                    None => {
                        literal_scene(format!("找不到已准备的会话图片：{}", image.target), style)
                    }
                },
            };
            parts.push(scene);
        } else {
            reading.push(run);
        }
    }
    if !reading.is_empty() {
        parts.push(text_line(reading, style, size, heading, justify));
    }
    Box::new(bsn! {
        @column()
        Node { row_gap: px(BLOCK_GAP) }
        Children [{parts}]
    })
}

fn text_line(
    runs: Vec<Inline>,
    style: RenderStyle,
    size: f32,
    heading: bool,
    justify: Justify,
) -> Box<dyn Scene> {
    let name = if heading {
        "MarkdownHeading"
    } else {
        "MarkdownParagraph"
    };
    let ink = style.ink;
    let root_font = text_font(style.font, size, heading, InlineStyle::default());
    let mut urls = Vec::<String>::new();
    let mut titled = false;
    let mut pictures = Vec::<Box<dyn Scene>>::new();
    enum Piece {
        Slot(Box<dyn Scene>),
        Text(Inline),
    }
    let mut pieces = Vec::new();
    let (mut height, mut descent) = (0.0_f32, 0.0_f32);
    for mut run in runs {
        if let Some(picture) = run
            .latex
            .as_ref()
            .and_then(|source| math::render(source, size, MathStyle::Text))
        {
            height = height.max(picture.size.y);
            descent = descent.max(picture.size.y - picture.baseline);
            let index = pictures.len();
            pieces.push(Piece::Slot(crate::inline::slot(
                index,
                Vec2::new(picture.size.x, picture.baseline),
            )));
            pictures.push(math::inline(index, picture));
            continue;
        }
        if let Some(resolve) = style
            .embeds
            .filter(|_| !run.style.code && run.link.is_none() && run.latex.is_none())
        {
            let mut remaining = run.text.as_str();
            while let Some((range, content)) = resolve(remaining) {
                assert!(!range.is_empty(), "Empty embedded object range");
                if range.start > 0 {
                    pieces.push(Piece::Text(Inline {
                        text: remaining[..range.start].to_owned(),
                        style: run.style,
                        link: None,
                        latex: None,
                        image: None,
                    }));
                }
                let edge = size * 1.2;
                let index = pictures.len();
                height = height.max(edge);
                descent = descent.max(edge - size);
                pieces.push(Piece::Slot(crate::inline::slot(
                    index,
                    Vec2::new(edge, size),
                )));
                pictures.push(crate::inline::overlay(index, Vec2::splat(edge), content));
                remaining = &remaining[range.end..];
            }
            if remaining.is_empty() {
                continue;
            }
            if remaining.len() != run.text.len() {
                run.text = remaining.to_owned();
            }
        }
        pieces.push(Piece::Text(run));
    }
    let line_height = if height > 0.0 {
        LineHeight::Px((height + size * 0.35).max(size * 1.2))
    } else {
        LineHeight::default()
    };
    let spans: Vec<_> = pieces
        .into_iter()
        .map(|piece| {
            let run = match piece {
                Piece::Slot(slot) => return slot,
                Piece::Text(run) => run,
            };
            let properties = text_font(style.font, size, heading, run.style);
            let text = run.text;
            let color = if run.style.code { INLINE_CODE } else { ink };
            let strike = run.style.strike.then_some(bsn! { Strikethrough });
            let link = run.link.map(|link| {
                titled |= link.preview.is_some();
                if !urls.contains(&link.target) {
                    urls.push(link.target.clone());
                }
                crate::link::span(link)
            });
            Box::new(bsn! {
                TextSpan(text)
                TextColor(color)
                template(move |_| Ok(line_height))
                template(move |_| Ok(properties.clone()))
                @strike
                @link
            }) as Box<dyn Scene>
        })
        .collect();
    let interaction = (!urls.is_empty()).then_some(crate::link::interaction());
    let formulas = (!pictures.is_empty()).then_some(bsn! {
        template(|_| Ok(crate::inline::InlineParagraph))
    });
    let paragraph = bsn! {
        Name(name)
        Text("")
        TextLayout { justify, linebreak: LineBreak::WordOrCharacter }
        template(move |_| Ok(root_font.clone()))
        TextColor(ink)
        template(move |_| Ok(line_height))
        Node { width: percent(100), min_width: px(0), flex_shrink: 0.0, padding: UiRect::bottom(px(descent)) }
        @interaction
        @formulas
        @crate::selection::selectable()
        Children [{spans}]
    };
    if urls.is_empty() && pictures.is_empty() {
        return Box::new(paragraph);
    }
    let actions: Vec<_> = urls
        .into_iter()
        .map(|url| Box::new(crate::link::opener(url)) as Box<dyn Scene>)
        .collect();
    let preview = titled.then(|| crate::link::preview(style.font));
    Box::new(bsn! {
        @column()
        Children [@paragraph--{actions}--{pictures}--@preview]
    })
}

fn text_font(font: &Handle<Font>, size: f32, heading: bool, style: InlineStyle) -> TextFont {
    TextFont {
        font: FontSource::Handle(font.clone()),
        font_size: size.into(),
        weight: if style.bold {
            FontWeight::BOLD
        } else if heading {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::NORMAL
        },
        style: if style.italic {
            FontStyle::Italic
        } else {
            FontStyle::Normal
        },
        ..default()
    }
}

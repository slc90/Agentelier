use crate::parse::{self, Block, Inline, InlineStyle};
use bevy::prelude::*;
use bevy::text::{FontSource, FontStyle, FontWeight, Justify, LineBreak, Strikethrough};

const BODY_SIZE: f32 = 16.0;
const HEADING_SIZES: [f32; 6] = [28.0, 24.0, 20.0, BODY_SIZE, BODY_SIZE, BODY_SIZE];
const PARAGRAPH_GAP: f32 = 10.0;
const BLOCK_GAP: f32 = 14.0;
const RULE_SPACE: f32 = 8.0;
const RULE_WIDTH: f32 = 1.0;
const INK: Color = Color::srgb_u8(0x24, 0x24, 0x24);
const INLINE_CODE: Color = Color::srgb_u8(0x66, 0xBF, 0xA4);
const RULE_INK: Color = Color::srgb_u8(0x98, 0xAA, 0x9E);

pub fn scene(source: &str, font: &Handle<Font>) -> impl Scene + use<> {
    let blocks = block_scenes(parse::document(source), font);
    bsn! {
        Name("ChatMarkdown")
        @column()
        Children [{blocks}]
    }
}

fn column() -> impl Scene {
    bsn! {
        Node { width: percent(100), min_width: px(0), flex_direction: FlexDirection::Column }
    }
}

fn block_scenes(blocks: Vec<Block>, font: &Handle<Font>) -> Vec<Box<dyn Scene>> {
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
            let content = block_scene(block, font);
            Box::new(bsn! { @{content} Node { margin: UiRect::top(px(gap)) } }) as Box<dyn Scene>
        })
        .collect()
}

fn block_scene(block: Block, font: &Handle<Font>) -> Box<dyn Scene> {
    match block {
        Block::Paragraph(runs) => paragraph(runs, font, BODY_SIZE, false),
        Block::Heading(level, runs) => {
            paragraph(runs, font, HEADING_SIZES[usize::from(level - 1)], true)
        }
        Block::Literal(text) => paragraph(
            vec![Inline {
                text,
                style: InlineStyle::default(),
            }],
            font,
            BODY_SIZE,
            false,
        ),
        Block::Rule => Box::new(bsn! {
            Name("MarkdownRule")
            Node { width: percent(100), padding: UiRect::vertical(px(RULE_SPACE)) }
            Children [
                Node { height: px(RULE_WIDTH), width: percent(100) }
                BackgroundColor(RULE_INK)
            ]
        }),
    }
}

fn paragraph(runs: Vec<Inline>, font: &Handle<Font>, size: f32, heading: bool) -> Box<dyn Scene> {
    let name = if heading {
        "MarkdownHeading"
    } else {
        "MarkdownParagraph"
    };
    let root_font = text_font(font, size, heading, InlineStyle::default());
    let spans: Vec<_> = runs
        .into_iter()
        .map(|run| {
            let properties = text_font(font, size, heading, run.style);
            let text = run.text;
            let color = if run.style.code { INLINE_CODE } else { INK };
            let strike = run.style.strike.then_some(bsn! { Strikethrough });
            Box::new(bsn! {
                TextSpan(text)
                TextColor(color)
                template(move |_| Ok(properties.clone()))
                @strike
            }) as Box<dyn Scene>
        })
        .collect();
    Box::new(bsn! {
        Name(name)
        Text("")
        TextLayout { justify: Justify::Left, linebreak: LineBreak::WordOrCharacter }
        template(move |_| Ok(root_font.clone()))
        TextColor(INK)
        Node { width: percent(100), min_width: px(0), flex_shrink: 0.0 }
        Children [{spans}]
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

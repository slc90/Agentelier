use bevy::{
    prelude::*,
    text::{InlineBox, InlineBoxKind, TextLayoutInfo},
    ui::{UiSystems, widget::NodeImageMode},
};
use latex_rust::{BoxContent, Dim, MathBox, MathFont, MathStyle, SvgOptions};
use std::sync::{Arc, OnceLock};

const PIXELS_PER_POINT: f32 = 96.0 / 72.0;
const MAX_SOURCE_BYTES: usize = 16 * 1024;
const MAX_INLINE_WIDTH: f32 = 520.0;

pub(super) struct Picture {
    image: Arc<Image>,
    ink: FormulaInk,
    pub size: Vec2,
    pub baseline: f32,
}

#[derive(Component, Clone)]
pub(super) struct FormulaInk {
    pub glyphs: Arc<[Glyph]>,
}

pub(super) struct Glyph {
    pub character: char,
    pub bounds: Rect,
}

#[derive(Component)]
pub(super) struct FormulaParagraph;

#[derive(Component, Clone, Copy)]
struct InlineFormula(usize);

#[derive(Component, Clone, Copy)]
struct FormulaSlot(usize);

pub(super) fn install(app: &mut App) {
    app.add_systems(PostUpdate, place_inline.after(UiSystems::PostLayout));
}

pub(super) fn render(latex: &str, size: f32, style: MathStyle) -> Option<Picture> {
    if latex.len() > MAX_SOURCE_BYTES || latex.trim().is_empty() {
        return None;
    }
    static FONT: OnceLock<Option<MathFont>> = OnceLock::new();
    let font = FONT
        .get_or_init(|| MathFont::from_bytes(agentelier_ui_assets::REPLY_MATH_FONT).ok())
        .as_ref()?;
    let points = Dim::ratio((size * 3.0) as i64, 4);
    let tree = latex_rust::parse(latex).ok()?;
    let layout = latex_rust::layout_with_em_size_pt(&tree, font, style, &points).ok()?;
    let [red, green, blue, _] = crate::INK.to_srgba().to_u8_array();
    let options = SvgOptions {
        font_size_pt: points.clone(),
        color: latex_rust::Color::rgb(red, green, blue),
        display: style == MathStyle::Display,
    };
    let vector = latex_rust::render_svg_with_metrics(&layout, font, &options).ok()?;
    let image = Arc::new(crate::raster::svg(&vector.svg)?);
    let size = Vec2::new(pixels(&vector.width_pt), pixels(&vector.height_pt));
    let baseline = pixels(&vector.baseline_pt);
    if size.min_element() <= 0.0 || !size.is_finite() {
        return None;
    }
    let view_left = vector
        .svg
        .split_once("viewBox=\"")?
        .1
        .split_ascii_whitespace()
        .next()?
        .parse::<f32>()
        .ok()?;
    let mut glyphs = Vec::new();
    collect_glyphs(
        &layout,
        Vec2::new(-view_left * PIXELS_PER_POINT, baseline),
        pixels(&points),
        size,
        &mut glyphs,
    );
    let fit = if style == MathStyle::Display {
        1.0
    } else {
        (MAX_INLINE_WIDTH / size.x).min(1.0)
    };
    Some(Picture {
        image,
        ink: FormulaInk {
            glyphs: glyphs.into(),
        },
        size: size * fit,
        baseline: baseline * fit,
    })
}

fn pixels(points: &Dim) -> f32 {
    f32::from_bits(points.to_ieee32_bits()) * PIXELS_PER_POINT
}

fn collect_glyphs(layout: &MathBox, origin: Vec2, em: f32, size: Vec2, glyphs: &mut Vec<Glyph>) {
    let scaled = |value: &Dim| f32::from_bits(value.to_ieee32_bits()) * em;
    let base = origin - Vec2::Y * scaled(&layout.shift);
    match &layout.content {
        BoxContent::Glyph { ch, .. } if !ch.is_whitespace() => {
            let min = Vec2::new(base.x, base.y - scaled(&layout.height));
            let max = Vec2::new(
                base.x + scaled(&layout.width),
                base.y + scaled(&layout.depth),
            );
            glyphs.push(Glyph {
                character: *ch,
                bounds: Rect {
                    min: min / size,
                    max: max / size,
                },
            });
        }
        BoxContent::HList(children) => {
            let mut origin = base;
            for child in children {
                collect_glyphs(child, origin, em, size, glyphs);
                origin.x += scaled(&child.width);
            }
        }
        BoxContent::VList(children) => {
            let mut origin = base;
            let mut previous_depth = None;
            for child in children {
                if let Some(depth) = previous_depth {
                    origin.y += depth + scaled(&child.height);
                }
                collect_glyphs(child, origin, em, size, glyphs);
                previous_depth = Some(scaled(&child.depth));
            }
        }
        BoxContent::Overlap(children) => {
            for child in children {
                collect_glyphs(child, base, em, size, glyphs);
            }
        }
        BoxContent::Color(_, inner)
        | BoxContent::BackColor(_, inner)
        | BoxContent::Frame { inner, .. } => {
            collect_glyphs(inner, base, em, size, glyphs);
        }
        _ => {}
    }
}

pub(super) fn slot(index: usize, picture: &Picture) -> Box<dyn Scene> {
    let size = Vec2::new(picture.size.x, picture.baseline);
    Box::new(bsn! {
        InlineBox { kind: InlineBoxKind::InFlow, size }
        template(move |_| Ok(FormulaSlot(index)))
    })
}

pub(super) fn inline(index: usize, picture: Picture) -> Box<dyn Scene> {
    let size = picture.size;
    let image = picture.scene();
    Box::new(bsn! {
        Name("MarkdownInlineFormula")
        template(move |_| Ok(InlineFormula(index)))
        Node { display: Display::None, position_type: PositionType::Absolute, width: px(size.x), height: px(size.y) }
        @image
    })
}

pub(super) fn display(picture: Picture) -> Box<dyn Scene> {
    let size = picture.size;
    let ratio = size.x / size.y;
    let image = picture.scene();
    Box::new(bsn! {
        Name("MarkdownDisplayFormula")
        Node { width: px(size.x), max_width: percent(100), aspect_ratio: {Some(ratio)} }
        @image
    })
}

impl Picture {
    fn scene(self) -> impl Scene {
        let image = self.image;
        let ink = self.ink;
        bsn! {
            Text("")
            template(move |context| {
                let image = context.entity.world_scope(|world| {
                    world.resource_mut::<Assets<Image>>().add((*image).clone())
                });
                Ok(ImageNode { image, image_mode: NodeImageMode::Stretch, ..default() })
            })
            template(move |_| Ok(ink.clone()))
            @crate::selection::selectable()
        }
    }
}

fn place_inline(
    paragraphs: Query<(&ChildOf, &ComputedNode, &TextLayoutInfo), With<FormulaParagraph>>,
    children: Query<&Children>,
    slots: Query<&FormulaSlot>,
    mut images: Query<(&InlineFormula, &mut Node)>,
) {
    for (parent, computed, text) in &paragraphs {
        let Ok(children) = children.get(parent.parent()) else {
            continue;
        };
        for entity in children.iter() {
            let Ok((formula, mut node)) = images.get_mut(entity) else {
                continue;
            };
            if let Some((_, _, bounds)) = text
                .inline_boxes
                .iter()
                .find(|(slot, _, _)| slots.get(*slot).is_ok_and(|slot| slot.0 == formula.0))
            {
                let position = bounds.min * computed.inverse_scale_factor();
                node.reborrow()
                    .map_unchanged(|node| &mut node.left)
                    .set_if_neq(px(position.x));
                node.reborrow()
                    .map_unchanged(|node| &mut node.top)
                    .set_if_neq(px(position.y));
                node.map_unchanged(|node| &mut node.display)
                    .set_if_neq(Display::Flex);
            }
        }
    }
}

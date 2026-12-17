use bevy::{
    prelude::*,
    text::{InlineBox, InlineBoxKind, TextLayoutInfo},
    ui::UiSystems,
};

pub type EmbedResolver<'a> = dyn Fn(&str) -> Option<(std::ops::Range<usize>, Box<dyn Scene>)> + 'a;

#[derive(Component)]
pub(super) struct InlineParagraph;

#[derive(Component, Clone, Copy)]
pub(super) struct InlineObject(pub(super) usize);

#[derive(Component, Clone, Copy)]
struct InlineSlot(usize);

pub(super) fn install(app: &mut App) {
    app.add_systems(PostUpdate, place_inline.after(UiSystems::PostLayout));
}

pub(super) fn slot(index: usize, size: Vec2) -> Box<dyn Scene> {
    Box::new(bsn! {
        InlineBox { kind: InlineBoxKind::InFlow, size }
        template(move |_| Ok(InlineSlot(index)))
    })
}

pub(super) fn overlay(index: usize, size: Vec2, content: Box<dyn Scene>) -> Box<dyn Scene> {
    Box::new(bsn! {
        Name("MarkdownInlineObject")
        template(move |_| Ok(InlineObject(index)))
        Node { display: Display::None, position_type: PositionType::Absolute, width: px(size.x), height: px(size.y), align_items: AlignItems::Center, justify_content: JustifyContent::Center }
        Children [@{content}]
    })
}

fn place_inline(
    paragraphs: Query<(&ChildOf, &ComputedNode, &TextLayoutInfo), With<InlineParagraph>>,
    children: Query<&Children>,
    slots: Query<&InlineSlot>,
    mut images: Query<(&InlineObject, &mut Node)>,
) {
    for (parent, computed, text) in &paragraphs {
        let Ok(children) = children.get(parent.parent()) else {
            continue;
        };
        for entity in children.iter() {
            let Ok((object, mut node)) = images.get_mut(entity) else {
                continue;
            };
            if let Some((_, _, bounds)) = text
                .inline_boxes
                .iter()
                .find(|(slot, _, _)| slots.get(*slot).is_ok_and(|slot| slot.0 == object.0))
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

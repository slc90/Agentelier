use crate::view;
use bevy::prelude::*;
use bevy::text::{FontSource, LineBreak};

#[derive(Component, Clone)]
pub struct ImageReference {
    pub target: String,
    pub description: String,
}

#[derive(Clone)]
pub struct ResolvedImage {
    pub handle: Handle<Image>,
    pub size: Vec2,
}

pub fn resolved_image_scene(image: ResolvedImage, description: String) -> impl Scene {
    let width = image.size.x;
    let ratio = width / image.size.y;
    let node = ImageNode {
        image: image.handle,
        ..default()
    };
    let label = (!description.is_empty()).then_some({
        bsn! {
            template(move |_| Ok(AccessibleLabel::new(description.clone())))
        }
    });
    bsn! {
        Name("ChatResolvedArtifactImage")
        Node { width: px(width), max_width: percent(100), aspect_ratio: {Some(ratio)}, flex_shrink: 0.0 }
        template(move |_| Ok(node.clone()))
        @label
    }
}

pub(super) fn scene(reference: ImageReference, font: &Handle<Font>) -> Box<dyn Scene> {
    let font = TextFont {
        font: FontSource::Handle(font.clone()),
        font_size: view::BODY_SIZE.into(),
        ..default()
    };
    Box::new(bsn! {
        Name("MarkdownImage")
        template(move |_| Ok(reference.clone()))
        Node { width: percent(100), min_width: px(0), flex_direction: FlexDirection::Column }
        Children [
            Name("MarkdownImagePlaceholder")
            Text("正在加载图片…") TextColor(view::INK)
            TextLayout::linebreak(LineBreak::WordOrCharacter)
            template(move |_| Ok(font.clone()))
            BackgroundColor(Color::srgb_u8(204, 220, 210))
            Node { padding: UiRect::all(px(8)), border_radius: BorderRadius::all(px(4)) }
        ]
    })
}

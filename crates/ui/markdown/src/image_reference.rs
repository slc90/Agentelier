use crate::view;
use bevy::prelude::*;
use bevy::text::{FontSource, LineBreak};

#[derive(Component, Clone)]
pub struct ImageReference {
    pub target: String,
    pub description: String,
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

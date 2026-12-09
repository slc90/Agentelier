use crate::view::INK;
use bevy::{
    input::mouse::MouseScrollPixelsPerLine,
    picking::events::PointerScroll,
    prelude::*,
    text::{FontSource, LineBreak, LineHeight},
    ui::{OverflowAxis, ScrollPosition},
    ui_widgets::ScrollArea,
};
use bevy_widgetry::scroll_area::{ScrollAxis, WidgetryScrollArea};

const CODE_SIZE: f32 = 20.0;
const CODE_LINE_HEIGHT: f32 = 28.0;
const SCROLLBAR_HEIGHT: f32 = 12.0;

pub(super) fn scene(text: String, font: &Handle<Font>) -> impl Scene + use<> {
    let height = text.split('\n').count() as f32 * CODE_LINE_HEIGHT + SCROLLBAR_HEIGHT;
    let font = TextFont {
        font: FontSource::Handle(font.clone()),
        font_size: CODE_SIZE.into(),
        ..default()
    };
    bsn! {
        @WidgetryScrollArea {
            @axis: ScrollAxis::Horizontal,
            @scrollbar_thickness: SCROLLBAR_HEIGHT,
            @content: bsn! { on(forward_vertical_scroll) },
            @children: bsn_list! {
                Name("MarkdownCodeText")
                Text(text) TextColor(INK)
                template(move |_| Ok(font.clone()))
                LineHeight::Px(CODE_LINE_HEIGHT) TextLayout::linebreak(LineBreak::NoWrap)
                Node { flex_shrink: 0.0 }
                @crate::selection::selectable()
            }
        }
        Name("MarkdownCodeScroll")
        Node { width: percent(100), min_width: px(0), height: px(height), flex_shrink: 0.0 }
    }
}

fn forward_vertical_scroll(
    event: On<PointerScroll>,
    parents: Query<&ChildOf>,
    mut areas: Query<(&Node, &ComputedNode, &mut ScrollPosition), With<ScrollArea>>,
    conversion: Res<MouseScrollPixelsPerLine>,
) {
    let delta = event.to_pixels(&conversion).y;
    if delta == 0.0 {
        return;
    }
    // Bevy stops wheel propagation in the horizontal viewport even for vertical input.
    for ancestor in parents.iter_ancestors(event.entity) {
        if let Ok((node, computed, mut position)) = areas.get_mut(ancestor)
            && node.overflow.y == OverflowAxis::Scroll
        {
            let maximum = ((computed.content_size().y - computed.size().y)
                * computed.inverse_scale_factor())
            .max(0.0);
            position.y = (position.y - delta).clamp(0.0, maximum);
            break;
        }
    }
}

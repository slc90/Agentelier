use bevy::prelude::*;
use bevy_widgetry::button::{
    WidgetryButton, WidgetryButtonColorOverrides, WidgetryButtonStateColorOverrides,
};
use bevy_widgetry::text::WidgetryText;

const ROW_HOVER: Color = Color::srgb_u8(48, 48, 48);
const ROW_PRESSED: Color = Color::srgb_u8(60, 60, 60);

pub fn flat_button_colors() -> WidgetryButtonColorOverrides {
    flat_colors(Color::NONE, ROW_HOVER, ROW_PRESSED)
}

pub fn flat_button(alignment: JustifyContent, children: impl SceneList + 'static) -> impl Scene {
    flat_button_scene(alignment, children, flat_button_colors())
}

pub fn flat_button_scene(
    alignment: JustifyContent,
    children: impl SceneList + 'static,
    colors: WidgetryButtonColorOverrides,
) -> impl Scene {
    bsn! {
        @WidgetryButton {
            @colors: colors,
            @content: {Some(Box::new(bsn! {
                Node { justify_content: alignment, column_gap: px(6), overflow: Overflow::clip() }
            }) as Box<dyn Scene>)},
            @children: {Some(Box::new(children) as Box<dyn SceneList>)},
        }
        Node { width: percent(100), min_width: px(0), flex_shrink: 0.0, overflow: Overflow::clip() }
    }
}

pub fn flat_colors(normal: Color, hovered: Color, pressed: Color) -> WidgetryButtonColorOverrides {
    let state = |background| WidgetryButtonStateColorOverrides {
        background: Some(background),
        border: Some(Color::NONE),
        foreground: Some(Color::srgb_u8(230, 230, 230)),
    };
    WidgetryButtonColorOverrides {
        normal: state(normal),
        hovered: state(hovered),
        pressed: state(pressed),
        ..default()
    }
}

pub fn label(text: &str) -> impl Scene + use<> {
    let label = text.to_owned();
    bsn! {
        Text({label.clone()}) WidgetryText TextLayout { linebreak: bevy::text::LineBreak::NoWrap }
        template(|_| Ok(Pickable::IGNORE))
    }
}

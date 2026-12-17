use bevy::{clipboard::Clipboard, prelude::*, ui_widgets::Activate};
use bevy_widgetry::{
    button::{WidgetryButton, WidgetryButtonColorOverrides, WidgetryButtonStateColorOverrides},
    icon::WidgetryIcon,
};

const BUTTON_SIZE: f32 = 32.0;
const BUTTON_INSET: f32 = 8.0;
const ICON_SIZE: u32 = 19;

pub const COPY_SPACE: f32 = BUTTON_SIZE + 2.0 * BUTTON_INSET;

pub fn plain_copy_button(address: String) -> impl Scene {
    bsn! {
        @copy_button(address, Display::Flex)
        on(copy_plain)
    }
}

fn copy_plain(
    event: On<Activate>,
    parents: Query<&ChildOf>,
    children: Query<&Children>,
    texts: Query<&Text>,
    sources: Query<&crate::PlainSource>,
    mut clipboard: ResMut<Clipboard>,
) {
    let parent = parents
        .get(event.entity)
        .unwrap_or_else(|error| panic!("Missing copy button parent: {error}"))
        .parent();
    let first = children
        .get(parent)
        .unwrap_or_else(|error| panic!("Missing copy siblings: {error}"))[0];
    let text = sources
        .get(first)
        .map(|source| &source.0)
        .or_else(|_| texts.get(first).map(|text| &text.0))
        .unwrap_or_else(|error| panic!("Expected copy source: {error}"));
    clipboard
        .set_text(text)
        .unwrap_or_else(|error| panic!("Could not copy text: {error}"));
}

pub fn copy_button(address: String, display: Display) -> impl Scene {
    let state = |background, foreground| WidgetryButtonStateColorOverrides {
        background: Some(background),
        border: Some(Color::NONE),
        foreground: Some(foreground),
    };
    let colors = WidgetryButtonColorOverrides {
        normal: state(
            Color::srgba_u8(255, 248, 228, 170),
            agentelier_ui_theme::CONTROL,
        ),
        hovered: state(agentelier_ui_theme::SELECTED, agentelier_ui_theme::TEXT),
        pressed: state(agentelier_ui_theme::HOVER, agentelier_ui_theme::FOCUS),
        ..default()
    };
    bsn! {
        Name("ChatCopyText")
        @WidgetryButton {
            @colors: colors,
            @children: bsn_list! {
                @WidgetryIcon {
                    @path: {agentelier_ui_assets::copy_reply_icon()},
                    @max_size: {Some(UVec2::splat(ICON_SIZE))}
                }
                Pickable::IGNORE
            }
        }
        Node { display, position_type: PositionType::Absolute,
            top: px(BUTTON_INSET), right: px(BUTTON_INSET), width: px(BUTTON_SIZE),
            height: px(BUTTON_SIZE), min_height: px(BUTTON_SIZE),
            border_radius: BorderRadius::MAX, border: UiRect::ZERO, padding: UiRect::ZERO }
        @agentelier_ui_theme::surface(agentelier_ui_theme::Wash::Glaze)
        template(|_| Ok(AccessibleLabel::new("复制全文")))
        @button_address(address)
    }
}

fn button_address(_address: String) -> impl Scene {
    #[cfg(feature = "brp")]
    return bsn! {
        template(move |_| Ok(agentelier_ui_runtime::brp::BrpEntity::new(
            "chat", format!("{_address}/copy"),
        )))
    };
    #[cfg(not(feature = "brp"))]
    bsn! {}
}

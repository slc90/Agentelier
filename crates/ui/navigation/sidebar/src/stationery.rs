use agentelier_ui_theme::{FOCUS, Wash, surface};
use bevy::input_focus::{IsFocused, IsFocusedHelper};
use bevy::{asset::AssetPath, input_focus::tab_navigation::TabIndex, prelude::*, ui::UiSystems};
use bevy_widgetry::{button::WidgetryButton, text::WidgetryText};

#[derive(Component)]
struct NewChat;

pub(super) fn install(app: &mut App) {
    app.add_systems(PostUpdate, show_focus.before(UiSystems::Prepare));
}

pub fn new_chat(quill: AssetPath<'static>) -> impl Scene {
    const QUILL_SIZE: u32 = 26;
    bsn! {
        Name("NewChat")
        @WidgetryButton {
            @content: bsn! { Node { align_items: AlignItems::Center, column_gap: px(9) } },
            @children: bsn_list! {
                @crate::sidebar_icon(quill, QUILL_SIZE)--
                Text("新聊天") WidgetryText Pickable::IGNORE
            },
        }
        @surface(Wash::Glaze)
        template(|_| Ok(NewChat)) TabIndex(0)
        template(|_| Ok(Outline::new(px(2), px(2), Color::NONE)))
        template(|_| Ok(AccessibleLabel::new("新聊天")))
        Node {
            min_height: px(46), flex_shrink: 0.0, margin: UiRect::bottom(px(6)),
            border_radius: BorderRadius { top_left: px(19), bottom_left: px(6), top_right: px(8), bottom_right: px(21) },
        }
    }
}

fn show_focus(focus: IsFocusedHelper, mut buttons: Query<(Entity, &mut Outline), With<NewChat>>) {
    for (entity, mut outline) in &mut buttons {
        outline
            .reborrow()
            .map_unchanged(|outline| &mut outline.color)
            .set_if_neq(if focus.is_focus_visible(entity) {
                FOCUS
            } else {
                Color::NONE
            });
    }
}

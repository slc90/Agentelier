use agentelier_ui_chat_session::prepare;
use agentelier_ui_theme::secondary_button;
use bevy::{asset::AssetPath, prelude::*, ui_widgets::Activate};
use bevy_widgetry::text::WidgetryText;

pub fn chat_sidebar(
    add_icon: AssetPath<'static>,
    open_folder: AssetPath<'static>,
) -> impl SceneList {
    bsn_list! {
        Name("ChatSidebar") Node { width: percent(100), height: percent(100), flex_direction: FlexDirection::Column, padding: UiRect::all(px(12)), row_gap: px(8) }
        Children [
            Name("NewChat")
            @secondary_button(bsn_list! { Text("新聊天") WidgetryText })
            template(|_| Ok(AccessibleLabel::new("新聊天")))
            on(|_: On<Activate>, mut commands: Commands| commands.queue(|world: &mut World| { prepare(world, None); }))--
            @agentelier_ui_navigation_sidebar::scene(agentelier_ui_navigation_projects::section(add_icon, open_folder), agentelier_ui_navigation_sessions::recent())
        ]
    }
}

pub fn chat_area() -> impl SceneList {
    bsn_list! {
        Name("ChatArea") Node { width: percent(100), height: percent(100), min_height: px(0), flex_direction: FlexDirection::Column }
        Children [
            @agentelier_ui_chat_transcript::scene()--
            @agentelier_ui_chat_composer::scene()
        ]
    }
}

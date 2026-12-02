use crate::{Chat, ChatState, Composer, Footer, edit_draft, prepare};
use agentelier_ui_model_controls::model_controls;
use bevy::{asset::AssetPath, prelude::*, ui_widgets::Activate};
use bevy_widgetry::{
    button::WidgetryButton,
    path_display::display_path,
    text::WidgetryText,
    text_field::{AutoSize, WidgetryTextField},
};

#[derive(Component)]
pub(super) struct DraftDirectory;

pub fn chat_sidebar(
    add_icon: AssetPath<'static>,
    open_folder: AssetPath<'static>,
) -> impl SceneList {
    bsn_list! {
        Name("ChatSidebar") Node { width: percent(100), height: percent(100), flex_direction: FlexDirection::Column, padding: UiRect::all(px(12)), row_gap: px(8) }
        Children [
            Name("NewChat")
            @WidgetryButton { @children: {Some(Box::new(bsn_list! { Text("新聊天") WidgetryText }) as Box<dyn SceneList>)} }
            template(|_| Ok(AccessibleLabel::new("新聊天")))
            on(|_: On<Activate>, mut commands: Commands| commands.queue(|world: &mut World| { prepare(world, None); }))--
            @crate::history::sidebar(crate::projects::section(add_icon, open_folder))
        ]
    }
}

pub fn chat_area() -> impl SceneList {
    bsn_list! {
        Name("ChatArea") Node { width: percent(100), height: percent(100), min_height: px(0), flex_direction: FlexDirection::Column }
        Children [
            @crate::transcript::scene()--
            Name("ChatInputArea") Node {
                flex_direction: FlexDirection::Column, flex_shrink: 0.0, padding: UiRect::all(px(12)),
                row_gap: px(8), border: UiRect::top(px(1)),
            } template(|_| Ok(BorderColor::all(Color::srgb_u8(65, 65, 65))))
            Children [
                Name("ChatFeedback") template(|_| Ok(crate::transcript::Feedback))
                Text("") WidgetryText Node { display: Display::None }--
                Name("ChatComposer") template(|_| Ok(Composer))
                @WidgetryTextField { @multiline: true, @auto_size: {Some(AutoSize { min_rows: 2, max_rows: 6 })} }
                template(|_| Ok(AccessibleLabel::new("消息")))
                Node { width: percent(100), min_width: px(0) }--
                Node { align_items: AlignItems::Center, justify_content: JustifyContent::SpaceBetween, column_gap: px(8) }
                Children [
                    Name("ChatModelFooter") @model_controls("chat") template(|_| Ok(Footer))
                    Node { flex_shrink: 0.0 }
                    on(edit_draft)--
                    Name("ChatDraftDirectory") template(|_| Ok(DraftDirectory))
                    Text("未设置工作目录") WidgetryText
                    TextLayout { justify: bevy::text::Justify::Right, linebreak: bevy::text::LineBreak::NoWrap }
                    Node { min_width: px(0), flex_shrink: 1.0, overflow: Overflow::clip() }
                ]
            ]
        ]
    }
}

pub(super) fn show_draft_directory(
    chat: Res<Chat>,
    mut labels: Query<(Ref<DraftDirectory>, &mut Text, &mut Node)>,
) {
    for (marker, mut label, mut node) in &mut labels {
        if !chat.is_changed() && !marker.is_added() {
            continue;
        }
        match &chat.state {
            ChatState::Preparing { directory, .. } => {
                node.display = Display::Flex;
                label.0 = directory
                    .as_deref()
                    .map_or_else(|| "未设置工作目录".to_owned(), display_path);
            }
            ChatState::Open(_) => node.display = Display::None,
        }
    }
}

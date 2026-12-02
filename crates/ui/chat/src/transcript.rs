use crate::Chat;
use bevy::prelude::*;
use bevy_widgetry::{
    scene::WidgetrySceneCommandsExt, scroll_area::WidgetryScrollArea, text::WidgetryText,
};

#[derive(Component)]
pub(super) struct Transcript;
#[derive(Component)]
pub(super) struct Feedback;

pub(super) fn scene() -> impl Scene {
    bsn! {
        @WidgetryScrollArea { @children: bsn_list! {
            Name("ChatTranscript") template(|_| Ok(Transcript))
            Node { width: percent(100), padding: UiRect::all(px(14)), flex_direction: FlexDirection::Column, row_gap: px(10) }
        } }
        Node { flex_grow: 1.0, min_height: px(0), width: percent(100) }
    }
}

pub(super) fn render(
    chat: Res<Chat>,
    requests: Res<crate::replies::Requests>,
    roots: Query<(Entity, Ref<Transcript>)>,
    mut feedback: Query<(&mut Text, &mut Node), With<Feedback>>,
    mut commands: Commands,
) {
    for (root, marker) in &roots {
        if !chat.is_changed() && !marker.is_added() {
            continue;
        }
        commands.entity(root).despawn_children();
        if let Some(session) = chat.session() {
            for (index, turn) in session.turns.iter().enumerate() {
                commands
                    .spawn_scene_with_error_handler(bubble(&turn.user, true))
                    .insert(ChildOf(root));
                use agentelier_bridge_connection::ReplyStatus;
                let answer = match &turn.status {
                    ReplyStatus::Completed => &turn.assistant,
                    ReplyStatus::Failed(reason) => reason,
                    ReplyStatus::Pending
                        if index + 1 == session.turns.len() && requests.contains(session.id) =>
                    {
                        "正在等待回复…"
                    }
                    ReplyStatus::Pending => "本轮回复已中断",
                };
                commands
                    .spawn_scene_with_error_handler(bubble(answer, false))
                    .insert(ChildOf(root));
            }
        }
    }
    for (mut text, mut node) in &mut feedback {
        if text.0 != chat.feedback {
            text.0.clone_from(&chat.feedback);
        }
        node.reborrow()
            .map_unchanged(|node| &mut node.display)
            .set_if_neq(if chat.feedback.is_empty() {
                Display::None
            } else {
                Display::Flex
            });
    }
}

fn bubble(message: &str, user: bool) -> impl Scene {
    let message = message.to_owned();
    let side = if user {
        AlignSelf::End
    } else {
        AlignSelf::Start
    };
    let color = if user {
        Color::srgb_u8(65, 65, 65)
    } else {
        Color::srgb_u8(43, 43, 43)
    };
    bsn! {
        Node { max_width: percent(85), align_self: side, padding: UiRect::axes(px(12),px(8)), border_radius: BorderRadius::all(px(8)) }
        BackgroundColor(color)
        Children [ Text({message.clone()}) WidgetryText TextLayout { linebreak: bevy::text::LineBreak::WordOrCharacter } ]
    }
}

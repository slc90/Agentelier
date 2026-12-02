use crate::{Chat, replies::Requests};
use agentelier_bridge_connection::{ReplyStatus, SessionId};
use bevy::prelude::*;
use bevy_widgetry::{
    scene::WidgetrySceneCommandsExt, scroll_area::WidgetryScrollArea, text::WidgetryText,
};
use std::borrow::Cow;

#[derive(Component)]
pub(super) struct Transcript;
#[derive(Component)]
pub(super) struct Feedback;

#[derive(Component)]
pub(super) struct LiveReply(SessionId, usize);

const WAITING: &str = "正在等待回复…";

fn with_notice<'a>(assistant: &str, notice: &'a str) -> Cow<'a, str> {
    if assistant.is_empty() {
        Cow::Borrowed(notice)
    } else {
        Cow::Owned(format!("{assistant}\n{notice}"))
    }
}

pub(super) fn show_progress(
    requests: Res<Requests>,
    replies: Query<(&LiveReply, &Children)>,
    mut texts: Query<&mut Text>,
) {
    if !requests.is_changed() {
        return;
    }
    for (live, children) in &replies {
        if let Some(assistant) = requests
            .progress(live.0, live.1)
            .filter(|text| !text.is_empty())
        {
            let mut text = texts
                .get_mut(children[0])
                .unwrap_or_else(|reason| panic!("Missing streaming reply text: {reason}"));
            if text.0 != assistant {
                text.0 = assistant.to_owned();
            }
        }
    }
}

pub(super) fn scene() -> impl Scene {
    bsn! {
        Name("ChatTranscriptScroll") template(|_| Ok(crate::reading::ScrollRoot))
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
                let progress = requests.progress(session.id, index);
                let answer = match &turn.status {
                    ReplyStatus::Completed => Cow::Borrowed(turn.assistant.as_str()),
                    ReplyStatus::Interrupted => with_notice(&turn.assistant, "回复已中断"),
                    ReplyStatus::Stopped => with_notice(&turn.assistant, "回复已停止"),
                    ReplyStatus::Failed(reason) => with_notice(&turn.assistant, reason),
                    ReplyStatus::Pending => Cow::Borrowed(match progress {
                        Some("") => WAITING,
                        Some(text) => text,
                        None => unreachable!("Open pending turn has no matching request"),
                    }),
                };
                let mut reply = commands.spawn_scene_with_error_handler(bubble(&answer, false));
                reply.insert(ChildOf(root));
                if progress.is_some() {
                    reply.insert(LiveReply(session.id, index));
                }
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

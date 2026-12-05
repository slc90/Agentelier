use crate::{Chat, replies::Requests};
use agentelier_bridge_connection::{
    HistoryMessage, MessageId, ReplyStatus, ResponseResult, SessionId,
};
use bevy::prelude::*;
use bevy_widgetry::{
    scene::WidgetrySceneCommandsExt, scroll_area::WidgetryScrollArea, text::WidgetryText,
};

#[derive(Component)]
pub(super) struct Transcript;
#[derive(Component)]
pub(super) struct Feedback;

#[derive(Component)]
pub(super) struct LiveReply(MessageId, SessionId);

const WAITING: &str = "正在等待回复…";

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
    live_replies: Query<&LiveReply>,
    mut feedback: Query<(&mut Text, &mut Node), With<Feedback>>,
    mut commands: Commands,
) {
    for (root, marker) in &roots {
        if !chat.is_changed()
            && !marker.is_added()
            && !session_response_changed(chat.session(), &requests, &live_replies)
        {
            continue;
        }
        commands.entity(root).despawn_children();
        if let Some(session) = chat.session() {
            let mut has_later_user = false;
            let mut entries = Vec::new();
            for turn in session.turns.iter().rev() {
                let notice = match &turn.status {
                    ReplyStatus::Interrupted => Some("回复已中断"),
                    ReplyStatus::Stopped => Some("回复已停止"),
                    ReplyStatus::Failed(reason) => Some(reason.as_str()),
                    _ => None,
                };
                if let Some(notice) = notice {
                    entries.push((notice, false, None));
                }
                if let Some((response, assistant)) = requests.response(session.id, turn.id) {
                    entries.push((
                        if assistant.is_empty() {
                            WAITING
                        } else {
                            assistant
                        },
                        false,
                        Some(LiveReply(session.id, response)),
                    ));
                }
                for entry in turn.messages.iter().rev() {
                    match entry {
                        HistoryMessage::User(user) => {
                            entries.push((&user.text, true, None));
                            has_later_user = true;
                        }
                        HistoryMessage::Assistant(reply) => {
                            if !reply.text.is_empty()
                                && (!has_later_user
                                    || matches!(reply.result, ResponseResult::Completed(_)))
                            {
                                entries.push((&reply.text, false, None));
                            }
                        }
                    }
                }
            }
            for (text, user, live) in entries.into_iter().rev() {
                let mut row = commands.spawn_scene_with_error_handler(bubble(text, user));
                row.insert(ChildOf(root));
                if let Some(live) = live {
                    row.insert(live);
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

fn session_response_changed(
    session: Option<&agentelier_bridge_connection::Session>,
    requests: &Requests,
    live: &Query<&LiveReply>,
) -> bool {
    let current = session.and_then(|session| {
        let turn = session.turns.last()?;
        requests
            .response(session.id, turn.id)
            .map(|(response, _)| response)
    });
    current != live.iter().next().map(|entry| entry.1)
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

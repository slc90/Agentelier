use crate::{
    Chat,
    assistant::{self, ReplyAssets, ReplyMotion, ReplyTarget, Stage},
    replies::Requests,
};
use agentelier_bridge_connection::{
    HistoryMessage, MessageId, ReplyStatus, ResponseResult, SessionId,
};
use bevy::prelude::*;
use bevy_widgetry::{
    scene::WidgetrySceneCommandsExt, scroll_area::WidgetryScrollArea, text::WidgetryText,
};

#[derive(Component, Default)]
pub(super) struct Transcript {
    structure: u64,
}

#[derive(Clone, Copy, Component, PartialEq, Eq, Hash)]
pub(super) enum EntryKey {
    Message(SessionId, MessageId),
    Notice(SessionId, MessageId),
}

struct Entry<'a> {
    key: EntryKey,
    text: &'a str,
    user: bool,
    live: Option<LiveReply>,
    motion: Option<Stage>,
}

#[derive(Component)]
pub(super) struct Feedback;

#[derive(Component)]
pub(super) struct LiveReply(MessageId, SessionId);

const REPLY_BODY: usize = 1;
const REPLY_MOTION: usize = 2;

pub(super) fn show_progress(
    requests: Res<Requests>,
    replies: Query<(&LiveReply, &Children)>,
    mut texts: Query<(&mut Text, &mut Node)>,
    mut motions: Query<&mut ReplyMotion>,
) {
    if !requests.is_changed() {
        return;
    }
    for (live, children) in &replies {
        if let Some(assistant) = requests
            .progress(live.0, live.1)
            .filter(|text| !text.is_empty())
        {
            let (mut text, mut node) = texts
                .get_mut(children[REPLY_BODY])
                .unwrap_or_else(|reason| panic!("Missing streaming reply text: {reason}"));
            set_body(&mut text, &mut node, assistant);
            let mut motion = motions
                .get_mut(children[REPLY_MOTION])
                .unwrap_or_else(|reason| panic!("Missing streaming reply motion: {reason}"));
            motion
                .reborrow()
                .map_unchanged(|motion| &mut motion.stage)
                .set_if_neq(Stage::Speaking);
        }
    }
}

pub(super) fn scene() -> impl Scene {
    bsn! {
        Name("ChatTranscriptScroll") template(|_| Ok(crate::reading::ScrollRoot))
        @WidgetryScrollArea { @children: bsn_list! {
            Name("ChatTranscript") template(|_| Ok(Transcript::default()))
            Node { width: percent(100), padding: UiRect::all(px(14)), flex_direction: FlexDirection::Column, row_gap: px(10) }
        } }
        Node { flex_grow: 1.0, min_height: px(0), width: percent(100) }
    }
}

pub(super) fn render(
    chat: Res<Chat>,
    requests: Res<Requests>,
    mut roots: Query<(Entity, &mut Transcript, Option<&Children>)>,
    rows: Query<(&EntryKey, Option<&Children>), Without<Transcript>>,
    mut feedback: Query<(&mut Text, &mut Node), With<Feedback>>,
    mut texts: Query<(&mut Text, &mut Node), Without<Feedback>>,
    mut motions: Query<&mut ReplyMotion>,
    assets: Res<ReplyAssets>,
    mut commands: Commands,
) {
    for (root, mut marker, children) in &mut roots {
        if !chat.is_changed() && !marker.is_added() && marker.structure == requests.structure {
            continue;
        }
        marker.structure = requests.structure;
        let entries = chat
            .session()
            .map_or_else(Vec::new, |session| project(session, &requests));
        let mut previous: std::collections::HashMap<_, _> = children
            .into_iter()
            .flatten()
            .map(|child| {
                let (key, _) = rows
                    .get(*child)
                    .unwrap_or_else(|reason| panic!("Missing transcript row: {reason}"));
                (*key, *child)
            })
            .collect();
        let mut ordered = Vec::with_capacity(entries.len());
        for entry in entries {
            let entity = match previous.remove(&entry.key) {
                Some(entity) => {
                    let (_, children) = rows
                        .get(entity)
                        .unwrap_or_else(|reason| panic!("Missing transcript row: {reason}"));
                    let children = children.unwrap_or_else(|| panic!("Transcript row has no body"));
                    let body = if entry.motion.is_some() {
                        REPLY_BODY
                    } else {
                        0
                    };
                    let (mut text, mut node) = texts
                        .get_mut(children[body])
                        .unwrap_or_else(|reason| panic!("Missing transcript body: {reason}"));
                    set_body(&mut text, &mut node, entry.text);
                    if let Some(stage) = entry.motion {
                        motions
                            .get_mut(children[REPLY_MOTION])
                            .unwrap_or_else(|reason| panic!("Missing reply motion: {reason}"))
                            .map_unchanged(|motion| &mut motion.stage)
                            .set_if_neq(stage);
                    }
                    entity
                }
                None => {
                    let mut row = match entry.motion {
                        Some(stage) => {
                            let EntryKey::Message(session, response) = entry.key else {
                                unreachable!("Reply motion without a response");
                            };
                            commands.spawn_scene_with_error_handler(reply_bubble(
                                entry.text,
                                stage,
                                ReplyTarget { session, response },
                                assets.avatar.clone(),
                            ))
                        }
                        None => {
                            commands.spawn_scene_with_error_handler(bubble(entry.text, entry.user))
                        }
                    };
                    row.insert(entry.key);
                    #[cfg(feature = "brp")]
                    if let EntryKey::Message(session, message) = entry.key {
                        row.insert(agentelier_ui_runtime::brp::BrpEntity::new(
                            "chat",
                            format!("session/{session}/message/{message}"),
                        ));
                    }
                    row.id()
                }
            };
            if let Some(live) = entry.live {
                commands.entity(entity).insert(live);
            } else {
                commands.entity(entity).remove::<LiveReply>();
            }
            ordered.push(entity);
        }
        for removed in previous.into_values() {
            commands.entity(removed).despawn();
        }
        if !children
            .into_iter()
            .flatten()
            .copied()
            .eq(ordered.iter().copied())
        {
            commands.entity(root).replace_children(&ordered);
        }
    }
    for (mut text, mut node) in &mut feedback {
        set_body(&mut text, &mut node, chat.feedback());
    }
}

fn project<'a>(
    session: &'a agentelier_bridge_connection::Session,
    requests: &'a Requests,
) -> Vec<Entry<'a>> {
    let mut entries = Vec::new();
    let pending = requests.pending(session.id);
    let mut has_later_user = !pending.is_empty();
    for turn in session.turns.iter().rev() {
        let notice = match &turn.status {
            ReplyStatus::Interrupted => Some("回复已中断"),
            ReplyStatus::Stopped => Some("回复已停止"),
            ReplyStatus::Failed(reason)
                if !session
                    .send_restriction()
                    .is_some_and(|limit| limit.message() == reason) =>
            {
                Some(reason.as_str())
            }
            _ => None,
        };
        if let Some(text) = notice {
            entries.push(Entry {
                key: EntryKey::Notice(session.id, turn.id),
                text,
                user: false,
                live: None,
                motion: None,
            });
        }
        if let Some((response, assistant)) = requests.response(session.id, turn.id) {
            entries.push(Entry {
                key: EntryKey::Message(session.id, response),
                text: assistant,
                user: false,
                live: Some(LiveReply(session.id, response)),
                motion: Some(requests.stage(session.id, response, assistant)),
            });
        }
        for entry in turn.messages.iter().rev() {
            match entry {
                HistoryMessage::User(user) => {
                    entries.push(user_entry(session.id, user));
                    has_later_user = true;
                }
                HistoryMessage::Assistant(reply) => {
                    let stage = requests.stage(session.id, reply.id, &reply.text);
                    if stage == Stage::Failure
                        || (!reply.text.is_empty()
                            && (!has_later_user
                                || matches!(reply.result, ResponseResult::Completed(_))))
                    {
                        entries.push(Entry {
                            key: EntryKey::Message(session.id, reply.id),
                            text: &reply.text,
                            user: false,
                            live: None,
                            motion: Some(stage),
                        });
                    }
                }
            }
        }
    }
    entries.reverse();
    entries.extend(pending.iter().map(|user| user_entry(session.id, user)));
    entries
}

fn user_entry(id: SessionId, user: &agentelier_bridge_connection::UserMessage) -> Entry<'_> {
    Entry {
        key: EntryKey::Message(id, user.id),
        text: &user.text,
        user: true,
        live: None,
        motion: None,
    }
}

fn set_body(text: &mut Text, node: &mut Node, value: &str) {
    if text.0 != value {
        text.0 = value.to_owned();
        node.display = body_display(value);
    }
}

fn body_display(text: &str) -> Display {
    if text.is_empty() {
        Display::None
    } else {
        Display::Flex
    }
}

fn reply_bubble(
    message: &str,
    stage: Stage,
    target: ReplyTarget,
    avatar: Handle<Image>,
) -> impl Scene {
    let display = body_display(message);
    let message = message.to_owned();
    bsn! {
        Node { max_width: percent(85), align_self: AlignSelf::Start, padding: UiRect::axes(px(12),px(8)),
            flex_direction: FlexDirection::Column, align_items: AlignItems::Start, row_gap: px(5),
            border_radius: BorderRadius::all(px(8)) }
        BackgroundColor(Color::srgb_u8(43, 43, 43))
        Children [
            @assistant::avatar(avatar)--
            Text({message.clone()}) WidgetryText Node { display, max_width: percent(100) }
            TextLayout { linebreak: bevy::text::LineBreak::WordOrCharacter }--
            @assistant::motion(stage, target)
        ]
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

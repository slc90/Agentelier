use crate::assistant::{self, ReplyMotion};
use agentelier_bridge_connection::{
    HistoryMessage, MessageId, ReplyStatus, ResponseResult, SessionId, TurnId,
};
use agentelier_ui_assistant_animation::AssistantAssets;
use agentelier_ui_avatar::DefaultUserAvatar;
use agentelier_ui_chat_activity::ChatActivity;
use agentelier_ui_chat_activity::{CompactionTarget, MotionTarget, ReplyTarget, Stage};
use agentelier_ui_chat_session::Chat;
use bevy::prelude::*;
use bevy_widgetry::{
    scene::WidgetrySceneCommandsExt,
    scroll_area::WidgetryScrollArea,
    text::{WidgetryText, WidgetryTextColorOverrides, WidgetryTextStateColorOverrides},
};

#[derive(Component, Default)]
pub(super) struct Transcript {
    structure: u64,
}

#[derive(Clone, Copy, Component, PartialEq, Eq, Hash)]
pub(super) enum EntryKey {
    Message(SessionId, MessageId),
    Notice(SessionId, TurnId),
    Compaction(CompactionTarget),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Speaker {
    User,
    Assistant,
}

struct Entry<'a> {
    key: EntryKey,
    turn: Option<TurnId>,
    text: &'a str,
    live: Option<LiveReply>,
    motion: Option<Stage>,
}

impl Entry<'_> {
    fn speaker(&self) -> Option<Speaker> {
        match (self.key, self.motion) {
            (EntryKey::Message(..), None) => Some(Speaker::User),
            (EntryKey::Message(..), Some(_)) => Some(Speaker::Assistant),
            _ => None,
        }
    }
}

#[derive(Component)]
pub(super) struct LiveReply {
    session: SessionId,
    response: MessageId,
}

const MESSAGE_AVATAR_SIZE: u32 = 48;
const SPEAKER_CHANGE_MARGIN: f32 = 8.0;
const USER_BUBBLE: Color = Color::srgb_u8(0xCB, 0xE5, 0xFA);
const ASSISTANT_BUBBLE: Color = Color::srgb_u8(0xD8, 0xEB, 0xDF);
const MESSAGE_TEXT: Color = Color::srgb_u8(0x24, 0x24, 0x24);
const MESSAGE_BODY: usize = 1;
const REPLY_MOTION: usize = 2;
const COMPACTION_MOTION: usize = 1;

pub(super) fn show_progress(
    requests: Res<ChatActivity>,
    replies: Query<(&LiveReply, &Children)>,
    mut texts: Query<(&mut Text, &mut Node)>,
    mut motions: Query<&mut ReplyMotion>,
) {
    if !requests.is_changed() {
        return;
    }
    for (live, children) in &replies {
        if let Some(assistant) = requests
            .progress(live.session, live.response)
            .filter(|text| !text.is_empty())
        {
            let (mut text, mut node) = texts
                .get_mut(children[MESSAGE_BODY])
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

pub fn scene() -> impl Scene {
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
    requests: Res<ChatActivity>,
    mut roots: Query<(Entity, &mut Transcript, Option<&Children>)>,
    mut rows: Query<(&EntryKey, Option<&Children>, &mut Node)>,
    mut texts: Query<(&mut Text, &mut Node), Without<EntryKey>>,
    mut motions: Query<&mut ReplyMotion>,
    assets: Res<AssistantAssets>,
    user_avatar: Res<DefaultUserAvatar>,
    mut commands: Commands,
) {
    for (root, mut marker, children) in &mut roots {
        if !chat.is_changed() && !marker.is_added() && marker.structure == requests.structure() {
            continue;
        }
        marker.structure = requests.structure();
        let entries = chat
            .session()
            .map_or_else(Vec::new, |session| project(session, &requests));
        let mut previous: std::collections::HashMap<_, _> = children
            .into_iter()
            .flatten()
            .map(|child| {
                let (key, _, _) = rows
                    .get(*child)
                    .unwrap_or_else(|reason| panic!("Missing transcript row: {reason}"));
                (*key, *child)
            })
            .collect();
        let mut ordered = Vec::with_capacity(entries.len());
        let mut previous_speaker = None;
        for entry in entries {
            let switches_speaker = entry.speaker().is_some_and(|speaker| {
                previous_speaker
                    .replace(speaker)
                    .is_some_and(|previous| previous != speaker)
            });
            let top_margin = if switches_speaker {
                px(SPEAKER_CHANGE_MARGIN)
            } else {
                px(0)
            };
            let entity = match previous.remove(&entry.key) {
                Some(entity) => {
                    let (_, children, mut row) = rows
                        .get_mut(entity)
                        .unwrap_or_else(|reason| panic!("Missing transcript row: {reason}"));
                    row.reborrow()
                        .map_unchanged(|node| &mut node.margin.top)
                        .set_if_neq(top_margin);
                    let children = children.unwrap_or_else(|| panic!("Transcript row has no body"));
                    let (body, motion_index) = match entry.key {
                        EntryKey::Compaction(_) => (0, COMPACTION_MOTION),
                        EntryKey::Message(..) => (MESSAGE_BODY, REPLY_MOTION),
                        EntryKey::Notice(..) => (0, 0),
                    };
                    let (mut text, mut node) = texts
                        .get_mut(children[body])
                        .unwrap_or_else(|reason| panic!("Missing transcript body: {reason}"));
                    set_body(&mut text, &mut node, entry.text);
                    if let Some(stage) = entry.motion {
                        motions
                            .get_mut(children[motion_index])
                            .unwrap_or_else(|reason| panic!("Missing reply motion: {reason}"))
                            .map_unchanged(|motion| &mut motion.stage)
                            .set_if_neq(stage);
                    }
                    entity
                }
                None => {
                    let mut row = match (entry.key, entry.motion) {
                        (EntryKey::Message(session, response), Some(stage)) => commands
                            .spawn_scene_with_error_handler(reply_bubble(
                                entry.text,
                                stage,
                                ReplyTarget { session, response },
                                assets.avatar(),
                                top_margin,
                            )),
                        (EntryKey::Compaction(target), Some(stage)) => commands
                            .spawn_scene_with_error_handler(compaction_bubble(
                                entry.text, stage, target,
                            )),
                        (EntryKey::Message(session, message), None) => commands
                            .spawn_scene_with_error_handler(user_bubble(
                                entry.text,
                                session,
                                message,
                                &user_avatar,
                                top_margin,
                            )),
                        (EntryKey::Notice(..), None) => {
                            commands.spawn_scene_with_error_handler(notice_bubble(entry.text))
                        }
                        _ => unreachable!("Unexpected transcript motion target"),
                    };
                    row.insert(entry.key);
                    #[cfg(feature = "brp")]
                    {
                        let key = match entry.key {
                            EntryKey::Message(session, message) => {
                                format!("session/{session}/message/{message}")
                            }
                            EntryKey::Notice(session, turn) => {
                                format!("session/{session}/turn/{turn}/notice")
                            }
                            EntryKey::Compaction(target) => {
                                format!("session/{}/compaction/{}", target.session, target.id)
                            }
                        };
                        row.insert(agentelier_ui_runtime::brp::BrpEntity::new("chat", key));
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
}

fn project<'a>(
    session: &'a agentelier_bridge_connection::Session,
    requests: &'a ChatActivity,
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
                turn: Some(turn.id),
                text,
                live: None,
                motion: None,
            });
        }
        if let Some((response, assistant)) = requests.response(session.id, turn.id) {
            entries.push(Entry {
                key: EntryKey::Message(session.id, response),
                turn: Some(turn.id),
                text: assistant,
                live: Some(LiveReply {
                    session: session.id,
                    response,
                }),
                motion: Some(requests.stage(session.id, response, assistant)),
            });
        }
        for entry in turn.messages.iter().rev() {
            match entry {
                HistoryMessage::User(user) => {
                    entries.push(user_entry(session.id, Some(turn.id), user));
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
                            turn: Some(turn.id),
                            text: &reply.text,
                            live: None,
                            motion: Some(stage),
                        });
                    }
                }
            }
        }
    }
    entries.reverse();
    entries.extend(
        pending
            .iter()
            .map(|user| user_entry(session.id, None, user)),
    );
    for activity in requests.compactions(session.id) {
        let target = activity.target;
        let position = activity
            .after_reply
            .and_then(|reply| {
                entries
                    .iter()
                    .position(|entry| entry.key == EntryKey::Message(session.id, reply))
                    .map(|index| index + 1)
            })
            .or_else(|| {
                entries
                    .iter()
                    .position(|entry| entry.turn == Some(target.turn))
            })
            .unwrap_or(entries.len());
        entries.insert(
            position,
            Entry {
                key: EntryKey::Compaction(target),
                turn: Some(target.turn),
                text: "正在压缩上下文…",
                live: None,
                motion: Some(activity.stage),
            },
        );
    }
    entries
}

fn user_entry(
    id: SessionId,
    turn: Option<TurnId>,
    user: &agentelier_bridge_connection::UserMessage,
) -> Entry<'_> {
    Entry {
        key: EntryKey::Message(id, user.id),
        turn,
        text: &user.text,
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
    top_margin: Val,
) -> impl Scene {
    let body = message_body(message, ASSISTANT_BUBBLE);
    bsn! {
        @message_row(Speaker::Assistant, top_margin)
        Children [
            @assistant::avatar(avatar, MESSAGE_AVATAR_SIZE) @avatar_address(target.session, target.response)--
            @body--
            @assistant::motion(stage, MotionTarget::Reply(target))
        ]
    }
}

fn compaction_bubble(message: &str, stage: Stage, target: CompactionTarget) -> impl Scene {
    let message = message.to_owned();
    bsn! {
        Name("ChatCompaction")
        Node { max_width: percent(85), align_self: AlignSelf::Start, padding: UiRect::axes(px(12), px(8)),
            flex_direction: FlexDirection::Column, align_items: AlignItems::Start, row_gap: px(4),
            border_radius: BorderRadius::all(px(8)) }
        BackgroundColor(Color::srgb_u8(43, 43, 43))
        Children [
            Text({message.clone()}) WidgetryText--
            @assistant::compaction_motion(stage, target)
        ]
    }
}

fn user_bubble(
    text: &str,
    session: SessionId,
    message: MessageId,
    avatar: &DefaultUserAvatar,
    top_margin: Val,
) -> impl Scene + use<> {
    let body = message_body(text, USER_BUBBLE);
    let avatar = avatar.message_avatar(MESSAGE_AVATAR_SIZE);
    bsn! {
        @message_row(Speaker::User, top_margin)
        Children [
            @avatar @avatar_address(session, message)--
            @body
        ]
    }
}

fn message_row(speaker: Speaker, top_margin: Val) -> impl Scene {
    let (align_self, align_items) = match speaker {
        Speaker::User => (AlignSelf::End, AlignItems::End),
        Speaker::Assistant => (AlignSelf::Start, AlignItems::Start),
    };
    bsn! {
        Node { width: percent(85), align_self, align_items, flex_direction: FlexDirection::Column,
            row_gap: px(5), margin: {UiRect::top(top_margin)} }
    }
}

fn message_body(message: &str, background: Color) -> impl Scene + use<> {
    let display = body_display(message);
    let message = message.to_owned();
    let colors = WidgetryTextColorOverrides {
        normal: WidgetryTextStateColorOverrides {
            foreground: Some(MESSAGE_TEXT),
        },
        ..default()
    };
    bsn! {
        Text({message.clone()}) @WidgetryText { @colors: colors }
        TextLayout { linebreak: bevy::text::LineBreak::WordOrCharacter }
        Node { display, max_width: percent(100), padding: UiRect::axes(px(12), px(8)),
            border_radius: BorderRadius::all(px(8)) }
        BackgroundColor(background)
    }
}

fn notice_bubble(message: &str) -> impl Scene {
    let message = message.to_owned();
    bsn! {
        Node { max_width: percent(85), align_self: AlignSelf::Start, padding: UiRect::axes(px(12),px(8)), border_radius: BorderRadius::all(px(8)) }
        BackgroundColor(Color::srgb_u8(43, 43, 43))
        Children [ Text({message.clone()}) WidgetryText TextLayout { linebreak: bevy::text::LineBreak::WordOrCharacter } ]
    }
}

fn avatar_address(_session: SessionId, _message: MessageId) -> impl Scene {
    #[cfg(feature = "brp")]
    return bsn! {
        template(move |_| Ok(agentelier_ui_runtime::brp::BrpEntity::new(
            "chat", format!("session/{_session}/message/{_message}/avatar"),
        )))
    };
    #[cfg(not(feature = "brp"))]
    bsn! {}
}

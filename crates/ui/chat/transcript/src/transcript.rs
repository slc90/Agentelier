use crate::assistant::{self, ReplyMotion};
use crate::body::ReplyBody;
use crate::projection::{Entry, EntryKey, LiveReply, NoticeStyle, ReplyLine, project};
use agentelier_bridge_connection::{MessageId, Session, SessionId, TurnId};
use agentelier_ui_assistant_animation::AssistantAssets;
use agentelier_ui_avatar::DefaultUserAvatar;
use agentelier_ui_chat_activity::ChatActivity;
use agentelier_ui_chat_activity::{CompactionTarget, MotionTarget, Stage};
use agentelier_ui_chat_session::{Chat, TranscriptBackdrop};
use agentelier_ui_theme::{self as theme, Wash, surface};
use bevy::prelude::*;
use bevy_widgetry::{
    scene::WidgetrySceneCommandsExt,
    scroll_area::{ScrollbarPolicy, ScrollbarVisibility, WidgetryScrollArea},
    text::WidgetryText,
};

#[derive(Component, Default)]
pub(super) struct Transcript {
    structure: u64,
    pub(super) reply_pending: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Speaker {
    User,
    Assistant,
}

impl EntryKey {
    fn speaker(self) -> Option<Speaker> {
        match self {
            Self::User(..) => Some(Speaker::User),
            Self::Preparing(..)
            | Self::Assistant(..)
            | Self::Notice(_, _, NoticeStyle::Assistant) => Some(Speaker::Assistant),
            _ => None,
        }
    }

    pub(super) fn source(self, body: Entity, children: &Query<&Children>) -> Entity {
        match self {
            Self::User(..) | Self::Notice(..) => children
                .get(body)
                .unwrap_or_else(|error| panic!("Missing text bubble children: {error}"))[0],
            _ => body,
        }
    }

    pub(super) fn body_index(self) -> usize {
        match self {
            Self::User(..) => USER_TEXT,
            Self::Preparing(..)
            | Self::Assistant(..)
            | Self::Notice(_, _, NoticeStyle::Assistant) => MESSAGE_BODY,
            Self::Notice(_, _, NoticeStyle::Status) | Self::Compaction(..) => 0,
            Self::Question(..) | Self::Tool(..) => {
                unreachable!("Tool animations have no message body")
            }
        }
    }

    fn reply_address(self) -> String {
        match self {
            Self::Preparing(session, user) => format!("session/{session}/preparing/{user}"),
            Self::Assistant(session, source) => assistant_address(session, source),
            _ => unreachable!("Only assistant reply rows have a reply address"),
        }
    }
}

const MESSAGE_AVATAR_SIZE: u32 = 64;
const SPEAKER_CHANGE_MARGIN: f32 = 8.0;
const USER_BUBBLE: Color = Color::srgba_u8(213, 247, 245, 147);
const MESSAGE_BODY: usize = 1;
const USER_TEXT: usize = 2;
const SHORT_DOCUMENT_LABEL: usize = 24;
const REPLY_MOTION: usize = 2;
const COMPACTION_MOTION: usize = 1;
const TRANSCRIPT_LEFT_PADDING: f32 = 24.0;
pub(super) const TRANSCRIPT_PADDING: f32 = 14.0;
pub(super) const TRANSCRIPT_ROW_GAP: f32 = 10.0;

pub(super) fn show_progress(
    requests: Res<ChatActivity>,
    chat: Res<Chat>,
    asset_server: Res<AssetServer>,
    replies: Query<(&LiveReply, &ReplyLine, &Children)>,
    mut bodies: Query<(&mut ReplyBody, &Children, &mut Node)>,
    content_children: Query<&Children>,
    mut texts: Query<&mut Text>,
    mut commands: Commands,
) {
    if !requests.is_changed() {
        return;
    }
    let Some(session) = chat.session() else {
        return;
    };
    let font = asset_server.load(bevy_widgetry_asset::BuiltinFont::Default.path());
    for (live, line, children) in &replies {
        if let Some(messages) =
            requests.progress_messages(live.target.session, live.target.response)
        {
            let mut value = live.prefix.clone();
            for source in &line.sources {
                if source.response == live.target.response
                    && let Some(message) = messages
                        .iter()
                        .find(|message| message.output_index == source.output_index)
                {
                    value.push_str(&message.text);
                }
            }
            if line.speech && !live.prefix.is_empty() {
                let suffix = &value[live.prefix.len()..];
                if agentelier_bridge_connection::repeats_speech(suffix, &live.prefix) {
                    value.drain(..live.prefix.len());
                } else if live.prefix.trim_end().starts_with(suffix) {
                    value.truncate(live.prefix.trim_end().len());
                }
            }
            let (mut body, children, mut node) = bodies
                .get_mut(children[MESSAGE_BODY])
                .unwrap_or_else(|reason| panic!("Missing streaming reply text: {reason}"));
            let root = children[0];
            let parts = content_children
                .get(root)
                .unwrap_or_else(|reason| panic!("Missing reply content: {reason}"));
            body.update(
                &value,
                false,
                session,
                &font,
                root,
                parts,
                &mut node,
                &mut texts,
                &mut commands,
            );
        }
    }
}

pub fn scene() -> impl Scene {
    bsn! {
        Node { flex_grow: 1., min_height: px(0), width: percent(100), flex_direction: FlexDirection::Column }
        Children [ @scroll_area()-- @crate::writing::scene() ]
    }
}

fn scroll_area() -> impl Scene {
    let scrollbar_visibility = ScrollbarVisibility {
        vertical: ScrollbarPolicy::Always,
        ..default()
    };
    bsn! {
        Name("ChatTranscriptScroll") template(|_| Ok(crate::reading::ScrollRoot))
        @WidgetryScrollArea {
            @scrollbar_visibility: scrollbar_visibility,
            @content: bsn! { TranscriptBackdrop },
            @children: bsn_list! {
                TranscriptBackdrop
                Node {
                    width: percent(100),
                    padding: {UiRect { left: px(TRANSCRIPT_LEFT_PADDING), ..UiRect::all(px(TRANSCRIPT_PADDING)) }},
                    flex_direction: FlexDirection::Column, row_gap: px(TRANSCRIPT_ROW_GAP),
                }
                Children [
                    Name("ChatTranscript") TranscriptBackdrop template(|_| Ok(Transcript::default()))
                    Node { width: percent(100), flex_direction: FlexDirection::Column, row_gap: px(TRANSCRIPT_ROW_GAP) }--
                    @crate::status::scene()
                ]
            }
        }
        Node { flex_grow: 1.0, min_height: px(0), width: percent(100) }
    }
}

pub(super) fn render(
    chat: Res<Chat>,
    requests: Res<ChatActivity>,
    mut reading: ResMut<crate::reading::Reading>,
    mut roots: Query<
        (Entity, &mut Transcript, &mut Node, Option<&Children>),
        (Without<ReplyBody>, Without<EntryKey>),
    >,
    mut rows: Query<(&EntryKey, Option<&Children>, &mut Node), Without<ReplyBody>>,
    mut bodies: Query<(&mut ReplyBody, &Children, &mut Node)>,
    content_children: Query<&Children>,
    mut texts: Query<&mut Text>,
    mut motions: Query<&mut ReplyMotion>,
    assets: Res<AssistantAssets>,
    asset_server: Res<AssetServer>,
    user_avatar: Res<DefaultUserAvatar>,
    mut commands: Commands,
) {
    for (root, mut marker, mut container, children) in &mut roots {
        let rebuild =
            chat.is_changed() || marker.is_added() || marker.structure != requests.structure();
        if !rebuild && !reading.window.dirty {
            continue;
        }
        marker.structure = requests.structure();
        marker.reply_pending = chat
            .session()
            .is_some_and(|session| requests.contains(session.id));
        let font = asset_server.load(bevy_widgetry_asset::BuiltinFont::Default.path());
        let mut previous: std::collections::HashMap<_, _> = children
            .into_iter()
            .flatten()
            .map(|child| {
                let (key, ..) = rows
                    .get(*child)
                    .unwrap_or_else(|reason| panic!("Missing transcript row: {reason}"));
                (*key, *child)
            })
            .collect();
        let entries = chat
            .session()
            .map_or_else(Vec::new, |session| project(session, &requests, &previous));
        if rebuild {
            reading
                .window
                .rebuild(entries.iter().map(|entry| entry.key));
        }
        let target = reading.target;
        let (range, padding) = reading.window.mount(target);
        container
            .reborrow()
            .map_unchanged(|node| &mut node.padding)
            .set_if_neq(padding);
        let mut ordered = Vec::with_capacity(range.len());
        let mut previous_speaker = entries[..range.start]
            .iter()
            .rev()
            .find_map(|entry| entry.key.speaker());
        for mut entry in entries.into_iter().skip(range.start).take(range.len()) {
            crate::citations::format_links(&mut entry);
            let formatted = entry.line.as_ref().is_some_and(|line| line.terminal);
            let switches_speaker = entry.key.speaker().is_some_and(|speaker| {
                previous_speaker
                    .replace(speaker)
                    .is_some_and(|previous| previous != speaker)
            });
            let top_margin = if switches_speaker {
                px(SPEAKER_CHANGE_MARGIN)
            } else {
                px(0)
            };
            let existing = std::iter::once(entry.key)
                .chain(entry.replaces.into_iter().flatten())
                .find_map(|key| previous.remove(&key));
            let entity = match existing {
                Some(entity)
                    if matches!(entry.key, EntryKey::Tool(..) | EntryKey::Question(..)) =>
                {
                    entity
                }
                Some(entity) => {
                    let (old_key, children, mut row) = rows
                        .get_mut(entity)
                        .unwrap_or_else(|reason| panic!("Missing transcript row: {reason}"));
                    row.reborrow()
                        .map_unchanged(|node| &mut node.margin.top)
                        .set_if_neq(top_margin);
                    let children = children.unwrap_or_else(|| panic!("Transcript row has no body"));
                    let body_entity = children[entry.key.body_index()];
                    if *old_key != entry.key {
                        let address = entry.key.reply_address();
                        let replacement = commands
                            .spawn_scene_with_error_handler(reply_body(
                                &entry,
                                formatted,
                                &font,
                                address.clone(),
                                chat.session()
                                    .unwrap_or_else(|| panic!("Reply row has no active session")),
                            ))
                            .id();
                        let mut order = children.to_vec();
                        order[MESSAGE_BODY] = replacement;
                        commands.entity(body_entity).despawn();
                        commands
                            .entity(entity)
                            .replace_children(&order)
                            .insert(entry.key);
                        #[cfg(feature = "brp")]
                        {
                            use agentelier_ui_runtime::brp::BrpEntity;
                            commands
                                .entity(entity)
                                .insert(BrpEntity::new("chat", address.clone()));
                            commands
                                .entity(children[0])
                                .insert(BrpEntity::new("chat", format!("{address}/avatar")));
                        }
                    } else if matches!(entry.key, EntryKey::Assistant(..)) {
                        let (mut body, children, mut node) = bodies
                            .get_mut(body_entity)
                            .unwrap_or_else(|reason| panic!("Missing reply body: {reason}"));
                        let session = chat
                            .session()
                            .unwrap_or_else(|| panic!("Reply row has no active session"));
                        let root = children[0];
                        let parts = content_children
                            .get(root)
                            .unwrap_or_else(|reason| panic!("Missing reply content: {reason}"));
                        body.update(
                            &entry.text,
                            formatted,
                            session,
                            &font,
                            root,
                            parts,
                            &mut node,
                            &mut texts,
                            &mut commands,
                        );
                    } else if !entry
                        .screenshots
                        .iter()
                        .any(|image| matches!(image.sticker, Some(StickerPlacement::Inline { .. })))
                    {
                        let mut text = texts
                            .get_mut(entry.key.source(body_entity, &content_children))
                            .unwrap_or_else(|reason| panic!("Missing transcript text: {reason}"));
                        if text.0 != entry.text {
                            text.0 = entry.text.to_string();
                        }
                    }
                    if let Some((target, stage)) = entry.motion {
                        let motion_index = if matches!(target, MotionTarget::Compaction(_)) {
                            COMPACTION_MOTION
                        } else {
                            REPLY_MOTION
                        };
                        let mut motion = motions
                            .get_mut(children[motion_index])
                            .unwrap_or_else(|reason| panic!("Missing reply motion: {reason}"));
                        motion
                            .reborrow()
                            .map_unchanged(|motion| &mut motion.target)
                            .set_if_neq(target);
                        motion
                            .map_unchanged(|motion| &mut motion.stage)
                            .set_if_neq(stage);
                    }
                    entity
                }
                None => {
                    let mut row = match (entry.key, entry.motion) {
                        (
                            EntryKey::Assistant(..) | EntryKey::Preparing(..),
                            Some((
                                target @ (MotionTarget::Reply(_) | MotionTarget::Preparing),
                                stage,
                            )),
                        ) => {
                            let address = entry.key.reply_address();
                            commands.spawn_scene_with_error_handler(reply_bubble(
                                reply_body(
                                    &entry,
                                    formatted,
                                    &font,
                                    address.clone(),
                                    chat.session().unwrap_or_else(|| {
                                        panic!("Reply row has no active session")
                                    }),
                                ),
                                stage,
                                target,
                                assets.avatar(),
                                top_margin,
                                address,
                            ))
                        }
                        (EntryKey::Question(..), None) => {
                            let (args, output) = entry
                                .question
                                .unwrap_or_else(|| panic!("Question entry missing"));
                            let set = agentelier_ui_question_card::QuestionSet::parse(args)
                                .unwrap_or_else(|error| panic!("Invalid saved question: {error}"));
                            let answers = output.map(|value| {
                                serde_json::from_str(value).unwrap_or_else(|error| {
                                    panic!("Invalid saved answers: {error}")
                                })
                            });
                            commands.spawn_scene_with_error_handler(
                                agentelier_ui_question_card::QuestionCard::history(set, answers),
                            )
                        }
                        (EntryKey::Tool(session, turn), _) => commands
                            .spawn_scene_with_error_handler(crate::work_log::scene(session, turn)),
                        (
                            EntryKey::Compaction(target),
                            Some((MotionTarget::Compaction(_), stage)),
                        ) => commands.spawn_scene_with_error_handler(compaction_bubble(
                            &entry.text,
                            stage,
                            target,
                        )),
                        (EntryKey::User(session, message), None) => commands
                            .spawn_scene_with_error_handler(user_bubble(
                                &entry,
                                session,
                                message,
                                &font,
                                &user_avatar,
                                top_margin,
                            )),
                        (EntryKey::Notice(session, turn, NoticeStyle::Assistant), None) => commands
                            .spawn_scene_with_error_handler(assistant_notice(
                                &entry.text,
                                assets.avatar(),
                                top_margin,
                                notice_address(session, turn),
                            )),
                        (EntryKey::Notice(session, turn, NoticeStyle::Status), None) => commands
                            .spawn_scene_with_error_handler(notice_bubble(
                                &entry.text,
                                notice_address(session, turn),
                            )),
                        _ => unreachable!("Unexpected transcript motion target"),
                    };
                    row.insert(entry.key);
                    #[cfg(feature = "brp")]
                    {
                        let key = match entry.key {
                            EntryKey::User(session, message) => {
                                if !entry.documents.is_empty() {
                                    row.insert(crate::brp::Documents::new(entry.documents));
                                }
                                format!("session/{session}/message/{message}")
                            }
                            EntryKey::Assistant(..) | EntryKey::Preparing(..) => {
                                entry.key.reply_address()
                            }
                            EntryKey::Notice(session, turn, _) => notice_address(session, turn),
                            EntryKey::Question(session, id) => {
                                format!("session/{session}/answer/{id}")
                            }
                            EntryKey::Tool(session, turn) => {
                                format!("session/{session}/tools/{turn}")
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
            if let EntryKey::Tool(..) = entry.key {
                commands
                    .entity(entity)
                    .insert_if_neq(crate::work_log::Log::new(entry.calls));
            }
            if let Some(line) = entry.line {
                commands.entity(entity).insert(line);
            }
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

fn body_display(text: &str) -> Display {
    if text.is_empty() {
        Display::None
    } else {
        Display::Flex
    }
}

fn reply_bubble(
    body: impl Scene,
    stage: Stage,
    target: MotionTarget,
    avatar: Handle<Image>,
    top_margin: Val,
    address: String,
) -> impl Scene {
    bsn! {
        @message_row(Speaker::Assistant, top_margin)
        Children [
            @assistant::avatar(avatar, MESSAGE_AVATAR_SIZE) @assistant_avatar_address(address)--
            @body--
            @assistant::reply_motion(stage, target)
        ]
    }
}

fn reply_body(
    entry: &Entry,
    formatted: bool,
    font: &Handle<Font>,
    address: String,
    session: &Session,
) -> impl Scene + use<> {
    let preparing = matches!(entry.key, EntryKey::Preparing(..));
    let body = (!preparing).then(|| {
        ReplyBody::scene(
            &entry.text,
            formatted,
            font,
            address,
            session,
            entry
                .turn
                .unwrap_or_else(|| panic!("Reply row has no turn")),
        )
    });
    let waiting = preparing.then_some(bsn! { Text("") Node { display: Display::None } });
    bsn! { @body @waiting }
}

fn assistant_address(session: SessionId, source: crate::projection::SourceMessage) -> String {
    match source.output_index {
        Some(index) => format!(
            "session/{session}/response/{}/output/{index}",
            source.response
        ),
        None => format!("session/{session}/message/{}", source.response),
    }
}

fn assistant_avatar_address(_address: String) -> impl Scene {
    #[cfg(feature = "brp")]
    return bsn! {
        template(move |_| Ok(agentelier_ui_runtime::brp::BrpEntity::new(
            "chat", format!("{_address}/avatar"),
        )))
    };
    #[cfg(not(feature = "brp"))]
    bsn! {}
}

fn compaction_bubble(message: &str, stage: Stage, target: CompactionTarget) -> impl Scene {
    let message = message.to_owned();
    bsn! {
        Name("ChatCompaction")
        Node { max_width: percent(85), align_self: AlignSelf::Start, padding: UiRect::axes(px(12), px(8)),
            flex_direction: FlexDirection::Column, align_items: AlignItems::Start, row_gap: px(4),
            border_radius: BorderRadius::all(px(8)) }
        BackgroundColor(theme::DIALOG) @surface(Wash::Glaze)
        Children [
            Text({message.clone()}) WidgetryText--
            @assistant::compaction_motion(stage, target)
        ]
    }
}

use agentelier_bridge_connection::{StickerPlacement, UserScreenshot};
fn user_bubble(
    entry: &Entry<'_>,
    session: SessionId,
    message: MessageId,
    font: &Handle<Font>,
    avatar: &DefaultUserAvatar,
    top_margin: Val,
) -> impl Scene + use<> {
    let body = message_body(
        &entry.text,
        entry.screenshots,
        font,
        format!("session/{session}/message/{message}"),
    );
    let mut attachments: Vec<Box<dyn Scene>> = entry
        .screenshots
        .iter()
        .filter(|image| !matches!(image.sticker,Some(StickerPlacement::Inline{..})))
        .cloned()
        .map(|image| {
            if image.sticker.is_some(){
                let limit=160.0;
                let scale=(limit/image.width.max(image.height) as f32).min(1.0);
                let size=Vec2::new(image.width as f32,image.height as f32)*scale;
                return Box::new(bsn!{Name("ChatBlockSticker") template(move |_|Ok(agentelier_ui_chat_session::ScreenshotThumbnail(image.clone()))) Node{width:px(size.x),height:px(size.y)}}) as Box<dyn Scene>;
            }
            Box::new(agentelier_ui_chat_session::screenshot_thumbnail(image)) as Box<dyn Scene>
        })
        .collect();
    for document in entry.documents {
        let size = agentelier_ui_chat_session::document_size(document.size());
        let label = format!("{}  ·  {size}", document.filename);
        let linebreak = if label.chars().count() <= SHORT_DOCUMENT_LABEL {
            bevy::text::LineBreak::NoWrap
        } else {
            bevy::text::LineBreak::WordOrCharacter
        };
        let address = format!(
            "session/{session}/message/{message}/document/{}",
            document.id
        );
        attachments.push(Box::new(bsn! {
            Name("ChatUserDocument")
            @agentelier_ui_chat_session::address_scene(address)
            Text({label.clone()}) @agentelier_markdown::message_ink()
            TextLayout { linebreak }
            Node { max_width: percent(100), padding: UiRect::axes(px(13), px(8)),
                border_radius: BorderRadius::all(px(10)) }
            BackgroundColor(USER_BUBBLE) @surface(Wash::Mist)
        }));
    }
    for audio in entry.audios {
        let name = audio.filename.clone();
        let address = format!("session/{session}/message/{message}/audio/{}", audio.id);
        let preview = agentelier_ui_chat_session::audio_preview(audio.clone(), address.clone());
        attachments.push(Box::new(bsn! {
            Name("ChatUserAudio")
            @agentelier_ui_chat_session::address_scene(address)
            Node { width: px(380), max_width: percent(100), flex_direction: FlexDirection::Column,
                padding: UiRect::axes(px(13), px(8)), row_gap: px(5), border_radius: BorderRadius::all(px(12)) }
            BackgroundColor(USER_BUBBLE) @surface(Wash::Mist)
            Children [
                Text({name.clone()}) @agentelier_markdown::message_ink()
                TextLayout { linebreak: bevy::text::LineBreak::WordOrCharacter }--
                @preview
            ]
        }));
    }
    let display = if attachments.is_empty() {
        Display::None
    } else {
        Display::Flex
    };
    let avatar = avatar.message_avatar(MESSAGE_AVATAR_SIZE);
    bsn! {
        @message_row(Speaker::User, top_margin)
        Children [
            @avatar @avatar_address(session, message)--
            Node { display, width: percent(100), flex_wrap: FlexWrap::Wrap,
                justify_content: JustifyContent::End, align_items: AlignItems::Center, column_gap: px(6), row_gap: px(6) }
            Children [{attachments}]--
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

fn message_body(
    message: &str,
    images: &[UserScreenshot],
    font: &Handle<Font>,
    address: String,
) -> impl Scene + use<> {
    let display = body_display(message);
    let mut inline = images
        .iter()
        .enumerate()
        .filter_map(|(index, image)| {
            let Some(StickerPlacement::Inline { byte }) = image.sticker else {
                return None;
            };
            Some((byte, index, image))
        })
        .collect::<Vec<_>>();
    inline.sort_by_key(|entry| entry.0);
    let message = message.to_owned();
    let note: Box<dyn Scene> = if inline.is_empty() {
        Box::new(
            bsn! {            Name("ChatUserNote") Text({message.clone()}) @agentelier_markdown::message_ink()
            @agentelier_markdown::selectable()
            Node { width: percent(100), min_width: px(0) }
            TextLayout { linebreak: bevy::text::LineBreak::WordOrCharacter }},
        )
    } else {
        let len = message.len();
        Box::new(agentelier_markdown::plain_embedded_scene(
            message,
            font,
            &|remaining| {
                let offset = len - remaining.len();
                let &(byte, index, image) = inline.iter().find(|(byte, _, _)| *byte >= offset)?;
                let start = byte - offset;
                let marker = UserScreenshot::sticker_label(index);
                assert!(
                    remaining[start..].starts_with(&marker),
                    "Invalid sticker offset for {}",
                    image.id
                );
                let image = image.clone();
                let ratio = image.width as f32 / image.height as f32;
                Some((
                    start..start + marker.len(),
                    Box::new(bsn! {
                        Name("ChatUserInlineSticker") template(move |_|Ok(agentelier_ui_chat_session::ScreenshotThumbnail(image.clone())))
                        Node{width:percent(100.0*ratio.min(1.0)),height:percent(100.0/ratio.max(1.0))}
                    }),
                ))
            },
        ))
    };
    bsn! {
        template(|_| Ok(crate::body::PlainBubble))
        Node { display, max_width: percent(100), min_height: px(agentelier_markdown::COPY_SPACE),
            align_items: AlignItems::Center,
            padding: UiRect { right: px(agentelier_markdown::COPY_SPACE), ..UiRect::axes(px(16), px(11)) },
            border_radius: BorderRadius { top_left: px(23), top_right: px(7), bottom_right: px(21), bottom_left: px(17) } }
        BackgroundColor(USER_BUBBLE)
        @surface(Wash::Mist)
        Children [
            @{note}--
            @agentelier_markdown::plain_copy_button(address)
        ]
    }
}

fn notice_address(session: SessionId, turn: TurnId) -> String {
    format!("session/{session}/turn/{turn}/notice")
}

fn assistant_notice(
    message: &str,
    avatar: Handle<Image>,
    top_margin: Val,
    address: String,
) -> impl Scene + use<> {
    let bubble = notice_text(message, address.clone(), percent(100));
    bsn! {
        @message_row(Speaker::Assistant, top_margin)
        Children [
            @assistant::avatar(avatar, MESSAGE_AVATAR_SIZE) @assistant_avatar_address(address)--
            @bubble
        ]
    }
}

fn notice_bubble(message: &str, address: String) -> impl Scene + use<> {
    bsn! {
        Node { width: percent(85), align_self: AlignSelf::Start }
        Children [ @notice_text(message, address, percent(100)) ]
    }
}

fn notice_text(message: &str, address: String, max_width: Val) -> impl Scene + use<> {
    let message = message.to_owned();
    bsn! {
        template(|_| Ok(crate::body::PlainBubble))
        Node { max_width, min_height: px(agentelier_markdown::COPY_SPACE), align_items: AlignItems::Center,
            padding: UiRect { right: px(agentelier_markdown::COPY_SPACE), ..UiRect::axes(px(12), px(8)) },
            border_radius: BorderRadius::all(px(8)) }
        BackgroundColor(theme::DIALOG) @surface(Wash::Glaze)
        Children [
            Text({message.clone()}) WidgetryText @agentelier_markdown::selectable()
            Node { width: percent(100), min_width: px(0) }
            TextLayout { linebreak: bevy::text::LineBreak::WordOrCharacter }--
            @agentelier_markdown::plain_copy_button(address)
        ]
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

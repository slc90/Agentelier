use agentelier_ui_chat_images::Animation;
mod presentation;

use crate::{
    artifact_audio::{AudioCard, AudioSource, PLAY, TIMELINE, WAVEFORM, Waveform},
    artifact_export::{DIALOG_NAME, copy_media, open_dialog},
    artifact_image::ImageLoad,
    artifact_playback::Playback,
    artifacts::{MediaBlock, Part},
    attachments::AttachmentLoad,
    body::ReplyBody,
};
use agentelier_bridge_connection::ArtifactMedia;
use agentelier_markdown::ImageReference;
use agentelier_ui_chat_activity::MotionTarget;
use agentelier_ui_runtime::brp::{
    BrpEntity, BrpError, Request, register_method, track_file_picker, track_named_entities,
};
use agentelier_ui_sprite_animation::{AnimationNodes, animation_visible};
use bevy::{
    prelude::*,
    ui::{CalculatedClip, ComputedUiRenderTargetInfo, UiGlobalTransform},
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub(crate) fn install(app: &mut App) {
    presentation::install(app);
    app.add_systems(Update, register_link_preview);
    app.add_systems(Update, register_question_cords);
    track_named_entities(
        app,
        "chat",
        &[
            ("ChatTranscript", "transcript"),
            ("ChatWritingBadge", "transcript.writing"),
        ],
    );
    register_method(
        app,
        "chat_transcript",
        "Read ordered messages, document metadata, notices, preparation state, reply sources and numbered web citations. Use chat_tool_motion for tool activity.",
        transcript,
    );
    register_method(
        app,
        "chat_reply_selection",
        "Read the selected text in the focused chat text block.",
        reply_selection,
    );
    register_method(
        app,
        "chat_reply_images",
        "Read the image references and their loading state in displayed assistant replies.",
        reply_images,
    );
    install_reply_motion(app);
    register_method(
        app,
        "chat_artifact_images",
        "Read the visible reply artifact images and their loading state.",
        artifact_images,
    );
    register_method(
        app,
        "chat_artifact_audio",
        "Read audio sources, duration, waveform and playback in the draft and transcript.",
        artifact_audio,
    );
    track_named_entities(
        app,
        "chat.artifact.save",
        &[
            ("ChatArtifactSaveMenu", "menu"),
            ("ChatEditArtifact", "edit"),
            ("ChatCopyArtifact", "copy"),
            ("ChatSaveArtifact", "save.as"),
        ],
    );
    register_method(
        app,
        "chat_artifact_copy",
        "Start copying a chat image or audio card to the system clipboard.",
        copy_artifact,
    );
    track_file_picker(app, "chat.artifact.save.picker", DIALOG_NAME);
    register_method(
        app,
        "chat_artifact_save_as",
        "Open the save-file dialog for the selected chat media block entity.",
        save_artifact,
    );
}

fn register_link_preview(
    previews: Query<
        (Entity, &Node, Has<BrpEntity>),
        (With<agentelier_markdown::LinkPreview>, Changed<Node>),
    >,
    mut commands: Commands,
) {
    for (entity, node, registered) in &previews {
        match (node.display != Display::None, registered) {
            (true, false) => {
                commands
                    .entity(entity)
                    .insert(BrpEntity::new("chat", "link.preview"));
            }
            (false, true) => {
                commands.entity(entity).remove::<BrpEntity>();
            }
            _ => {}
        }
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct MediaParams {
    entity: u64,
}

fn media_source(world: &World, bits: u64) -> Option<Entity> {
    let entity = Entity::try_from_bits(bits)?;
    if world.get::<AudioCard>(entity).is_some() {
        return Some(
            world
                .get::<ChildOf>(entity)
                .unwrap_or_else(|| panic!("Missing audio card parent"))
                .parent(),
        );
    }
    Some(entity)
}

fn copy_artifact(In(params): Request<MediaParams>, world: &mut World) -> Result<bool, BrpError> {
    Ok(media_source(world, params?.entity).is_some_and(|entity| copy_media(world, entity)))
}

fn save_artifact(In(params): Request<MediaParams>, world: &mut World) -> Result<bool, BrpError> {
    Ok(media_source(world, params?.entity).is_some_and(|entity| open_dialog(world, entity)))
}

#[derive(Serialize, JsonSchema)]
struct ArtifactAudio {
    entity: u64,
    play_button: u64,
    waveform: u64,
    artifact: Option<String>,
    attachment: Option<String>,
    filename: Option<String>,
    duration_seconds: f64,
    state: &'static str,
    peak_count: usize,
    playback: &'static str,
    position_seconds: f64,
}

fn artifact_audio(
    In(params): Request,
    cards: Query<(Entity, &Children, &AudioCard)>,
    children: Query<&Children>,
) -> Result<Vec<ArtifactAudio>, BrpError> {
    params?;
    Ok(cards
        .iter()
        .map(|(entity, parts, card)| {
            let (artifact, attachment, filename) = match &card.source {
                AudioSource::Artifact(record) => {
                    (Some(record.id.to_string()), None, record.name.clone())
                }
                AudioSource::Attachment(audio) => (
                    None,
                    Some(audio.id.to_string()),
                    Some(audio.filename.clone()),
                ),
            };
            let timeline = children
                .get(parts[TIMELINE])
                .unwrap_or_else(|error| panic!("Missing audio timeline: {error}"));
            let waveform = timeline[WAVEFORM];
            let (state, peak_count) = match &card.waveform {
                Waveform::Pending | Waveform::Loading(_) => ("loading", 0),
                Waveform::Ready(peaks) => ("ready", peaks.len()),
                Waveform::Failed => ("failed", 0),
            };
            ArtifactAudio {
                entity: entity.to_bits(),
                play_button: parts[PLAY].to_bits(),
                waveform: waveform.to_bits(),
                artifact,
                attachment,
                filename,
                duration_seconds: card.duration.as_secs_f64(),
                peak_count,
                state,
                playback: match card.playback {
                    Playback::Idle => "idle",
                    Playback::Opening => "opening",
                    Playback::Playing(_) => "playing",
                    Playback::Paused(_) => "paused",
                    Playback::Finished => "finished",
                    Playback::Failed(_) => "failed",
                },
                position_seconds: card.playback.position(card.duration).as_secs_f64(),
            }
        })
        .collect())
}

#[derive(Serialize, JsonSchema)]
struct ArtifactImage {
    entity: u64,
    artifact: String,
    state: &'static str,
    animation: Option<ArtifactAnimation>,
}

#[derive(Serialize, JsonSchema)]
struct ArtifactAnimation {
    frame: usize,
    finished: bool,
    delays_seconds: Vec<f64>,
    plays: Option<u32>,
}

fn artifact_images(
    In(params): Request,
    images: Query<(Entity, &MediaBlock, &ImageLoad, &Children)>,
    animations: Query<&Animation>,
) -> Result<Vec<ArtifactImage>, BrpError> {
    params?;
    Ok(images
        .iter()
        .map(|(entity, block, state, children)| ArtifactImage {
            entity: entity.to_bits(),
            artifact: block
                .0
                .as_ref()
                .unwrap_or_else(|| panic!("An image load has no artifact record"))
                .id
                .to_string(),
            state: match state {
                ImageLoad::Loading(_) => "loading",
                ImageLoad::Ready => "ready",
                ImageLoad::Failed => "failed",
            },
            animation: children
                .iter()
                .find_map(|child| animations.get(child).ok())
                .map(|animation| {
                    let (frame, finished, delays_seconds, plays) = animation.timing();
                    ArtifactAnimation {
                        frame,
                        finished,
                        delays_seconds,
                        plays,
                    }
                }),
        })
        .collect())
}

fn reply_selection(In(params): Request, world: &mut World) -> Result<Option<String>, BrpError> {
    params?;
    Ok(agentelier_markdown::selected_text(world))
}

#[derive(Serialize, JsonSchema)]
struct ReplyImage {
    entity: u64,
    target: String,
    description: String,
    state: &'static str,
}

fn reply_images(
    In(params): Request,
    images: Query<(Entity, &ImageReference, Option<&AttachmentLoad>)>,
) -> Result<Vec<ReplyImage>, BrpError> {
    params?;
    Ok(images
        .iter()
        .map(|(entity, reference, load)| ReplyImage {
            entity: entity.to_bits(),
            target: reference.target.clone(),
            description: reference.description.clone(),
            state: match load {
                Some(AttachmentLoad::Ready) => "ready",
                Some(AttachmentLoad::Missing) => "missing",
                _ => "loading",
            },
        })
        .collect())
}

#[derive(Serialize, JsonSchema)]
struct TranscriptRow {
    entity: u64,
    kind: &'static str,
    user: Option<String>,
    documents: Vec<DocumentView>,
    preparing: bool,
    phase: Option<&'static str>,
    sources: Vec<SourceView>,
    citations: Vec<crate::citations::Source>,
    text: String,
    formatted: bool,
    parts: Vec<ReplyPart>,
}

#[derive(Serialize, JsonSchema)]
struct ReplyPart {
    kind: &'static str,
    text: String,
    artifact: Option<String>,
}

#[derive(Clone, Serialize, JsonSchema)]
struct DocumentView {
    id: String,
    filename: String,
    bytes: usize,
}

#[derive(Component)]
pub(super) struct Documents(Vec<DocumentView>);

impl Documents {
    pub(super) fn new(files: &[agentelier_bridge_connection::UserDocument]) -> Self {
        Self(
            files
                .iter()
                .map(|file| DocumentView {
                    id: file.id.to_string(),
                    filename: file.filename.clone(),
                    bytes: file.size(),
                })
                .collect(),
        )
    }
}

#[derive(Serialize, JsonSchema)]
struct SourceView {
    response: String,
    output_index: Option<usize>,
}

fn transcript(
    In(params): Request,
    roots: Query<&Children, With<Transcript>>,
    rows: Query<(&EntryKey, Option<&Children>, Option<&ReplyLine>)>,
    documents: Query<&Documents>,
    descendants: Query<&Children>,
    text: Query<(
        Option<&ReplyBody>,
        Option<&Text>,
        Option<&agentelier_markdown::PlainSource>,
    )>,
) -> Result<Vec<TranscriptRow>, BrpError> {
    params?;
    let Ok(children) = roots.single() else {
        return Ok(Vec::new());
    };
    Ok(children
        .iter()
        .filter_map(|entity| {
            let (key, children, reply) = rows
                .get(entity)
                .unwrap_or_else(|error| panic!("Missing transcript row: {error}"));
            let (kind, user) = match key {
                EntryKey::User(_, user) => ("user", Some(user.to_string())),
                EntryKey::Preparing(..) | EntryKey::Assistant(..) => ("assistant", None),
                EntryKey::Compaction(..) => ("compaction", None),
                EntryKey::Notice(..) => ("notice", None),
                EntryKey::Tool(..) | EntryKey::Question(..) => return None,
            };
            let body_entity = children
                .and_then(|children| children.get(key.body_index()))
                .unwrap_or_else(|| panic!("Transcript row {entity} has no body"));
            let (body, text, plain) = text
                .get(key.source(*body_entity, &descendants))
                .unwrap_or_else(|error| panic!("Missing transcript body: {error}"));
            let raw = body
                .map(|body| &body.raw)
                .or_else(|| plain.map(|source| &source.0))
                .or_else(|| text.map(|text| &text.0))
                .unwrap_or_else(|| panic!("Missing transcript source"));
            Some(TranscriptRow {
                entity: entity.to_bits(),
                kind,
                user,
                documents: documents
                    .get(entity)
                    .map(|files| files.0.clone())
                    .unwrap_or_default(),
                preparing: matches!(key, EntryKey::Preparing(..)),
                phase: reply
                    .and_then(|line| line.phase)
                    .map(|phase| phase.as_str()),
                sources: reply
                    .into_iter()
                    .flat_map(|line| &line.sources)
                    .map(|source| SourceView {
                        response: source.response.to_string(),
                        output_index: source.output_index,
                    })
                    .collect(),
                citations: reply.map_or_else(Vec::new, |line| line.citations.clone()),
                text: raw.clone(),
                formatted: body.is_some_and(|body| body.formatted),
                parts: body
                    .into_iter()
                    .flat_map(|body| &body.parts)
                    .map(|part| match part {
                        Part::Markdown(range) => ReplyPart {
                            kind: "markdown",
                            text: raw[range.clone()].to_owned(),
                            artifact: None,
                        },
                        Part::Media { range, artifact } => ReplyPart {
                            kind: match artifact.as_ref().map(|artifact| artifact.media) {
                                Some(ArtifactMedia::Image { .. }) => "image",
                                Some(ArtifactMedia::Audio { .. }) => "audio",
                                None => "unavailable",
                            },
                            text: raw[range.clone()].to_owned(),
                            artifact: artifact.as_ref().map(|artifact| artifact.id.to_string()),
                        },
                        Part::Slider { range, reference } => ReplyPart {
                            kind: "slider",
                            text: raw[range.clone()].to_owned(),
                            artifact: Some(reference.artifact.to_string()),
                        },
                        Part::Interactive { range, reference } => ReplyPart {
                            kind: "interactive",
                            text: raw[range.clone()].to_owned(),
                            artifact: Some(reference.artifact.to_string()),
                        },
                    })
                    .collect(),
            })
        })
        .collect())
}

#[derive(Serialize, JsonSchema)]
struct ReplyMotionView {
    entity: u64,
    action: &'static str,
    frame: Option<usize>,
}

fn install_reply_motion(app: &mut App) {
    register_method(
        app,
        "chat_reply_motion",
        "Read the current assistant reply animation and its atlas frame.",
        reply_motion,
    );
    register_method(
        app,
        "chat_tool_motion",
        "Read the visible session's shared tool animation and atlas frame.",
        tool_motion,
    );
    register_method(
        app,
        "chat_compaction_motion",
        "Read visible context-compaction animations with session, turn and request IDs.",
        compaction_motion,
    );
}

type MotionQuery<'world, 'state> = Query<
    'world,
    'state,
    (
        Entity,
        &'static crate::assistant::ReplyMotion,
        &'static agentelier_ui_sprite_animation::SpriteAnimation,
        &'static Node,
    ),
>;

fn reply_motion(
    In(params): Request,
    replies: MotionQuery,
) -> Result<Option<ReplyMotionView>, BrpError> {
    params?;
    Ok(replies.iter().find_map(|(entity, reply, animation, node)| {
        if node.display == Display::None
            || !matches!(
                reply.target,
                MotionTarget::Preparing | MotionTarget::Reply(_)
            )
        {
            return None;
        }
        Some(ReplyMotionView {
            entity: entity.to_bits(),
            action: reply.action()?,
            frame: animation.frame(),
        })
    }))
}

#[derive(Serialize, JsonSchema)]
struct ToolMotionView {
    entity: u64,
    session: String,
    action: &'static str,
    frame: Option<usize>,
}

fn tool_motion(
    In(params): Request,
    motions: MotionQuery,
    nodes: AnimationNodes,
    bounds: Query<(
        &ComputedNode,
        &UiGlobalTransform,
        &ComputedUiRenderTargetInfo,
        Option<&CalculatedClip>,
    )>,
) -> Result<Option<ToolMotionView>, BrpError> {
    params?;
    Ok(motions.iter().find_map(|(entity, motion, animation, _)| {
        let MotionTarget::Tool(session) = motion.target else {
            return None;
        };
        let (computed, transform, target_info, clip) = bounds
            .get(entity)
            .unwrap_or_else(|reason| panic!("Missing tool animation bounds: {reason}"));
        if !animation_visible(entity, &nodes)
            || !agentelier_ui_runtime::viewport::intersects_view(
                transform,
                computed.size(),
                target_info.physical_size(),
                clip,
            )
        {
            return None;
        }
        Some(ToolMotionView {
            entity: entity.to_bits(),
            session: session.to_string(),
            action: motion.action()?,
            frame: animation.frame(),
        })
    }))
}

#[derive(Serialize, JsonSchema)]
struct CompactionMotionView {
    entity: u64,
    session: String,
    turn: String,
    compaction: String,
    action: &'static str,
    frame: Option<usize>,
    scatter_frame: Option<usize>,
}

fn compaction_motion(
    In(params): Request,
    motions: MotionQuery,
    children: Query<&Children>,
    scatter: Query<
        &agentelier_ui_sprite_animation::SpriteAnimation,
        With<crate::assistant::MotionEffect>,
    >,
) -> Result<Vec<CompactionMotionView>, BrpError> {
    params?;
    Ok(motions
        .iter()
        .filter_map(|(entity, motion, animation, node)| {
            let MotionTarget::Compaction(target) = motion.target else {
                return None;
            };
            if node.display == Display::None {
                return None;
            }
            Some(CompactionMotionView {
                entity: entity.to_bits(),
                session: target.session.to_string(),
                turn: target.turn.to_string(),
                compaction: target.id.to_string(),
                action: motion.action()?,
                frame: animation.frame(),
                scatter_frame: children
                    .get(entity)
                    .ok()
                    .and_then(|children| children.first())
                    .and_then(|layer| scatter.get(*layer).ok())
                    .and_then(agentelier_ui_sprite_animation::SpriteAnimation::frame),
            })
        })
        .collect())
}
use crate::{
    projection::{EntryKey, ReplyLine},
    transcript::Transcript,
};

fn register_question_cords(
    cords: Query<Entity, Added<agentelier_ui_question_card::PullCord>>,
    parents: Query<&ChildOf>,
    cards: Query<&EntryKey>,
    mut commands: Commands,
) {
    for entity in &cords {
        for ancestor in parents.iter_ancestors(entity) {
            let Ok(EntryKey::Question(session, id)) = cards.get(ancestor) else {
                continue;
            };
            let key = format!("session/{session}/answer/{id}/cord");
            commands
                .entity(entity)
                .insert(agentelier_ui_runtime::brp::BrpEntity::new("chat", key));
            break;
        }
    }
}

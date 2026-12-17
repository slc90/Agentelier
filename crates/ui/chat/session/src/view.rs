use agentelier_bridge_connection::{
    DocumentId, FileReference, MessageId, SessionId, TurnId, UserAudio, UserDocument,
    UserScreenshot,
};
use bevy::prelude::*;
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, OnceLock},
};

#[derive(Component)]
pub struct Composer;

#[derive(Component, FromTemplate)]
pub struct TranscriptBackdrop;

#[derive(Resource, Clone, Copy)]
pub struct DraftView {
    pub editor: fn(&mut World) -> Option<Entity>,
    pub picking: fn(&World) -> bool,
    pub save: fn(&mut World, Entity) -> SavedDraft,
    pub restore: fn(&mut World, Entity, SavedDraft),
}

#[derive(Default)]
pub struct ChatDraft {
    pub text: String,
    pub files: Vec<FileReference>,
    pub attachments: DraftAttachments,
}

#[derive(Clone, Default, Resource)]
pub struct DraftAttachments {
    pub items: Vec<DraftAttachment>,
}

pub const STICKER_SPACE: char = '　';
impl DraftAttachment {
    pub fn inline(&self) -> Option<(&UserScreenshot, usize)> {
        if let Self::Screenshot(image) = self
            && let Some(agentelier_bridge_connection::StickerPlacement::Inline { byte }) =
                image.sticker
        {
            Some((image, byte))
        } else {
            None
        }
    }
}
impl DraftAttachments {
    pub fn replace_inline(&mut self, range: std::ops::Range<usize>, inserted: usize) {
        self.items.retain_mut(|item| {
            if let DraftAttachment::Screenshot(image) = item
                && let Some(agentelier_bridge_connection::StickerPlacement::Inline { byte }) =
                    &mut image.sticker
            {
                if range.contains(byte) {
                    return false;
                }
                if *byte >= range.end {
                    *byte = *byte - range.len() + inserted;
                }
            }
            true
        });
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn files(&self) -> impl Iterator<Item = &DraftFile> {
        self.items.iter().filter_map(DraftAttachment::file)
    }

    pub fn has_images(&self) -> bool {
        self.items.iter().any(|item| {
            item.file()
                .is_none_or(|file| matches!(file.kind, DraftFileKind::Image))
        })
    }

    pub fn has_audio(&self) -> bool {
        self.files()
            .any(|file| matches!(file.kind, DraftFileKind::Audio))
    }

    pub(super) fn into_snapshots(self) -> Result<Snapshots, String> {
        let mut snapshots = Snapshots::default();
        for item in self.items {
            match item {
                DraftAttachment::Screenshot(image) => snapshots.screenshots.push(image),
                DraftAttachment::File(file) => match file.snapshot()? {
                    FileSnapshot::Document(document) => snapshots.documents.push(document),
                    FileSnapshot::Image(image) => snapshots.screenshots.push(image),
                    FileSnapshot::Audio(audio) => snapshots.audios.push(audio),
                },
            }
        }
        let audio_bytes: usize = snapshots
            .audios
            .iter()
            .map(|audio| audio.audio_url.len())
            .sum();
        if audio_bytes > agentelier_bridge_connection::file_input::MAX_AUDIO_URL_BYTES {
            return Err("草稿音频转换后的数据合计超过 32 MiB，请分次发送或改为仅路径。".to_owned());
        }
        Ok(snapshots)
    }
}

#[derive(Default)]
pub(super) struct Snapshots {
    pub screenshots: Vec<UserScreenshot>,
    pub documents: Vec<UserDocument>,
    pub audios: Vec<UserAudio>,
}

#[derive(Clone)]
pub enum DraftAttachment {
    Screenshot(UserScreenshot),
    File(DraftFile),
}

impl DraftAttachment {
    pub fn id(&self) -> DocumentId {
        match self {
            Self::Screenshot(image) => image.id,
            Self::File(file) => file.id,
        }
    }

    pub fn file(&self) -> Option<&DraftFile> {
        match self {
            Self::Screenshot(_) => None,
            Self::File(file) => Some(file),
        }
    }
}

#[derive(Clone, Copy)]
pub enum DraftFileKind {
    Document(&'static str),
    Image,
    Audio,
}

impl DraftFileKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Document(_) => "document",
            Self::Image => "image",
            Self::Audio => "audio",
        }
    }
}

#[derive(Clone)]
pub enum FileSnapshot {
    Document(UserDocument),
    Image(UserScreenshot),
    Audio(UserAudio),
}

#[derive(Clone)]
pub struct DraftFile {
    pub id: DocumentId,
    pub path: String,
    pub filename: String,
    pub bytes: usize,
    pub kind: DraftFileKind,
    pub data: Arc<OnceLock<Result<FileSnapshot, String>>>,
}

impl DraftFile {
    pub fn loading_notice(&self) -> String {
        format!("正在读取「{}」，请稍后发送。", self.filename)
    }

    fn snapshot(&self) -> Result<FileSnapshot, String> {
        self.data
            .get()
            .ok_or_else(|| self.loading_notice())?
            .clone()
    }
}

pub fn document_size(bytes: usize) -> String {
    const KB: usize = 1_000;
    const MB: usize = KB * KB;
    if bytes >= MB {
        format!("{:.1} MB", bytes as f64 / MB as f64)
    } else if bytes >= KB {
        format!("{:.1} KB", bytes as f64 / KB as f64)
    } else {
        format!("{bytes} B")
    }
}

#[derive(Component)]
pub struct AudioPreview {
    pub audio: UserAudio,
    pub address: String,
}

pub fn audio_preview(audio: UserAudio, address: String) -> impl Scene {
    bsn! {
        Name("ChatAudioPreview")
        template(move |_| Ok(AudioPreview { audio: audio.clone(), address: address.clone() }))
        Node { width: percent(100), min_width: px(0), min_height: px(34) }
    }
}

#[derive(Component, Clone)]
pub struct ScreenshotThumbnail(pub UserScreenshot);

pub fn screenshot_thumbnail(image: UserScreenshot) -> impl Scene {
    const MAX_HEIGHT: f32 = 92.0;
    image_thumbnail(image, MAX_HEIGHT)
}

pub fn image_thumbnail(image: UserScreenshot, max_height: f32) -> impl Scene {
    const MAX_WIDTH: f32 = 178.0;
    let ratio = image.width as f32 / image.height as f32;
    let width = (max_height * ratio).min(MAX_WIDTH);
    bsn! {
        Name("ChatScreenshotThumbnail")
        template(move |_| Ok(ScreenshotThumbnail(image.clone())))
        Node { width: px(width), height: {px(width / ratio)}, flex_shrink: 0.0,
            border_radius: BorderRadius::all(px(6)), overflow: Overflow::clip() }
        BackgroundColor(Color::srgb_u8(0xED, 0xF1, 0xF6))
    }
}

#[derive(Default)]
pub struct DraftSnapshot {
    pub draft: ChatDraft,
    pub anchor: usize,
    pub caret: usize,
    pub viewport_offset: Vec2,
}

#[derive(Default)]
pub struct SavedDraft {
    pub current: DraftSnapshot,
    pub undo: VecDeque<DraftSnapshot>,
}

#[derive(Resource, Clone, Copy)]
pub struct ReadingView {
    pub capture: fn(&mut World) -> ReadingPosition,
    pub restore: fn(&mut World, ReadingPosition),
}

#[derive(Clone, Copy, Default)]
pub enum ReadingPosition {
    #[default]
    Bottom,
    WorkLog(TurnId),
    Message {
        message: MessageId,
        output_index: Option<usize>,
        within: f32,
        offset: f32,
    },
}

#[derive(Default, Resource)]
pub(crate) struct SessionViews(HashMap<SessionId, SessionView>);

#[derive(Default)]
pub(crate) struct SessionView {
    pub(crate) draft: SavedDraft,
    pub(crate) position: ReadingPosition,
}

impl SessionViews {
    pub(crate) fn save(world: &mut World, id: SessionId, field: Entity) {
        let draft = *world.resource::<DraftView>();
        let reading = *world.resource::<ReadingView>();
        let view = SessionView {
            draft: (draft.save)(world, field),
            position: (reading.capture)(world),
        };
        world.resource_mut::<Self>().0.insert(id, view);
    }

    pub(crate) fn take(&mut self, id: SessionId) -> SessionView {
        self.0.remove(&id).unwrap_or_default()
    }
}

pub(crate) fn restore(world: &mut World, field: Entity, view: SessionView) {
    let draft = *world.resource::<DraftView>();
    let reading = *world.resource::<ReadingView>();
    (draft.restore)(world, field, view.draft);
    (reading.restore)(world, view.position);
}

pub fn address_scene(_address: String) -> impl Scene {
    #[cfg(feature = "brp")]
    return bsn! { template(move |_| Ok(agentelier_ui_runtime::brp::BrpEntity::new("chat", _address.clone()))) };
    #[cfg(not(feature = "brp"))]
    bsn! {}
}

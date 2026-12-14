use agentelier_bridge_connection::{
    DocumentId, FileReference, MessageId, SessionId, UserDocument, UserScreenshot,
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
    pub screenshots: Vec<UserScreenshot>,
    pub documents: Vec<DraftDocument>,
}

impl DraftAttachments {
    pub fn is_empty(&self) -> bool {
        self.screenshots.is_empty() && self.documents.is_empty()
    }
}

#[derive(Clone)]
pub struct DraftDocument {
    pub id: DocumentId,
    pub path: String,
    pub filename: String,
    pub bytes: usize,
    pub data: Arc<OnceLock<Result<Arc<str>, String>>>,
}

impl DraftDocument {
    pub fn loading_notice(&self) -> String {
        format!("正在读取「{}」，请稍后发送。", self.filename)
    }

    pub fn snapshot(&self) -> Result<UserDocument, String> {
        let data = self.data.get().ok_or_else(|| self.loading_notice())?;
        Ok(UserDocument {
            id: self.id,
            filename: self.filename.clone(),
            data_url: data.clone()?,
        })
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

#[derive(Component, Clone)]
pub struct ScreenshotThumbnail(pub UserScreenshot);

pub fn screenshot_thumbnail(image: UserScreenshot) -> impl Scene {
    const MAX_HEIGHT: f32 = 92.0;
    const MAX_WIDTH: f32 = 178.0;
    let ratio = image.width as f32 / image.height as f32;
    let width = (MAX_HEIGHT * ratio).min(MAX_WIDTH);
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

use agentelier_bridge_connection::{FileReference, MessageId, SessionId};
use bevy::prelude::*;
use std::collections::{HashMap, VecDeque};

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

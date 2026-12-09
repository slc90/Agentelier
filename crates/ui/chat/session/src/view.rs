use agentelier_bridge_connection::{FileReference, SessionId};
use bevy::prelude::*;
use std::collections::HashMap;

#[derive(Resource, Clone, Copy)]
pub struct DraftView {
    pub editor: fn(&mut World) -> Option<Entity>,
    pub picking: fn(&World) -> bool,
    pub capture: fn(&World, Entity) -> ChatDraft,
    pub restore: fn(&mut World, Entity, ChatDraft),
}

#[derive(Default)]
pub struct ChatDraft {
    pub text: String,
    pub files: Vec<FileReference>,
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
    Offset(f32),
}

#[derive(Default, Resource)]
pub(crate) struct SessionViews(HashMap<SessionId, SessionView>);

#[derive(Default)]
pub(crate) struct SessionView {
    pub(crate) draft: ChatDraft,
    pub(crate) position: ReadingPosition,
}

impl SessionViews {
    pub(crate) fn save(world: &mut World, id: SessionId, field: Entity) {
        let draft = *world.resource::<DraftView>();
        let reading = *world.resource::<ReadingView>();
        let view = SessionView {
            draft: (draft.capture)(world, field),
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

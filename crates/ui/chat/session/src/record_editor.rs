use agentelier_bridge_connection::{ProjectId, SessionId};
use bevy::prelude::*;

#[derive(Component, Clone, Copy, Default)]
pub struct RecordEditor;

pub fn editor_open(world: &mut World) -> bool {
    world
        .query_filtered::<Entity, With<RecordEditor>>()
        .iter(world)
        .next()
        .is_some()
}

#[derive(Message, Clone, Copy)]
pub enum NameRequest {
    CreateProject,
    RenameProject(ProjectId),
    RenameSession(SessionId),
}

#[derive(Clone, Copy)]
pub enum RecordTarget {
    Project(ProjectId),
    Session(SessionId),
}

#[derive(Message)]
pub struct DeleteRequest(pub RecordTarget);

#[derive(Message)]
pub struct ProjectRemoved(pub ProjectId);

#[derive(Message)]
pub struct ProjectDirectoryRequest(pub ProjectId);

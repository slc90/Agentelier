use crate::{Chat, Records, composer_entity, history, replies::Requests, show_draft};
use agentelier_bridge_connection::SessionId;
use bevy::prelude::*;

pub(super) fn check(world: &World, id: SessionId) -> Result<(), String> {
    if world.resource::<Requests>().contains(id) {
        return Err("请先停止该会话的回复，再删除。".into());
    }
    if !world
        .resource::<history::History>()
        .entries
        .iter()
        .any(|entry| entry.id == id)
    {
        return Err("找不到要删除的会话。".into());
    }
    Ok(())
}

pub(super) fn delete(world: &mut World, id: SessionId) -> Result<(), String> {
    check(world, id)?;
    if let Err(reason) = world.resource::<Records>().sessions.delete(id)
        && reason.kind() != std::io::ErrorKind::NotFound
    {
        tracing::error!(session = %id, error = %reason, "删除会话失败");
        return Err(format!("无法删除会话：{reason}"));
    }
    if world
        .resource::<Chat>()
        .session()
        .is_some_and(|session| session.id == id)
    {
        let field = composer_entity(world)
            .unwrap_or_else(|| panic!("Missing composer while deleting active chat"));
        show_draft(world, field, None, None);
    }
    history::forget(world, id);
    world.resource_mut::<Requests>().unsaved.remove(&id);
    tracing::info!(session = %id, "已永久删除会话");
    Ok(())
}

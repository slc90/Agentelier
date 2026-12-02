use crate::{
    Chat, ChatState, Records, composer_entity, history, projects, replies::Requests, show_draft,
    titles::NamingRequests,
};
use agentelier_bridge_connection::{ProjectId, SessionId};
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
    remove_session(world, id)
}

fn remove_session(world: &mut World, id: SessionId) -> Result<(), String> {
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

fn project_members(world: &World, id: ProjectId) -> Result<Vec<SessionId>, String> {
    if projects::get(world, id).is_none() {
        return Err("找不到要删除的项目。".into());
    }
    let members: Vec<_> = world
        .resource::<Records>()
        .sessions
        .summaries()
        .map_err(|reason| format!("无法读取项目会话：{reason}"))?
        .into_iter()
        .filter(|entry| entry.project_id == Some(id))
        .map(|entry| entry.id)
        .collect();
    let replies = world.resource::<Requests>();
    let naming = world.resource::<NamingRequests>();
    for &member in &members {
        if replies.contains(member) {
            return Err("请先停止项目中正在进行的回复，再删除项目。".into());
        }
        if naming.operation(member).is_some() {
            return Err("请等待项目中的会话命名结束，再删除项目。".into());
        }
    }
    Ok(members)
}

pub(super) fn check_project(world: &World, id: ProjectId) -> Result<(), String> {
    project_members(world, id).map(drop)
}

pub(super) fn delete_project(world: &mut World, id: ProjectId) -> Result<(), String> {
    let members = project_members(world, id)?;
    for member in members {
        remove_session(world, member)?;
    }
    if let Err(reason) = world.resource::<Records>().projects.delete(id)
        && reason.kind() != std::io::ErrorKind::NotFound
    {
        tracing::error!(project = %id, error = %reason, "删除项目记录失败");
        return Err(format!("无法删除项目记录：{reason}"));
    }
    if matches!(&world.resource::<Chat>().state, ChatState::Preparing { project_id: Some(current), .. } if *current == id)
    {
        let field =
            composer_entity(world).unwrap_or_else(|| panic!("Missing project chat composer"));
        show_draft(world, field, None, None);
    }
    world
        .resource_mut::<projects::Projects>()
        .entries
        .retain(|project| project.id != id);
    world
        .resource_mut::<history::CollapsedGroups>()
        .forget_project(id);
    tracing::info!(project = %id, "已删除项目及其全部会话");
    Ok(())
}

use crate::{
    Chat, ChatState, History, NamingRequests, ProjectRemoved, Records,
    selection::{forget, reset},
};
use agentelier_bridge_connection::{ProjectId, SessionId};
use agentelier_ui_agent_host::AgentHost;
use agentelier_ui_chat_activity::ChatActivity;
use bevy::prelude::*;

pub fn check(world: &World, id: SessionId) -> Result<(), String> {
    if world.resource::<ChatActivity>().contains(id) {
        return Err("请先停止该会话的回复，再删除。".into());
    }
    if !world
        .resource::<History>()
        .entries()
        .iter()
        .any(|entry| entry.id == id)
    {
        return Err("找不到要删除的会话。".into());
    }
    world
        .resource::<AgentHost>()
        .check_session_delete(world.resource::<Records>().sessions(), id)
        .map_err(|error| error.to_string())
}

pub fn delete(world: &mut World, id: SessionId) -> Result<(), String> {
    check(world, id)?;
    remove_session(world, id)
}

fn remove_session(world: &mut World, id: SessionId) -> Result<(), String> {
    let store = world.resource::<Records>().sessions();
    let cleanup = match world.resource::<AgentHost>().delete_session(store, id) {
        Ok(()) => Ok(()),
        Err(reason) => {
            tracing::error!(session = %id, error = %reason, "删除会话存档失败");
            if !matches!(store.contains(id), Ok(false)) {
                return Err(format!("无法删除会话：{reason}"));
            }
            Err(format!("会话已移除，清理剩余存档失败：{reason}"))
        }
    };
    if world
        .resource::<Chat>()
        .session()
        .is_some_and(|session| session.id == id)
    {
        reset(world);
    }
    forget(world, id);
    if cleanup.is_ok() {
        tracing::info!(session = %id, "已永久删除会话");
    }
    cleanup
}

fn project_members(world: &World, id: ProjectId) -> Result<Vec<SessionId>, String> {
    if crate::projects::get(world, id).is_none() {
        return Err("找不到要删除的项目。".into());
    }
    let listing = world
        .resource::<Records>()
        .sessions()
        .summaries()
        .map_err(|reason| format!("无法读取项目会话：{reason}"))?;
    if !listing.errors.is_empty() {
        return Err(format!(
            "无法核对项目的全部会话：{}",
            listing.errors.join("\n")
        ));
    }
    let members: Vec<_> = listing
        .entries
        .into_iter()
        .filter(|entry| entry.project_id == Some(id))
        .map(|entry| entry.id)
        .collect();
    let replies = world.resource::<ChatActivity>();
    let naming = world.resource::<NamingRequests>();
    for &member in &members {
        if replies.contains(member) {
            return Err("请先停止项目中正在进行的回复，再删除项目。".into());
        }
        if naming.operation(member).is_some() {
            return Err("请等待项目中的会话命名结束，再删除项目。".into());
        }
        world
            .resource::<AgentHost>()
            .check_session_delete(world.resource::<Records>().sessions(), member)
            .map_err(|error| error.to_string())?;
    }
    Ok(members)
}

pub fn check_project(world: &World, id: ProjectId) -> Result<(), String> {
    project_members(world, id).map(drop)
}

pub fn delete_project(world: &mut World, id: ProjectId) -> Result<(), String> {
    let members = project_members(world, id)?;
    for member in members {
        remove_session(world, member)?;
    }
    if let Err(reason) = crate::projects::delete(world, id) {
        tracing::error!(project = %id, error = %reason, "删除项目记录失败");
        return Err(format!("无法删除项目记录：{reason}"));
    }
    if matches!(world.resource::<Chat>().state(), ChatState::Preparing { project_id: Some(current), .. } if *current == id)
    {
        reset(world);
    }
    world.write_message(ProjectRemoved(id));
    tracing::info!(project = %id, "已删除项目及其全部会话");
    Ok(())
}

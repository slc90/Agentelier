use super::{MountedReplyArtifact, mounted_reply_artifact, visible_version};
use crate::{AgentHost, AgentMessage};
use agentelier_bridge_connection::{
    ChatEvent, ConnectionEvent, PreparedReplyArtifactRevision, ReplyArtifactState,
    ReplyArtifactUpdate, ReplyArtifactVersion, WorldReply,
};
use bevy::{
    prelude::*,
    tasks::{IoTaskPool, Task, futures::check_ready},
    window::RequestRedraw,
};
use serde_json::{Value, json};
use std::sync::Arc;

struct MountedBaseline {
    entity: Entity,
    state: ReplyArtifactState,
}

struct Pending {
    target: ReplyArtifactVersion,
    baseline: Option<MountedBaseline>,
    prepared: Task<Result<PreparedReplyArtifactRevision, String>>,
    reply: WorldReply,
}

#[derive(Resource, Default)]
pub(crate) struct ReplyArtifactRevisions(Vec<Pending>);

#[cfg(feature = "brp")]
impl ReplyArtifactRevisions {
    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }
}

pub(super) fn start(
    world: &mut World,
    target: ReplyArtifactVersion,
    update: ReplyArtifactUpdate,
    reply: WorldReply,
) {
    let baseline =
        mounted_reply_artifact(world, target.session, target.artifact).and_then(|entity| {
            world
                .get::<MountedReplyArtifact>(entity)
                .filter(|mount| mount.version == target)
                .map(|mount| MountedBaseline {
                    entity,
                    state: mount.effective.clone(),
                })
        });
    let state = baseline.as_ref().map(|baseline| baseline.state.clone());
    let store = Arc::clone(world.resource::<AgentHost>().session_store());
    let prepared = IoTaskPool::get().spawn(async move {
        store
            .prepare_reply_artifact_revision(target, update, state)
            .map_err(|error| error.to_string())
    });
    world
        .resource_mut::<ReplyArtifactRevisions>()
        .0
        .push(Pending {
            target,
            baseline,
            prepared,
            reply,
        });
    world.write_message(RequestRedraw);
}

pub(crate) fn finish(world: &mut World) {
    let pending = std::mem::take(&mut world.resource_mut::<ReplyArtifactRevisions>().0);
    let closing = world.resource::<AgentHost>().is_closing();
    let mut remaining = Vec::new();
    for mut update in pending {
        if update.reply.is_closed() {
            continue;
        }
        if closing {
            drop(
                update
                    .reply
                    .send(Err("应用正在退出，未提交交互产物更新".to_owned())),
            );
        } else if let Some(result) = check_ready(&mut update.prepared) {
            let result = result.and_then(|prepared| {
                commit(world, update.target, update.baseline.as_ref(), prepared)
            });
            drop(update.reply.send(result));
        } else {
            remaining.push(update);
        }
    }
    if !remaining.is_empty() {
        world.resource_mut::<ReplyArtifactRevisions>().0 = remaining;
        world.write_message(RequestRedraw);
    }
}

fn commit(
    world: &mut World,
    target: ReplyArtifactVersion,
    baseline: Option<&MountedBaseline>,
    prepared: PreparedReplyArtifactRevision,
) -> Result<Value, String> {
    if let Some(visible) = visible_version(world, target.session, target.artifact)
        && visible != target.version
    {
        return Err(format!(
            "交互产物定义已变更，预期版本 {}，当前为 {visible}",
            target.version
        ));
    }
    match (
        baseline,
        mounted_reply_artifact(world, target.session, target.artifact),
    ) {
        (None, None) => {}
        (Some(baseline), Some(entity))
            if entity == baseline.entity
                && world
                    .get::<MountedReplyArtifact>(entity)
                    .is_some_and(|mount| mount.effective == baseline.state) => {}
        _ => return Err("准备更新期间现场状态或挂载实例发生变化，请读取当前状态后重试".to_owned()),
    }
    let revision = world
        .resource::<AgentHost>()
        .session_store()
        .commit_reply_artifact_revision(prepared)
        .map_err(|error| error.to_string())?;
    world.write_message(AgentMessage(ConnectionEvent::Chat(
        ChatEvent::SessionUpdated {
            session: Arc::new(revision.session),
        },
    )));
    Ok(json!({
        "session": target.session,
        "artifact_id": target.artifact.to_string(),
        "version": revision.version.version,
        "effective_values": revision.effective.values,
        "elapsed_ms": revision.effective.elapsed_ms,
        "camera_views": revision.effective.camera_views,
    }))
}

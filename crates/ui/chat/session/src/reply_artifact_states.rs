use crate::{Records, selection};
use agentelier_bridge_connection::{
    ReplyArtifactState, ReplyArtifactVersion, Session, SessionStore,
};
use bevy::{
    prelude::*,
    tasks::{IoTaskPool, Task, futures::check_ready},
    window::RequestRedraw,
};
use std::{collections::HashMap, io, sync::Arc};

pub struct ReplyArtifactStateWrite {
    pub mount: Entity,
    pub version: ReplyArtifactVersion,
    pub sequence: u64,
    pub state: ReplyArtifactState,
}

#[derive(Message)]
pub struct ReplyArtifactWriteResult {
    pub write: ReplyArtifactStateWrite,
    pub error: Option<String>,
}

type SavedBatch = Vec<(ReplyArtifactStateWrite, io::Result<Option<Session>>)>;

#[derive(Resource, Default)]
pub struct ReplyArtifactStateWrites {
    pending: HashMap<ReplyArtifactVersion, ReplyArtifactStateWrite>,
    active: Option<Task<SavedBatch>>,
}

impl ReplyArtifactStateWrites {
    pub fn schedule(&mut self, write: ReplyArtifactStateWrite) {
        self.pending.insert(write.version, write);
    }
}

pub(super) fn submit(
    mut writes: ResMut<ReplyArtifactStateWrites>,
    records: Res<Records>,
    mut commands: Commands,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    if let Some(active) = &mut writes.active {
        redraw.write(RequestRedraw);
        let Some(saved) = check_ready(active) else {
            return;
        };
        writes.active = None;
        commands.queue(move |world: &mut World| apply(world, saved));
    }
    if !writes.pending.is_empty() {
        let store = Arc::clone(records.sessions());
        let pending = std::mem::take(&mut writes.pending);
        writes.active =
            Some(IoTaskPool::get().spawn(async move { save(&store, pending.into_values()) }));
        redraw.write(RequestRedraw);
    }
}

fn save(
    store: &SessionStore,
    pending: impl IntoIterator<Item = ReplyArtifactStateWrite>,
) -> SavedBatch {
    pending
        .into_iter()
        .map(|write| {
            let result = store.save_reply_artifact_state(write.version, &write.state);
            (write, result)
        })
        .collect()
}

fn apply(world: &mut World, saved: SavedBatch) {
    for (write, result) in saved {
        let error = match result {
            Ok(Some(session)) => {
                selection::record_saved(world, session);
                None
            }
            Ok(None) => continue,
            Err(error) => {
                let version = write.version;
                tracing::error!(session = %version.session, artifact = %version.artifact,
                    version = version.version, %error, "无法保存交互产物状态");
                Some(error.to_string())
            }
        };
        world.write_message(ReplyArtifactWriteResult { write, error });
    }
}

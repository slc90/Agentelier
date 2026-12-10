use crate::{Records, selection};
use agentelier_bridge_connection::{
    ReplyArtifactState, ReplyArtifactVersion, Session, SessionId, SessionStore,
};
use agentelier_ui_agent_host::AppShutdownRequested;
use bevy::{
    prelude::*,
    tasks::{IoTaskPool, Task, block_on, futures::check_ready},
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
    closing: bool,
}

impl ReplyArtifactStateWrites {
    pub fn schedule(&mut self, write: ReplyArtifactStateWrite) {
        if !self.closing {
            self.pending.insert(write.version, write);
        }
    }

    #[cfg(feature = "brp")]
    pub(super) fn progress(&self) -> (usize, bool) {
        (self.pending.len(), self.active.is_some())
    }
}

pub(super) fn before_shutdown(
    mut requests: MessageReader<AppShutdownRequested>,
    mut commands: Commands,
) {
    let requested = requests.read().next().is_some();
    requests.clear();
    if requested {
        commands.queue(|world: &mut World| {
            world.resource_mut::<ReplyArtifactStateWrites>().closing = true;
            flush(world, None);
        });
    }
}

pub(super) fn flush(world: &mut World, session: Option<SessionId>) {
    let (active, pending) = {
        let mut writes = world.resource_mut::<ReplyArtifactStateWrites>();
        let pending = if let Some(id) = session {
            writes
                .pending
                .extract_if(|version, _| version.session == id)
                .collect()
        } else {
            std::mem::take(&mut writes.pending)
        };
        (writes.active.take(), pending)
    };
    if active.is_none() && pending.is_empty() {
        return;
    }
    tracing::debug!(
        ?session,
        pending = pending.len(),
        in_flight = active.is_some(),
        "会话离开前提交交互产物状态"
    );
    if let Some(active) = active {
        apply(world, block_on(active));
    }
    if !pending.is_empty() {
        let store = Arc::clone(world.resource::<Records>().sessions());
        apply(world, save(&store, pending.into_values()));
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

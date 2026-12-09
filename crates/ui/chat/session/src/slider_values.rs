use crate::{Records, selection};
use agentelier_bridge_connection::{Session, SessionId, SessionStore, SliderVersion};
use agentelier_ui_agent_host::AppShutdownRequested;
use bevy::{
    prelude::*,
    tasks::{IoTaskPool, Task, block_on, futures::check_ready},
    window::RequestRedraw,
};
use std::{collections::HashMap, sync::Arc};

#[derive(Resource, Default)]
pub struct SliderValueWrites {
    pending: HashMap<SliderVersion, f64>,
    active: Option<Task<Vec<Session>>>,
    closing: bool,
}

impl SliderValueWrites {
    pub fn schedule(&mut self, version: SliderVersion, value: f64) {
        if !self.closing {
            self.pending.insert(version, value);
        }
    }
}

pub(super) fn before_shutdown(
    mut requests: MessageReader<AppShutdownRequested>,
    mut commands: Commands,
) {
    let closing = requests.read().next().is_some();
    requests.clear();
    if closing {
        commands.queue(|world: &mut World| {
            world.resource_mut::<SliderValueWrites>().closing = true;
            flush(world, None);
        });
    }
}

pub(super) fn flush(world: &mut World, session: Option<SessionId>) {
    let store = Arc::clone(world.resource::<Records>().sessions());
    let (active, pending) = {
        let mut writes = world.resource_mut::<SliderValueWrites>();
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
    if let Some(active) = active {
        apply(world, block_on(active));
    }
    if !pending.is_empty() {
        apply(world, save(&store, pending));
    }
}

pub(super) fn submit(
    mut writes: ResMut<SliderValueWrites>,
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
        writes.active = Some(IoTaskPool::get().spawn(async move { save(&store, pending) }));
        redraw.write(RequestRedraw);
    }
}

fn save(
    store: &SessionStore,
    pending: impl IntoIterator<Item = (SliderVersion, f64)>,
) -> Vec<Session> {
    let mut snapshots = HashMap::new();
    for (version, value) in pending {
        match store.save_slider_value(version, value) {
            Ok(Some(session)) => {
                snapshots.insert(session.id, session);
            }
            Ok(None) => (),
            Err(error) => tracing::error!(session = %version.session, artifact = %version.artifact,
                version = version.version, %error, "无法保存滑块当前值"),
        }
    }
    snapshots.into_values().collect()
}

fn apply(world: &mut World, saved: Vec<Session>) {
    for session in saved {
        selection::record_saved(world, session);
    }
}

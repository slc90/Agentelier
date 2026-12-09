use crate::{Records, selection};
use agentelier_bridge_connection::{Session, SessionStore, SliderVersion};
use bevy::{
    prelude::*,
    tasks::{IoTaskPool, Task, futures::check_ready},
    window::RequestRedraw,
};
use std::{collections::HashMap, sync::Arc};

#[derive(Resource, Default)]
pub struct SliderValueWrites {
    pending: HashMap<SliderVersion, f64>,
    active: Option<Task<Vec<Session>>>,
}

impl SliderValueWrites {
    pub fn schedule(&mut self, version: SliderVersion, value: f64) {
        self.pending.insert(version, value);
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

use agentelier_bridge_connection::{ReplyArtifactState, ReplyArtifactValue, ReplyArtifactVersion};
use agentelier_ui_agent_host::AgentHost;
use agentelier_ui_chat_session::{
    Chat, ReplyArtifactStateWrite, ReplyArtifactStateWrites, ReplyArtifactWriteResult,
    SessionSystems,
};
use bevy::{prelude::*, window::RequestRedraw};

#[derive(Component)]
pub(super) struct MountedState {
    pub version: ReplyArtifactVersion,
    pub effective: ReplyArtifactState,
    saved: Option<ReplyArtifactState>,
    message: Entity,
    sequence: u64,
    saved_sequence: u64,
}

impl MountedState {
    pub(super) fn new(
        version: ReplyArtifactVersion,
        effective: ReplyArtifactState,
        saved: Option<ReplyArtifactState>,
        message: Entity,
    ) -> Self {
        Self {
            version,
            effective,
            saved,
            message,
            sequence: 0,
            saved_sequence: 0,
        }
    }
}

pub(super) fn install(app: &mut App) {
    app.add_systems(Update, completions.after(SessionSystems));
    #[cfg(feature = "brp")]
    agentelier_ui_runtime::brp::register_method(
        app,
        "chat_reply_saved_states",
        "Read effective and confirmed saved states of mounted reply artifacts.",
        states,
    );
}

pub(super) fn is_active(world: &World, owner: Entity) -> bool {
    let Some(mount) = world.get::<MountedState>(owner) else {
        return false;
    };
    let version = mount.version;
    !world.resource::<AgentHost>().is_closing()
        && world
            .resource::<Chat>()
            .session()
            .filter(|session| session.id == version.session)
            .and_then(|session| session.reply_artifact(version.artifact))
            .is_some_and(|artifact| artifact.version == version.version)
}

pub(super) fn native_change(
    world: &mut World,
    owner: Entity,
    name: String,
    value: ReplyArtifactValue,
) {
    let Some(mount) = world.get::<MountedState>(owner) else {
        return;
    };
    let mut state = mount.effective.clone();
    state.values.insert(name, value);
    accept(world, owner, state);
}

pub(super) fn accept(
    world: &mut World,
    owner: Entity,
    state: ReplyArtifactState,
) -> ReplyArtifactState {
    let mut mount = world
        .get_mut::<MountedState>(owner)
        .unwrap_or_else(|| panic!("Missing reply artifact state at {owner}"));
    if mount.effective == state {
        return state;
    }
    let previous = std::mem::replace(&mut mount.effective, state.clone());
    mount.sequence += 1;
    let write = ReplyArtifactStateWrite {
        mount: owner,
        version: mount.version,
        sequence: mount.sequence,
        state,
    };
    world
        .resource_mut::<ReplyArtifactStateWrites>()
        .schedule(write);
    world.write_message(RequestRedraw);
    previous
}

fn completions(
    mut results: MessageReader<ReplyArtifactWriteResult>,
    chat: Res<Chat>,
    mut mounts: Query<&mut MountedState>,
    mut labels: Query<(&mut Node, &mut Text)>,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    for result in results.read() {
        let write = &result.write;
        let Ok(mut mount) = mounts.get_mut(write.mount) else {
            continue;
        };
        if mount.version != write.version
            || chat
                .session()
                .is_none_or(|session| session.id != write.version.session)
        {
            continue;
        }
        if result.error.is_none() && write.sequence > mount.saved_sequence {
            mount.saved_sequence = write.sequence;
            mount.saved = Some(write.state.clone());
        }
        if write.sequence != mount.sequence {
            continue;
        }
        let (mut node, mut label) = labels
            .get_mut(mount.message)
            .unwrap_or_else(|error| panic!("Missing reply artifact save label: {error}"));
        if let Some(error) = &result.error {
            node.display = Display::Flex;
            label.0 = format!("交互状态未保存：{error}");
        } else {
            node.display = Display::None;
            label.0.clear();
        }
        redraw.write(RequestRedraw);
    }
}

#[cfg(feature = "brp")]
#[derive(serde::Serialize, schemars::JsonSchema)]
struct StateView {
    entity: u64,
    artifact: String,
    version: u32,
    effective: ReplyArtifactState,
    saved: Option<ReplyArtifactState>,
    error: String,
}

#[cfg(feature = "brp")]
fn states(
    In(params): agentelier_ui_runtime::brp::Request,
    mounts: Query<(Entity, &MountedState)>,
    labels: Query<&Text>,
) -> Result<Vec<StateView>, agentelier_ui_runtime::brp::BrpError> {
    params?;
    Ok(mounts
        .iter()
        .map(|(entity, mount)| StateView {
            entity: entity.to_bits(),
            artifact: mount.version.artifact.to_string(),
            version: mount.version.version,
            effective: mount.effective.clone(),
            saved: mount.saved.clone(),
            error: labels
                .get(mount.message)
                .unwrap_or_else(|error| panic!("Missing reply artifact save label: {error}"))
                .0
                .clone(),
        })
        .collect())
}

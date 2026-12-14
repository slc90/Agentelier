#[cfg(feature = "brp")]
use agentelier_bridge_connection::ReplyArtifactValues;
use agentelier_bridge_connection::{ReplyArtifactState, ReplyArtifactValue};
use agentelier_ui_agent_host::{AgentHost, MountedReplyArtifact};
use agentelier_ui_chat_session::{
    Chat, ReplyArtifactStateWrite, ReplyArtifactStateWrites, ReplyArtifactWriteResult,
    SessionSystems,
};
use bevy::{prelude::*, window::RequestRedraw};

#[derive(Component)]
pub(super) struct SaveStatus {
    saved: Option<ReplyArtifactState>,
    message: Entity,
    sequence: u64,
    saved_sequence: u64,
}

impl SaveStatus {
    pub(super) fn new(saved: Option<ReplyArtifactState>, message: Entity) -> Self {
        Self {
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
        "Read current input, effective state and confirmed saved state of mounted reply artifacts.",
        states,
    );
}

pub(super) fn is_active(world: &World, owner: Entity) -> bool {
    let Some(mount) = world.get::<MountedReplyArtifact>(owner) else {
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
    let Some(mount) = world.get::<MountedReplyArtifact>(owner) else {
        return;
    };
    let mut state = mount.effective.clone();
    state.values.insert(name, value);
    accept(world, owner, state);
}

pub(super) fn select(world: &mut World, owner: Entity, name: String, value: ReplyArtifactValue) {
    world
        .get_mut::<MountedReplyArtifact>(owner)
        .unwrap_or_else(|| panic!("Missing reply artifact state at {owner}"))
        .selected
        .insert(name, value);
}

pub(super) fn accept(
    world: &mut World,
    owner: Entity,
    state: ReplyArtifactState,
) -> ReplyArtifactState {
    let mut mount = world
        .get_mut::<MountedReplyArtifact>(owner)
        .unwrap_or_else(|| panic!("Missing reply artifact state at {owner}"));
    if mount.effective == state {
        return state;
    }
    let previous = std::mem::replace(&mut mount.effective, state.clone());
    let version = mount.version;
    let mut status = world
        .get_mut::<SaveStatus>(owner)
        .unwrap_or_else(|| panic!("Missing reply artifact save status at {owner}"));
    status.sequence += 1;
    let write = ReplyArtifactStateWrite {
        mount: owner,
        version,
        sequence: status.sequence,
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
    mut mounts: Query<(&MountedReplyArtifact, &mut SaveStatus)>,
    mut labels: Query<(&mut Node, &mut Text)>,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    for result in results.read() {
        let write = &result.write;
        let Ok((mount, mut status)) = mounts.get_mut(write.mount) else {
            continue;
        };
        if mount.version != write.version
            || chat
                .session()
                .is_none_or(|session| session.id != write.version.session)
        {
            continue;
        }
        if result.error.is_none() && write.sequence > status.saved_sequence {
            status.saved_sequence = write.sequence;
            status.saved = Some(write.state.clone());
        }
        if write.sequence != status.sequence {
            continue;
        }
        let (mut node, mut label) = labels
            .get_mut(status.message)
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
    selected_values: ReplyArtifactValues,
    effective: ReplyArtifactState,
    saved: Option<ReplyArtifactState>,
    error: String,
}

#[cfg(feature = "brp")]
fn states(
    In(params): agentelier_ui_runtime::brp::Request,
    mounts: Query<(Entity, &MountedReplyArtifact, &SaveStatus)>,
    labels: Query<&Text>,
) -> Result<Vec<StateView>, agentelier_ui_runtime::brp::BrpError> {
    params?;
    Ok(mounts
        .iter()
        .map(|(entity, mount, status)| StateView {
            entity: entity.to_bits(),
            artifact: mount.version.artifact.to_string(),
            version: mount.version.version,
            selected_values: mount.selected.clone(),
            effective: mount.effective.clone(),
            saved: status.saved.clone(),
            error: labels
                .get(status.message)
                .unwrap_or_else(|error| panic!("Missing reply artifact save label: {error}"))
                .0
                .clone(),
        })
        .collect())
}

use crate::{
    artifact_choice, artifact_number, artifact_reply::ReplyArtifactReference, artifact_text,
    artifacts::address_scene, transcript,
};
use agentelier_bridge_connection::{
    ReplyArtifactCondition, ReplyArtifactEvent, ReplyArtifactScript, ReplyArtifactValue,
    ReplyArtifactValues, ReplyButtonRole,
};
use agentelier_ui_chat_session::Chat;
use agentelier_ui_theme::secondary_button_color_overrides;
use bevy::{
    input::{ButtonState, InputSystems, keyboard::KeyboardInput},
    input_focus::{InputFocus, InputFocusSystems, tab_navigation::TabIndex},
    prelude::*,
    tasks::{AsyncComputeTaskPool, Task, futures::check_ready},
    ui::InteractionDisabled,
    ui_widgets::Activate,
    window::RequestRedraw,
};
use bevy_widgetry::{button::WidgetryButton, text::WidgetryText};
use std::{
    collections::{BTreeSet, VecDeque},
    sync::Arc,
};

#[derive(Component, Clone)]
pub(super) struct ActionTarget {
    pub owner: Entity,
    pub id: String,
}

type ActionResult = Result<ReplyArtifactValues, String>;

struct Running {
    event: ReplyArtifactEvent,
    task: Task<ActionResult>,
}

#[derive(Component)]
pub(super) struct LocalActions {
    reference: ReplyArtifactReference,
    error: Entity,
    script: Arc<ReplyArtifactScript>,
    accepted: ReplyArtifactValues,
    pending: VecDeque<ReplyArtifactEvent>,
    running: Option<Running>,
}

impl LocalActions {
    pub(super) fn new(
        reference: ReplyArtifactReference,
        error: Entity,
        script: Arc<ReplyArtifactScript>,
        accepted: ReplyArtifactValues,
    ) -> Self {
        Self {
            reference,
            error,
            script,
            accepted,
            pending: VecDeque::new(),
            running: None,
        }
    }
}

pub(super) fn install(app: &mut App) {
    app.add_systems(
        PreUpdate,
        key_events
            .after(InputSystems)
            .before(InputFocusSystems::Dispatch),
    )
    .add_systems(Update, advance.after(transcript::show_progress));
    #[cfg(feature = "brp")]
    agentelier_ui_runtime::brp::register_method(
        app,
        "chat_reply_actions",
        "Read the queue, effective parameters and latest calculation error of scripted reply artifacts.",
        action_states,
    );
}

pub(super) fn button(
    owner: Entity,
    id: String,
    label: String,
    role: ReplyButtonRole,
    disabled: bool,
    address: &str,
) -> impl Scene + use<> {
    let target = ActionTarget { owner, id };
    let colors = match role {
        ReplyButtonRole::Primary => default(),
        ReplyButtonRole::Secondary => secondary_button_color_overrides(),
    };
    let disabled = disabled.then_some(bsn! { InteractionDisabled });
    bsn! {
        Name("ChatReplyActionButton")
        @WidgetryButton { @colors: colors }
        TabIndex(0)
        Node { align_self: AlignSelf::Start, max_width: percent(100) }
        @disabled @address_scene(address.to_owned())
        template(move |_| Ok(target.clone()))
        on(clicked)
        Children [Text(label) WidgetryText]
    }
}

fn clicked(
    event: On<Activate>,
    buttons: Query<&ActionTarget, Without<InteractionDisabled>>,
    mut commands: Commands,
) {
    let Ok(target) = buttons.get(event.entity) else {
        return;
    };
    let target = target.clone();
    commands.queue(move |world: &mut World| {
        enqueue(
            world,
            target.owner,
            ReplyArtifactEvent::Click { source: target.id },
        );
    });
}

fn key_events(
    mut keys: MessageReader<KeyboardInput>,
    focus: Res<InputFocus>,
    parents: Query<&ChildOf>,
    controls: Query<&ActionTarget, Without<InteractionDisabled>>,
    mut commands: Commands,
) {
    let pressed: Vec<_> = keys
        .read()
        .filter(|event| event.state == ButtonState::Pressed && !event.repeat)
        .map(|event| event.key_code)
        .collect();
    if pressed.is_empty() {
        return;
    }
    let Some(focused) = focus.get() else { return };
    let Some(target) = std::iter::once(focused)
        .chain(parents.iter_ancestors(focused))
        .find_map(|entity| controls.get(entity).ok())
        .cloned()
    else {
        return;
    };
    for key in pressed {
        let event = ReplyArtifactEvent::Key {
            source: target.id.clone(),
            key: format!("{key:?}"),
        };
        let owner = target.owner;
        commands.queue(move |world: &mut World| {
            enqueue(world, owner, event);
        });
    }
}

pub(super) fn enqueue(world: &mut World, owner: Entity, event: ReplyArtifactEvent) -> bool {
    let Some(mut actions) = world.get_mut::<LocalActions>(owner) else {
        return false;
    };
    actions.pending.push_back(event);
    world.write_message(RequestRedraw);
    true
}

fn advance(world: &mut World) {
    let roots: Vec<_> = world
        .query_filtered::<Entity, With<LocalActions>>()
        .iter(world)
        .collect();
    for root in roots {
        let actions = world
            .get::<LocalActions>(root)
            .unwrap_or_else(|| panic!("Missing actions at {root}"));
        let reference = actions.reference;
        let active = world
            .resource::<Chat>()
            .session()
            .filter(|session| session.id == reference.session)
            .and_then(|session| session.reply_artifact(reference.artifact))
            .is_some_and(|artifact| artifact.version == reference.version);
        if !active {
            continue;
        }
        let finished = {
            let mut actions = get_mut(world, root);
            let Some(running) = actions.running.as_mut() else {
                start(world, root);
                continue;
            };
            let result = check_ready(&mut running.task);
            result.map(|result| {
                let running = actions
                    .running
                    .take()
                    .unwrap_or_else(|| panic!("Missing completed action at {root}"));
                (running.event, result)
            })
        };
        if let Some((event, result)) = finished {
            apply(world, root, &event, result);
            start(world, root);
        } else {
            world.write_message(RequestRedraw);
        }
    }
}

fn start(world: &mut World, root: Entity) {
    let mut actions = get_mut(world, root);
    let Some(event) = actions.pending.pop_front() else {
        return;
    };
    let script = Arc::clone(&actions.script);
    let state = actions.accepted.clone();
    let input = event.clone();
    let task = AsyncComputeTaskPool::get().spawn(async move { script.run(&state, &input) });
    actions.running = Some(Running { event, task });
    world.write_message(RequestRedraw);
}

fn apply(world: &mut World, root: Entity, event: &ReplyArtifactEvent, result: ActionResult) {
    let mut actions = get_mut(world, root);
    let label = actions.error;
    let error = match result {
        Ok(accepted) => {
            let previous = std::mem::replace(&mut actions.accepted, accepted.clone());
            let pending: BTreeSet<_> = actions
                .pending
                .iter()
                .filter_map(ReplyArtifactEvent::changed_parameter)
                .map(str::to_owned)
                .collect();
            for (name, value) in accepted {
                let changed = previous.get(&name) != Some(&value);
                let sync_input = !pending.contains(&name)
                    && (event.changed_parameter() == Some(&name) || changed);
                if !changed && !sync_input {
                    continue;
                }
                match value {
                    ReplyArtifactValue::Number(value) => {
                        artifact_number::apply(world, root, &name, value, sync_input)
                    }
                    ReplyArtifactValue::Flag(value) => artifact_choice::apply(
                        world,
                        root,
                        &name,
                        ReplyArtifactCondition::Flag(value),
                        sync_input,
                    ),
                    ReplyArtifactValue::Text(value) => {
                        if !artifact_text::apply(world, root, &name, &value, sync_input) {
                            artifact_choice::apply(
                                world,
                                root,
                                &name,
                                ReplyArtifactCondition::Selected(value),
                                sync_input,
                            );
                        }
                    }
                }
            }
            None
        }
        Err(error) => Some(error),
    };
    world
        .get_mut::<Node>(label)
        .unwrap_or_else(|| panic!("Missing artifact error node at {root}"))
        .display = if error.is_some() {
        Display::Flex
    } else {
        Display::None
    };
    world
        .get_mut::<Text>(label)
        .unwrap_or_else(|| panic!("Missing artifact error text at {root}"))
        .0 = error.unwrap_or_default();
}

fn get_mut(world: &mut World, root: Entity) -> Mut<'_, LocalActions> {
    world
        .get_mut::<LocalActions>(root)
        .unwrap_or_else(|| panic!("Missing actions at {root}"))
}

#[cfg(feature = "brp")]
#[derive(serde::Serialize, schemars::JsonSchema)]
struct ActionState {
    entity: u64,
    artifact: String,
    effective: ReplyArtifactValues,
    queued: usize,
    running: bool,
    error: String,
}

#[cfg(feature = "brp")]
fn action_states(
    In(params): agentelier_ui_runtime::brp::Request,
    scripted: Query<(Entity, &LocalActions)>,
    labels: Query<&Text>,
) -> Result<Vec<ActionState>, agentelier_ui_runtime::brp::BrpError> {
    params?;
    Ok(scripted
        .iter()
        .map(|(entity, actions)| ActionState {
            entity: entity.to_bits(),
            artifact: actions.reference.artifact.to_string(),
            effective: actions.accepted.clone(),
            queued: actions.pending.len(),
            running: actions.running.is_some(),
            error: labels
                .get(actions.error)
                .unwrap_or_else(|error| panic!("Missing action error label: {error}"))
                .0
                .clone(),
        })
        .collect())
}

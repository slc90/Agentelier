use crate::{artifact_canvas, artifact_choice, artifact_number, artifact_state, artifact_text};
use agentelier_bridge_connection::{
    ReplyArtifactCondition, ReplyArtifactDrawings, ReplyArtifactEvent, ReplyArtifactOutput,
    ReplyArtifactScript, ReplyArtifactState, ReplyArtifactValue, ReplyArtifactValues,
    ReplyButtonCommand, ReplyButtonRole, ReplyPlaybackSpec,
};
use agentelier_ui_agent_host::MountedReplyArtifact;
use agentelier_ui_chat_session::address_scene;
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
    time::Duration,
};

#[derive(Component, Clone)]
pub(super) struct ActionTarget {
    pub owner: Entity,
    pub id: String,
}

type ActionResult = Result<ReplyArtifactOutput, String>;

#[derive(Component)]
pub(super) struct ActionError(pub Entity);

struct Running {
    event: ReplyArtifactEvent,
    task: Task<ActionResult>,
    skip: bool,
}

enum PendingAction {
    Event(ReplyArtifactEvent),
    Playback {
        command: ReplyButtonCommand,
        source: String,
    },
}

struct Playback {
    spec: ReplyPlaybackSpec,
    initial: ReplyArtifactValues,
    next_tick: Option<Duration>,
}

impl Playback {
    fn play(&mut self, now: Duration) {
        self.next_tick = Some(now + Duration::from_millis(u64::from(self.spec.period_ms)));
    }

    fn next_tick(&self, now: Duration, elapsed_ms: u64) -> Option<ReplyArtifactEvent> {
        let deadline = self.next_tick?;
        (now >= deadline).then(|| ReplyArtifactEvent::Tick {
            elapsed_ms: elapsed_ms.saturating_add(u64::from(self.spec.period_ms)),
            delta_ms: self.spec.period_ms,
        })
    }

    fn finish(&mut self, event: &ReplyArtifactEvent, success: bool, now: Duration) {
        match event {
            ReplyArtifactEvent::Play { .. } if success && self.next_tick.is_none() => {
                self.play(now)
            }
            ReplyArtifactEvent::Reset { .. } if success => {
                self.next_tick = None;
                if self.spec.play_after_reset {
                    self.play(now);
                }
            }
            ReplyArtifactEvent::Tick { .. } if success => self.play(now),
            ReplyArtifactEvent::Pause { .. }
            | ReplyArtifactEvent::Reset { .. }
            | ReplyArtifactEvent::Tick { .. } => self.next_tick = None,
            _ => {}
        }
    }
}

#[derive(Component)]
pub(super) struct LocalActions {
    script: Arc<ReplyArtifactScript>,
    drawings: Arc<ReplyArtifactDrawings>,
    pending: VecDeque<PendingAction>,
    running: Option<Running>,
    playback: Option<Playback>,
}

impl LocalActions {
    pub(super) fn new(
        script: Arc<ReplyArtifactScript>,
        initial: ReplyArtifactValues,
        playback: Option<ReplyPlaybackSpec>,
    ) -> Self {
        let playback = playback.map(|spec| Playback {
            spec,
            initial,
            next_tick: None,
        });
        Self {
            script,
            drawings: Arc::default(),
            pending: VecDeque::new(),
            running: None,
            playback,
        }
    }
}

pub(super) fn remember_drawings(world: &mut World, owner: Entity, drawings: ReplyArtifactDrawings) {
    if !drawings.is_empty()
        && let Some(mut actions) = world.get_mut::<LocalActions>(owner)
    {
        Arc::make_mut(&mut actions.drawings).extend(drawings);
    }
}

pub(super) fn install(app: &mut App) {
    app.add_systems(
        PreUpdate,
        key_events
            .after(InputSystems)
            .before(InputFocusSystems::Dispatch),
    )
    .add_systems(Update, advance);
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
    command: ReplyButtonCommand,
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
        template(move |_| Ok(ButtonCommand(command)))
        on(clicked)
        Children [Text(label) WidgetryText]
    }
}

#[derive(Component)]
struct ButtonCommand(ReplyButtonCommand);

fn clicked(
    event: On<Activate>,
    buttons: Query<(&ActionTarget, &ButtonCommand), Without<InteractionDisabled>>,
    mut commands: Commands,
) {
    let Ok((target, command)) = buttons.get(event.entity) else {
        return;
    };
    let target = target.clone();
    let command = command.0;
    commands.queue(move |world: &mut World| {
        if matches!(command, ReplyButtonCommand::Click) {
            enqueue(
                world,
                target.owner,
                ReplyArtifactEvent::Click { source: target.id },
            );
        } else {
            enqueue_playback(world, target, command);
        }
    });
}

fn enqueue_playback(world: &mut World, target: ActionTarget, command: ReplyButtonCommand) {
    if !artifact_state::is_active(world, target.owner) {
        return;
    }
    let Some(mut actions) = world.get_mut::<LocalActions>(target.owner) else {
        return;
    };
    let Some(playback) = actions.playback.as_mut() else {
        return;
    };
    if matches!(
        command,
        ReplyButtonCommand::Pause | ReplyButtonCommand::Reset
    ) {
        playback.next_tick = None;
        if let Some(running) = actions.running.as_mut()
            && matches!(running.event, ReplyArtifactEvent::Tick { .. })
        {
            running.skip = true;
        }
    }
    actions.pending.push_back(PendingAction::Playback {
        command,
        source: target.id,
    });
    world.write_message(RequestRedraw);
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
    if !artifact_state::is_active(world, owner) {
        return false;
    }
    if let ReplyArtifactEvent::Change {
        parameter, value, ..
    } = &event
    {
        artifact_state::select(world, owner, parameter.clone(), value.clone());
    }
    let Some(mut actions) = world.get_mut::<LocalActions>(owner) else {
        if let ReplyArtifactEvent::Change {
            parameter, value, ..
        } = event
        {
            artifact_state::native_change(world, owner, parameter, value);
        }
        return false;
    };
    actions.pending.push_back(PendingAction::Event(event));
    world.write_message(RequestRedraw);
    true
}

fn advance(world: &mut World) {
    let now = world.resource::<Time<Real>>().elapsed();
    let roots: Vec<_> = world
        .query_filtered::<Entity, With<LocalActions>>()
        .iter(world)
        .collect();
    for root in roots {
        if !artifact_state::is_active(world, root) {
            continue;
        }
        let actions = world
            .get::<LocalActions>(root)
            .unwrap_or_else(|| panic!("Missing actions at {root}"));
        if actions
            .playback
            .as_ref()
            .is_some_and(|playback| playback.next_tick.is_some())
        {
            world.write_message(RequestRedraw);
        }
        let finished = {
            let mut actions = get_mut(world, root);
            let Some(running) = actions.running.as_mut() else {
                start(world, root, now);
                continue;
            };
            let result = check_ready(&mut running.task);
            result.map(|result| {
                let running = actions
                    .running
                    .take()
                    .unwrap_or_else(|| panic!("Missing completed action at {root}"));
                (running, result)
            })
        };
        if let Some((running, result)) = finished {
            if !running.skip {
                let result = result.and_then(|output| {
                    artifact_canvas::apply(world, root, &output.drawings)?;
                    remember_drawings(world, root, output.drawings);
                    Ok(output.values)
                });
                if let Some(playback) = get_mut(world, root).playback.as_mut() {
                    playback.finish(&running.event, result.is_ok(), now);
                }
                apply(world, root, &running.event, result);
            }
            start(world, root, now);
        } else {
            world.write_message(RequestRedraw);
        }
    }
}

fn start(world: &mut World, root: Entity, now: Duration) {
    let current_elapsed = mounted(world, root).effective.elapsed_ms;
    let elapsed_ms = current_elapsed.unwrap_or_default();
    let mut actions = get_mut(world, root);
    let event = match actions.pending.pop_front() {
        Some(PendingAction::Event(event)) => event,
        Some(PendingAction::Playback { command, source }) => match command {
            ReplyButtonCommand::Click => ReplyArtifactEvent::Click { source },
            ReplyButtonCommand::Play => ReplyArtifactEvent::Play { source, elapsed_ms },
            ReplyButtonCommand::Pause => ReplyArtifactEvent::Pause { source, elapsed_ms },
            ReplyButtonCommand::Reset => ReplyArtifactEvent::Reset {
                source,
                elapsed_ms: 0,
            },
        },
        None => {
            let Some(event) = actions
                .playback
                .as_ref()
                .and_then(|playback| playback.next_tick(now, elapsed_ms))
            else {
                return;
            };
            event
        }
    };
    let script = Arc::clone(&actions.script);
    let drawings = Arc::clone(&actions.drawings);
    let state = if matches!(event, ReplyArtifactEvent::Reset { .. }) {
        actions
            .playback
            .as_ref()
            .unwrap_or_else(|| panic!("Reset requires playback at {root}"))
            .initial
            .clone()
    } else {
        mounted(world, root).effective.values.clone()
    };
    let input = event.clone();
    let task = AsyncComputeTaskPool::get()
        .spawn(async move { script.run(&state, &drawings, &input, current_elapsed) });
    get_mut(world, root).running = Some(Running {
        event,
        task,
        skip: false,
    });
    world.write_message(RequestRedraw);
}

fn apply(
    world: &mut World,
    root: Entity,
    event: &ReplyArtifactEvent,
    result: Result<ReplyArtifactValues, String>,
) {
    let actions = get_mut(world, root);
    let error = match result {
        Ok(accepted) => {
            let pending: BTreeSet<_> = actions
                .pending
                .iter()
                .filter_map(|pending| match pending {
                    PendingAction::Event(event) => event.changed_parameter(),
                    PendingAction::Playback { .. } => None,
                })
                .map(str::to_owned)
                .collect();
            let elapsed_ms = match event {
                ReplyArtifactEvent::Tick { elapsed_ms, .. } => Some(*elapsed_ms),
                ReplyArtifactEvent::Reset { .. } => Some(0),
                _ => mounted(world, root).effective.elapsed_ms,
            };
            let state = ReplyArtifactState {
                values: accepted.clone(),
                elapsed_ms,
                camera_views: mounted(world, root).effective.camera_views.clone(),
            };
            let previous = artifact_state::accept(world, root, state);
            for (name, value) in accepted {
                let changed = previous.values.get(&name) != Some(&value);
                let sync_input = !pending.contains(&name)
                    && (event.changed_parameter() == Some(&name) || changed);
                if !changed && !sync_input {
                    continue;
                }
                if sync_input {
                    artifact_state::select(world, root, name.clone(), value.clone());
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
    set_error(world, root, error);
}

pub(super) fn set_error(world: &mut World, root: Entity, error: Option<String>) {
    let label = world
        .get::<ActionError>(root)
        .unwrap_or_else(|| panic!("Missing artifact action status at {root}"))
        .0;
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

fn mounted(world: &World, root: Entity) -> &MountedReplyArtifact {
    world
        .get::<MountedReplyArtifact>(root)
        .unwrap_or_else(|| panic!("Missing reply artifact state at {root}"))
}

#[cfg(feature = "brp")]
#[derive(serde::Serialize, schemars::JsonSchema)]
struct ActionState {
    entity: u64,
    artifact: String,
    effective: ReplyArtifactValues,
    queued: usize,
    running: bool,
    playing: bool,
    elapsed_ms: Option<u64>,
    error: String,
}

#[cfg(feature = "brp")]
fn action_states(
    In(params): agentelier_ui_runtime::brp::Request,
    scripted: Query<(Entity, &LocalActions, &MountedReplyArtifact, &ActionError)>,
    labels: Query<&Text>,
) -> Result<Vec<ActionState>, agentelier_ui_runtime::brp::BrpError> {
    params?;
    Ok(scripted
        .iter()
        .map(|(entity, actions, mount, error)| ActionState {
            entity: entity.to_bits(),
            artifact: mount.version.artifact.to_string(),
            effective: mount.effective.values.clone(),
            queued: actions.pending.len(),
            running: actions.running.is_some(),
            playing: actions
                .playback
                .as_ref()
                .is_some_and(|playback| playback.next_tick.is_some()),
            elapsed_ms: mount.effective.elapsed_ms,
            error: labels
                .get(error.0)
                .unwrap_or_else(|error| panic!("Missing action error label: {error}"))
                .0
                .clone(),
        })
        .collect())
}

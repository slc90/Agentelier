use crate::artifact_action::{self, ActionTarget};
use agentelier_bridge_connection::{
    ReplyArtifactCondition, ReplyArtifactEvent, ReplyArtifactInteraction, ReplyArtifactOption,
    ReplyArtifactParameter, ReplyArtifactValue,
};
use agentelier_ui_chat_session::address_scene;
use agentelier_ui_theme::{REPLY_ARTIFACT_GAP, secondary_button_color_overrides};
use bevy::{
    input_focus::tab_navigation::TabIndex,
    prelude::*,
    ui::{Checked, InteractionDisabled},
    ui_widgets::ValueChange,
};
use bevy_widgetry::{
    button::WidgetryButtonStateColorOverrides,
    radio_group::{
        WidgetryRadioGroup, WidgetryRadioGroupHeadless, WidgetryRadioGroupPlugin,
        WidgetryRadioOption,
    },
    text::WidgetryText,
    toggle_button::{
        WidgetryToggleButton, WidgetryToggleButtonChanged, WidgetryToggleButtonColorOverrides,
        WidgetryToggleButtonPlugin, WidgetryToggleButtonStateColorOverrides,
    },
};
use std::collections::BTreeMap;

#[derive(Component)]
pub(super) struct Selections(BTreeMap<String, Selection>);

enum Selection {
    Choice {
        label: String,
        options: Vec<ReplyArtifactOption>,
        value: String,
    },
    Boolean {
        label: String,
        value: bool,
    },
}

impl Selection {
    fn value(&self) -> ReplyArtifactCondition {
        match self {
            Self::Choice { value, .. } => ReplyArtifactCondition::Selected(value.clone()),
            Self::Boolean { value, .. } => ReplyArtifactCondition::Flag(*value),
        }
    }
}

impl Selections {
    pub(super) fn new(parameters: BTreeMap<String, ReplyArtifactParameter>) -> Self {
        Self(
            parameters
                .into_iter()
                .filter_map(|(name, definition)| {
                    let selection = match definition {
                        ReplyArtifactParameter::Choice {
                            label,
                            options,
                            initial,
                        } => Selection::Choice {
                            label,
                            options,
                            value: initial,
                        },
                        ReplyArtifactParameter::Boolean { label, initial } => Selection::Boolean {
                            label,
                            value: initial,
                        },
                        ReplyArtifactParameter::Number { .. }
                        | ReplyArtifactParameter::Text { .. } => return None,
                    };
                    Some((name, selection))
                })
                .collect(),
        )
    }

    fn get(&self, name: &str) -> &Selection {
        self.0
            .get(name)
            .unwrap_or_else(|| panic!("Missing validated selection parameter {name}"))
    }
}

#[derive(Component, Clone)]
struct Binding {
    owner: Entity,
    parameter: String,
}

#[derive(Component, Clone)]
struct When {
    binding: Binding,
    equals: ReplyArtifactCondition,
}

#[derive(Clone, Copy)]
enum Change {
    Choice(usize),
    Flag(bool),
}

pub(super) fn install(app: &mut App) {
    if !app.is_plugin_added::<WidgetryRadioGroupPlugin>() {
        app.add_plugins(WidgetryRadioGroupPlugin);
    }
    if !app.is_plugin_added::<WidgetryToggleButtonPlugin>() {
        app.add_plugins(WidgetryToggleButtonPlugin);
    }
    #[cfg(feature = "brp")]
    agentelier_ui_runtime::brp::register_method(
        app,
        "chat_reply_selection_bindings",
        "Read the choice and toggle values, native choices and conditional content in reply artifacts.",
        binding_states,
    );
}

pub(super) fn choice(
    state: &Selections,
    owner: Entity,
    parameter: String,
    id: String,
    address: &str,
) -> impl Scene + use<> {
    let Selection::Choice {
        label,
        options,
        value,
    } = state.get(&parameter)
    else {
        panic!("Invalid choice binding {parameter}");
    };
    let label = label.clone();
    let options = options
        .iter()
        .map(|option| {
            let label = option.label.clone();
            let address = format!("{address}/option/{}", option.value);
            let checked = (value == &option.value).then_some(bsn! { Checked });
            let disabled = option.disabled.then_some(bsn! { InteractionDisabled });
            bsn! {
                Name("ChatReplyChoiceOption")
                @WidgetryRadioOption
                @checked @disabled @address_scene(address)
                Children [Text(label) WidgetryText]
            }
        })
        .collect::<Vec<_>>();
    let binding = Binding { owner, parameter };
    let action = ActionTarget { owner, id };
    bsn! {
        Node { width: percent(100), min_width: px(0), flex_direction: FlexDirection::Column,
            row_gap: px(REPLY_ARTIFACT_GAP) }
        Children [
            Text(label) @agentelier_markdown::message_ink()
            --
            Name("ChatReplyChoice") @WidgetryRadioGroup
            Node { align_self: AlignSelf::Start, max_width: percent(100), flex_wrap: FlexWrap::Wrap }
            TabIndex(0)
            @address_scene(address.to_owned())
            template(move |_| Ok(binding.clone()))
            template(move |_| Ok(action.clone()))
            on(choice_changed)
            Children [{options}]
        ]
    }
}

pub(super) fn toggle(
    state: &Selections,
    owner: Entity,
    parameter: String,
    id: String,
    disabled: bool,
    address: &str,
) -> impl Scene + use<> {
    let Selection::Boolean { label, value } = state.get(&parameter) else {
        panic!("Invalid toggle binding {parameter}");
    };
    let label = label.clone();
    let selected = *value;
    let binding = Binding { owner, parameter };
    let action = ActionTarget { owner, id };
    let disabled = disabled.then_some(bsn! { InteractionDisabled });
    let secondary = secondary_button_color_overrides();
    let color =
        |state: WidgetryButtonStateColorOverrides| WidgetryToggleButtonStateColorOverrides {
            background: state.background,
            border: state.border,
            foreground: state.foreground,
        };
    let colors = WidgetryToggleButtonColorOverrides {
        normal: color(secondary.normal),
        hovered: color(secondary.hovered),
        pressed: color(secondary.pressed),
        disabled: color(secondary.disabled),
        ..default()
    };
    bsn! {
        Name("ChatReplyToggle")
        @WidgetryToggleButton { @selected: selected, @colors: colors }
        Node { align_self: AlignSelf::Start, max_width: percent(100) }
        TabIndex(0)
        @disabled @address_scene(address.to_owned())
        template(move |_| Ok(binding.clone()))
        template(move |_| Ok(action.clone()))
        on(toggle_changed)
        Children [Text(label) WidgetryText]
    }
}

pub(super) fn when(
    state: &Selections,
    owner: Entity,
    parameter: String,
    equals: ReplyArtifactCondition,
    content: Box<dyn Scene>,
    address: &str,
) -> impl Scene + use<> {
    let display = shown(state.get(&parameter).value() == equals);
    let condition = When {
        binding: Binding { owner, parameter },
        equals,
    };
    bsn! {
        Name("ChatReplyCondition")
        Node { display, width: percent(100), min_width: px(0), flex_direction: FlexDirection::Column }
        @address_scene(address.to_owned())
        template(move |_| Ok(condition.clone()))
        Children [@{content}]
    }
}

fn shown(visible: bool) -> Display {
    if visible {
        Display::Flex
    } else {
        Display::None
    }
}

fn choice_changed(event: On<ValueChange<usize>>, mut commands: Commands) {
    let source = event.source;
    let change = Change::Choice(event.value);
    commands.queue(move |world: &mut World| update(world, source, change));
}

fn toggle_changed(event: On<WidgetryToggleButtonChanged>, mut commands: Commands) {
    let source = event.entity;
    let change = Change::Flag(event.selected);
    commands.queue(move |world: &mut World| update(world, source, change));
}

fn update(world: &mut World, source: Entity, change: Change) {
    let Some(binding) = world.get::<Binding>(source).cloned() else {
        return;
    };
    let id = world
        .get::<ActionTarget>(source)
        .unwrap_or_else(|| panic!("Missing action source at {source}"))
        .id
        .clone();
    let Some(mut state) = world.get_mut::<Selections>(binding.owner) else {
        return;
    };
    let selected = state
        .0
        .get_mut(&binding.parameter)
        .unwrap_or_else(|| panic!("Missing selection {}", binding.parameter));
    match (selected, change) {
        (Selection::Choice { options, value, .. }, Change::Choice(index)) => {
            let option = options
                .get(index)
                .unwrap_or_else(|| panic!("Selection {index} is outside the choices"));
            if option.disabled || option.value == *value {
                return;
            }
            value.clone_from(&option.value);
        }
        (Selection::Boolean { value, .. }, Change::Flag(next)) => {
            if *value == next {
                return;
            }
            *value = next;
        }
        _ => panic!(
            "Selection input has the wrong kind for {}",
            binding.parameter
        ),
    }
    let accepted = state.get(&binding.parameter).value();
    let (interaction, value) = match &accepted {
        ReplyArtifactCondition::Selected(value) => (
            ReplyArtifactInteraction::Selection,
            ReplyArtifactValue::Text(value.clone()),
        ),
        ReplyArtifactCondition::Flag(value) => (
            ReplyArtifactInteraction::Toggle,
            ReplyArtifactValue::Flag(*value),
        ),
    };
    let scripted = artifact_action::enqueue(
        world,
        binding.owner,
        ReplyArtifactEvent::Change {
            source: id,
            interaction,
            parameter: binding.parameter.clone(),
            value,
        },
    );
    project_controls(
        world,
        binding.owner,
        &binding.parameter,
        change,
        Some(source),
    );
    if !scripted {
        project_conditions(world, binding.owner, &binding.parameter, &accepted);
    }
}

pub(super) fn apply(
    world: &mut World,
    owner: Entity,
    parameter: &str,
    accepted: ReplyArtifactCondition,
    sync_input: bool,
) {
    if sync_input {
        let mut state = world
            .get_mut::<Selections>(owner)
            .unwrap_or_else(|| panic!("Missing selected values at {owner}"));
        let selection = state
            .0
            .get_mut(parameter)
            .unwrap_or_else(|| panic!("Missing selection parameter {parameter}"));
        let change = match (selection, &accepted) {
            (Selection::Choice { options, value, .. }, ReplyArtifactCondition::Selected(next)) => {
                let index = options
                    .iter()
                    .position(|option| option.value == *next)
                    .unwrap_or_else(|| panic!("Unknown validated choice {next}"));
                value.clone_from(next);
                Change::Choice(index)
            }
            (Selection::Boolean { value, .. }, ReplyArtifactCondition::Flag(next)) => {
                *value = *next;
                Change::Flag(*next)
            }
            _ => panic!("Validated value has the wrong selection type for {parameter}"),
        };
        project_controls(world, owner, parameter, change, None);
    }
    project_conditions(world, owner, parameter, &accepted);
}

fn project_controls(
    world: &mut World,
    owner: Entity,
    parameter: &str,
    change: Change,
    source: Option<Entity>,
) {
    let other_controls: Vec<_> = world
        .query::<(Entity, &Binding)>()
        .iter(world)
        .filter(|(entity, other)| {
            Some(*entity) != source && other.owner == owner && other.parameter == parameter
        })
        .map(|(entity, _)| entity)
        .collect();
    for entity in other_controls {
        match change {
            Change::Choice(index) => {
                WidgetryRadioGroupHeadless::set_selected(&mut world.commands(), entity, index)
            }
            Change::Flag(flag) => {
                let mut control = world.entity_mut(entity);
                if flag {
                    control.insert(Checked);
                } else {
                    control.remove::<Checked>();
                }
            }
        }
    }
}

fn project_conditions(
    world: &mut World,
    owner: Entity,
    parameter: &str,
    accepted: &ReplyArtifactCondition,
) {
    for (condition, mut node) in world.query::<(&When, &mut Node)>().iter_mut(world) {
        if condition.binding.owner == owner && condition.binding.parameter == parameter {
            node.display = shown(&condition.equals == accepted);
        }
    }
}

#[cfg(feature = "brp")]
#[derive(serde::Serialize, schemars::JsonSchema)]
struct BindingState {
    entity: u64,
    artifact_root: u64,
    parameter: String,
    value: ReplyArtifactCondition,
    checked: Option<bool>,
    disabled: bool,
    options: Vec<OptionState>,
    visible: Option<bool>,
}

#[cfg(feature = "brp")]
#[derive(serde::Serialize, schemars::JsonSchema)]
struct OptionState {
    entity: u64,
    value: String,
    disabled: bool,
    checked: bool,
}

#[cfg(feature = "brp")]
fn binding_states(
    In(params): agentelier_ui_runtime::brp::Request,
    world: &mut World,
) -> Result<Vec<BindingState>, agentelier_ui_runtime::brp::BrpError> {
    params?;
    let state = |world: &World, entity: Entity, binding: &Binding, visible: Option<bool>| {
        let selection = world
            .get::<Selections>(binding.owner)
            .unwrap_or_else(|| panic!("Missing selections for artifact {}", binding.owner))
            .get(&binding.parameter);
        let options = match selection {
            Selection::Choice { options, .. } if visible.is_none() => {
                let children = world
                    .get::<Children>(entity)
                    .unwrap_or_else(|| panic!("Choice {entity} has no options"));
                children
                    .iter()
                    .zip(options)
                    .map(|(child, option)| OptionState {
                        entity: child.to_bits(),
                        value: option.value.clone(),
                        disabled: world.get::<InteractionDisabled>(child).is_some(),
                        checked: world.get::<Checked>(child).is_some(),
                    })
                    .collect()
            }
            _ => Vec::new(),
        };
        BindingState {
            entity: entity.to_bits(),
            artifact_root: binding.owner.to_bits(),
            parameter: binding.parameter.clone(),
            value: selection.value(),
            options,
            visible,
            checked: (visible.is_none() && matches!(selection, Selection::Boolean { .. }))
                .then(|| world.get::<Checked>(entity).is_some()),
            disabled: world.get::<InteractionDisabled>(entity).is_some(),
        }
    };
    let mut output: Vec<_> = world
        .query::<(Entity, &Binding)>()
        .iter(world)
        .map(|(entity, binding)| state(world, entity, binding, None))
        .collect();
    output.extend(world.query::<(Entity, &When, &Node)>().iter(world).map(
        |(entity, condition, node)| {
            state(
                world,
                entity,
                &condition.binding,
                Some(node.display != Display::None),
            )
        },
    ));
    Ok(output)
}

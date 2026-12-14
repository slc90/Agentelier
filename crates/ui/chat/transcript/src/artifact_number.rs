use crate::artifact_action::{self, ActionTarget};
use agentelier_bridge_connection::{
    ReplyArtifactEvent, ReplyArtifactInteraction, ReplyArtifactParameter, ReplyArtifactValue,
    SliderInput,
};
use agentelier_ui_chat_session::address_scene;
use agentelier_ui_theme::REPLY_ARTIFACT_GAP;
use bevy::{
    input_focus::tab_navigation::TabIndex, prelude::*, text::FontSource, ui_widgets::ValueChange,
};
use bevy_widgetry::{
    number_input::{WidgetryNumberInput, WidgetryNumberInputHeadless, WidgetryNumberInputPlugin},
    slider::{WidgetrySlider, WidgetrySliderHeadless},
};
use std::collections::BTreeMap;

#[derive(Component)]
pub(super) struct Numbers(BTreeMap<String, Number>);

struct Number {
    input: SliderInput,
    value: f64,
}

impl Numbers {
    pub(super) fn new(parameters: &BTreeMap<String, ReplyArtifactParameter>) -> Self {
        Self(
            parameters
                .iter()
                .filter_map(|(name, parameter)| {
                    if let ReplyArtifactParameter::Number { input } = parameter {
                        let value = input.initial;
                        Some((
                            name.clone(),
                            Number {
                                input: input.clone(),
                                value,
                            },
                        ))
                    } else {
                        None
                    }
                })
                .collect(),
        )
    }

    fn get(&self, name: &str) -> &Number {
        self.0
            .get(name)
            .unwrap_or_else(|| panic!("Missing validated number parameter {name}"))
    }
}

#[derive(Clone, Copy)]
pub(super) enum Surface {
    Slider,
    NumberInput,
    PreviewText,
}

#[derive(Component, Clone)]
struct Binding {
    owner: Entity,
    name: String,
    id: String,
    surface: Surface,
}

#[derive(Component)]
struct ProjectingNumber;

pub(super) fn install(app: &mut App) {
    app.add_plugins(WidgetryNumberInputPlugin);
    #[cfg(feature = "brp")]
    agentelier_ui_runtime::brp::register_method(
        app,
        "chat_reply_number_bindings",
        "Read current numeric parameters and the controls and text subscribed to them.",
        binding_states,
    );
}

pub(super) fn control(
    numbers: &Numbers,
    owner: Entity,
    name: String,
    id: String,
    surface: Surface,
    address: &str,
) -> Box<dyn Scene> {
    let number = numbers.get(&name);
    let widget_value = number.input.widget_value(number.value);
    let SliderInput {
        label,
        min,
        max,
        step,
        ..
    } = number.input.clone();
    let value = number.value;
    let target = ActionTarget {
        owner,
        id: id.clone(),
    };
    let binding = Binding {
        owner,
        name,
        id,
        surface,
    };
    let address = address.to_owned();
    let control: Box<dyn Scene> = match surface {
        Surface::Slider => Box::new(bsn! {
            Name("ChatReplyBoundSlider")
            @WidgetrySlider { @min: {min as f32}, @max: {max as f32}, @step: {Some(step as f32)}, @value: {Some(widget_value)} }
            TabIndex(0)
            Node { width: percent(100) }
            template(move |_| Ok(binding.clone()))
            template(move |_| Ok(target.clone()))
            @address_scene(address)
            on(slider_changed)
        }),
        Surface::NumberInput => Box::new(bsn! {
            Name("ChatReplyBoundNumberInput")
            @WidgetryNumberInput<f64> { @min: {Some(min)}, @max: {Some(max)}, @step: step, @value: {Some(value)} }
            Node { max_width: percent(100) }
            template(move |_| Ok(binding.clone()))
            template(move |_| Ok(target.clone()))
            @address_scene(address)
            on(number_changed)
        }),
        Surface::PreviewText => unreachable!("A preview is not an input control"),
    };
    Box::new(bsn! {
        Node { width: percent(100), min_width: px(0), flex_direction: FlexDirection::Column,
            row_gap: px(REPLY_ARTIFACT_GAP) }
        Children [
            Text(label) @agentelier_markdown::message_ink()
            TextLayout::linebreak(bevy::text::LineBreak::WordOrCharacter)
            -- @{control}
        ]
    })
}

pub(super) fn text(
    numbers: &Numbers,
    owner: Entity,
    value: String,
    name: String,
    font: &Handle<Font>,
    ink: Option<Color>,
    address: &str,
) -> Box<dyn Scene> {
    let size = numbers.get(&name).value as f32;
    let binding = Binding {
        owner,
        name,
        id: address.to_owned(),
        surface: Surface::PreviewText,
    };
    let font = TextFont {
        font: FontSource::Handle(font.clone()),
        font_size: size.into(),
        ..default()
    };
    Box::new(bsn! {
        Name("ChatReplyBoundPreviewText")
        Text(value) @agentelier_markdown::message_ink()
        @{ink.map(|color| bsn! { TextColor(color) })}
        TextLayout::linebreak(bevy::text::LineBreak::WordOrCharacter)
        template(move |_| Ok(font.clone()))
        Node { width: percent(100), min_width: px(0) }
        template(move |_| Ok(binding.clone()))
        @address_scene(address.to_owned())
    })
}

fn slider_changed(
    event: On<ValueChange<f32>>,
    projected: Query<(), With<ProjectingNumber>>,
    mut commands: Commands,
) {
    let source = event.source;
    let value = event.value;
    let final_value = event.is_final;
    if projected.get(source).is_err() {
        commands.queue(move |world: &mut World| {
            update(world, source, NumericEdit::Slider(value, final_value))
        });
    }
}

fn number_changed(
    event: On<ValueChange<f64>>,
    projected: Query<(), With<ProjectingNumber>>,
    mut commands: Commands,
) {
    let source = event.source;
    let value = event.value;
    if projected.get(source).is_err() {
        commands.queue(move |world: &mut World| update(world, source, NumericEdit::Number(value)));
    }
}

enum NumericEdit {
    Slider(f32, bool),
    Number(f64),
}

fn update(world: &mut World, source: Entity, changed: NumericEdit) {
    let Some(binding) = world.get::<Binding>(source).cloned() else {
        return;
    };
    let Some(mut numbers) = world.get_mut::<Numbers>(binding.owner) else {
        return;
    };
    let number = numbers
        .0
        .get_mut(&binding.name)
        .unwrap_or_else(|| panic!("Missing bound number {}", binding.name));
    let (value, interaction) = match changed {
        NumericEdit::Slider(raw, final_value) => (
            number.input.selection_from_widget(raw),
            if final_value {
                ReplyArtifactInteraction::Number
            } else {
                ReplyArtifactInteraction::Drag
            },
        ),
        NumericEdit::Number(value) => (value, ReplyArtifactInteraction::Number),
    };
    if !number.input.contains(value) {
        let previous = number.value;
        let widget_value = number.input.widget_value(previous);
        project(world, source, binding.surface, previous, widget_value);
        return;
    }
    if number.value == value {
        return;
    }
    number.value = value;
    let widget_value = number.input.widget_value(value);
    let scripted = artifact_action::enqueue(
        world,
        binding.owner,
        ReplyArtifactEvent::Change {
            source: binding.id,
            interaction,
            parameter: binding.name.clone(),
            value: ReplyArtifactValue::Number(value),
        },
    );
    let targets: Vec<_> = world
        .query::<(Entity, &Binding)>()
        .iter(world)
        .filter(|(entity, other)| {
            *entity != source
                && other.owner == binding.owner
                && other.name == binding.name
                && (!scripted || !matches!(other.surface, Surface::PreviewText))
        })
        .map(|(entity, other)| (entity, other.surface))
        .collect();
    for (target, surface) in targets {
        project(world, target, surface, value, widget_value);
    }
}

pub(super) fn apply(world: &mut World, owner: Entity, name: &str, value: f64, sync_input: bool) {
    let mut numbers = world
        .get_mut::<Numbers>(owner)
        .unwrap_or_else(|| panic!("Missing numbers for {owner}"));
    let parameter = numbers
        .0
        .get_mut(name)
        .unwrap_or_else(|| panic!("Missing validated number parameter {name}"));
    let widget_value = parameter.input.widget_value(value);
    if sync_input {
        parameter.value = value;
    }
    let targets: Vec<_> = world
        .query::<(Entity, &Binding)>()
        .iter(world)
        .filter(|(_, binding)| {
            binding.owner == owner
                && binding.name == name
                && (sync_input || matches!(binding.surface, Surface::PreviewText))
        })
        .map(|(entity, binding)| (entity, binding.surface))
        .collect();
    for (entity, surface) in targets {
        project(world, entity, surface, value, widget_value);
    }
}

fn project(world: &mut World, entity: Entity, surface: Surface, value: f64, widget_value: f32) {
    match surface {
        Surface::Slider => {
            world.entity_mut(entity).insert(ProjectingNumber);
            WidgetrySliderHeadless::set_value_in_world(world, entity, widget_value).unwrap_or_else(
                |error| panic!("Validated value cannot be set on slider {entity}: {error}"),
            );
            world.entity_mut(entity).remove::<ProjectingNumber>();
        }
        Surface::NumberInput => {
            world.entity_mut(entity).insert(ProjectingNumber);
            WidgetryNumberInputHeadless::<f64>::set_value_in_world(world, entity, value)
                .unwrap_or_else(|error| {
                    panic!("Validated value cannot be set on number input {entity}: {error}")
                });
            world.entity_mut(entity).remove::<ProjectingNumber>();
        }
        Surface::PreviewText => {
            world
                .get_mut::<TextFont>(entity)
                .unwrap_or_else(|| panic!("Missing font for bound text {entity}"))
                .font_size = (value as f32).into();
        }
    }
}

#[cfg(feature = "brp")]
#[derive(serde::Serialize, schemars::JsonSchema)]
struct BindingState {
    entity: u64,
    artifact_root: u64,
    parameter: String,
    surface: &'static str,
    value: f64,
    displayed: f64,
    editor: Option<u64>,
}

#[cfg(feature = "brp")]
fn binding_states(
    In(params): agentelier_ui_runtime::brp::Request,
    world: &mut World,
) -> Result<Vec<BindingState>, agentelier_ui_runtime::brp::BrpError> {
    params?;
    Ok(world
        .query::<(Entity, &Binding)>()
        .iter(world)
        .map(|(entity, binding)| {
            let value = world
                .get::<Numbers>(binding.owner)
                .unwrap_or_else(|| panic!("Missing numbers for artifact {}", binding.owner))
                .get(&binding.name)
                .value;
            let (surface, displayed, editor) =
                match binding.surface {
                    Surface::Slider => (
                        "slider",
                        f64::from(WidgetrySliderHeadless::value(world, entity).unwrap_or_else(
                            |error| panic!("Cannot inspect slider {entity}: {error}"),
                        )),
                        None,
                    ),
                    Surface::NumberInput => (
                        "number_input",
                        WidgetryNumberInputHeadless::<f64>::value(world, entity).unwrap_or_else(
                            |error| panic!("Cannot inspect number input {entity}: {error}"),
                        ),
                        Some(
                            WidgetryNumberInputHeadless::<f64>::editor_entity(world, entity)
                                .unwrap_or_else(|error| {
                                    panic!("Cannot inspect number editor {entity}: {error}")
                                })
                                .to_bits(),
                        ),
                    ),
                    Surface::PreviewText => {
                        let font = world
                            .get::<TextFont>(entity)
                            .unwrap_or_else(|| panic!("Missing font for bound text {entity}"));
                        let bevy::text::FontSize::Px(size) = font.font_size else {
                            panic!("Bound text {entity} must have a font size in logical pixels");
                        };
                        ("preview_text", f64::from(size), None)
                    }
                };
            BindingState {
                entity: entity.to_bits(),
                artifact_root: binding.owner.to_bits(),
                parameter: binding.name.clone(),
                surface,
                value,
                displayed,
                editor,
            }
        })
        .collect())
}

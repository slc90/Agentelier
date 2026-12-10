use crate::{
    artifact_action::{self, ActionTarget},
    artifacts::address_scene,
    transcript,
};
use agentelier_bridge_connection::{
    ReplyArtifactEvent, ReplyArtifactInteraction, ReplyArtifactParameter, ReplyArtifactValue,
};
use agentelier_ui_theme::REPLY_ARTIFACT_GAP;
use bevy::{
    input::{
        ButtonState, InputSystems,
        keyboard::{Key, KeyboardInput, NativeKey},
    },
    input_focus::{InputFocus, InputFocusSystems},
    prelude::*,
    text::{EditableText, EditableTextSystems, FontSource},
    ui::InteractionDisabled,
    window::PrimaryWindow,
};
use bevy_widgetry::text_field::{WidgetryTextField, WidgetryTextFieldHeadless};
use std::collections::BTreeMap;

#[derive(Component)]
pub(super) struct Texts {
    parameters: BTreeMap<String, TextParameter>,
    last_input: Option<Edit>,
    last_submission: Option<Edit>,
}

struct TextParameter {
    label: String,
    value: String,
}

#[derive(Clone)]
#[cfg_attr(feature = "brp", derive(serde::Serialize, schemars::JsonSchema))]
struct Edit {
    control: String,
    parameter: String,
    value: String,
}

#[derive(Component, Clone)]
struct Field {
    owner: Entity,
    parameter: String,
    id: String,
}

#[derive(Component, Clone)]
struct DisplayText {
    owner: Entity,
    parameter: String,
}

#[derive(Message)]
struct SubmitText(Entity);

#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct TextEdits;

impl Texts {
    pub(super) fn new(parameters: &BTreeMap<String, ReplyArtifactParameter>) -> Self {
        let parameters = parameters
            .iter()
            .filter_map(|(name, parameter)| {
                if let ReplyArtifactParameter::Text { label, initial } = parameter {
                    Some((
                        name.clone(),
                        TextParameter {
                            label: label.clone(),
                            value: initial.clone(),
                        },
                    ))
                } else {
                    None
                }
            })
            .collect();
        Self {
            parameters,
            last_input: None,
            last_submission: None,
        }
    }

    fn get(&self, parameter: &str) -> &TextParameter {
        self.parameters
            .get(parameter)
            .unwrap_or_else(|| panic!("Missing validated text parameter {parameter}"))
    }
}

pub(super) fn install(app: &mut App) {
    app.add_message::<SubmitText>()
        .add_systems(
            PreUpdate,
            capture_submit
                .after(InputSystems)
                .before(InputFocusSystems::Dispatch),
        )
        .add_systems(
            PostUpdate,
            (sync_edits, record_submissions)
                .chain()
                .after(EditableTextSystems)
                .in_set(TextEdits),
        );
    #[cfg(feature = "brp")]
    agentelier_ui_runtime::brp::register_method(
        app,
        "chat_reply_text_bindings",
        "Read the fields, rendered text and last local input and submission within reply artifacts.",
        binding_states,
    );
}

pub(super) fn input(
    texts: &Texts,
    owner: Entity,
    parameter: String,
    id: String,
    disabled: bool,
    address: &str,
) -> impl Scene + use<> {
    let text = texts.get(&parameter);
    let label = text.label.clone();
    let value = text.value.clone();
    let action = ActionTarget {
        owner,
        id: id.clone(),
    };
    let binding = Field {
        owner,
        parameter,
        id,
    };
    let disabled = disabled.then_some(bsn! { InteractionDisabled });
    bsn! {
        Node { width: percent(100), min_width: px(0), flex_direction: FlexDirection::Column,
            row_gap: px(REPLY_ARTIFACT_GAP) }
        Children [
            Text(label) @transcript::message_ink()
            --
            Name("ChatReplyTextInput")
            @WidgetryTextField { @value: value }
            Node { width: percent(100), min_width: px(0) }
            @disabled @address_scene(address.to_owned())
            template(move |_| Ok(binding.clone()))
            template(move |_| Ok(action.clone()))
        ]
    }
}

pub(super) fn text(
    texts: &Texts,
    owner: Entity,
    parameter: String,
    font: &Handle<Font>,
    ink: Option<Color>,
    address: &str,
) -> impl Scene + use<> {
    let value = texts.get(&parameter).value.clone();
    let binding = DisplayText { owner, parameter };
    let font = TextFont {
        font: FontSource::Handle(font.clone()),
        ..default()
    };
    bsn! {
        Name("ChatReplyBoundText")
        Text(value) @transcript::message_ink()
        @{ink.map(|color| bsn! { TextColor(color) })}
        TextLayout::linebreak(bevy::text::LineBreak::WordOrCharacter)
        template(move |_| Ok(font.clone()))
        template(move |_| Ok(binding.clone()))
        @address_scene(address.to_owned())
    }
}

fn capture_submit(
    mut events: MessageMutator<KeyboardInput>,
    focus: Res<InputFocus>,
    keys: Res<ButtonInput<KeyCode>>,
    primary: Query<Entity, With<PrimaryWindow>>,
    fields: Query<
        (Entity, &WidgetryTextFieldHeadless),
        (With<Field>, Without<InteractionDisabled>),
    >,
    editors: Query<&EditableText>,
    mut submits: MessageWriter<SubmitText>,
) {
    let (Some(focused), Ok(window)) = (focus.get(), primary.single()) else {
        return;
    };
    let Some((entity, _)) = fields.iter().find(|(_, field)| field.editor == focused) else {
        return;
    };
    let editor = editors
        .get(focused)
        .unwrap_or_else(|error| panic!("Missing text editor {focused}: {error}"));
    if editor.is_composing()
        || keys.any_pressed([
            KeyCode::ShiftLeft,
            KeyCode::ShiftRight,
            KeyCode::ControlLeft,
            KeyCode::ControlRight,
            KeyCode::AltLeft,
            KeyCode::AltRight,
            KeyCode::SuperLeft,
            KeyCode::SuperRight,
        ])
    {
        return;
    }
    for event in events.read() {
        if event.window == window && matches!(event.key_code, KeyCode::Enter | KeyCode::NumpadEnter)
        {
            event.logical_key = Key::Unidentified(NativeKey::Unidentified);
            event.text = None;
            if event.state == ButtonState::Pressed && !event.repeat {
                submits.write(SubmitText(entity));
            }
        }
    }
}

fn sync_edits(world: &mut World) {
    let edits: Vec<_> = world
        .query::<(Entity, &Field, &WidgetryTextFieldHeadless)>()
        .iter(world)
        .filter_map(|(entity, binding, field)| {
            let editor = world
                .entity(field.editor)
                .get_ref::<EditableText>()
                .unwrap_or_else(|| panic!("Missing editor for text input {entity}"));
            let value = editor.value();
            let saved = world
                .get::<Texts>(binding.owner)
                .unwrap_or_else(|| panic!("Missing text parameters for {}", binding.owner))
                .get(&binding.parameter);
            (editor.is_changed() && !editor.is_composing() && value != saved.value.as_str()).then(
                || {
                    (
                        binding.owner,
                        Edit {
                            control: binding.id.clone(),
                            parameter: binding.parameter.clone(),
                            value: value.to_string(),
                        },
                    )
                },
            )
        })
        .collect();
    for (owner, edit) in edits {
        let mut texts = world
            .get_mut::<Texts>(owner)
            .unwrap_or_else(|| panic!("Missing text parameters for {owner}"));
        texts
            .parameters
            .get_mut(&edit.parameter)
            .unwrap_or_else(|| panic!("Missing text parameter {}", edit.parameter))
            .value
            .clone_from(&edit.value);
        texts.last_input = Some(edit.clone());
        let scripted = artifact_action::enqueue(
            world,
            owner,
            ReplyArtifactEvent::Change {
                source: edit.control.clone(),
                interaction: ReplyArtifactInteraction::Text,
                parameter: edit.parameter.clone(),
                value: ReplyArtifactValue::Text(edit.value.clone()),
            },
        );
        project_fields(
            world,
            owner,
            &edit.parameter,
            &edit.value,
            Some(&edit.control),
        );
        if !scripted {
            project_text(world, owner, &edit.parameter, &edit.value);
        }
    }
}

fn record_submissions(
    mut submitted: MessageReader<SubmitText>,
    fields: Query<&Field, Without<InteractionDisabled>>,
    mut states: Query<&mut Texts>,
    mut commands: Commands,
) {
    for SubmitText(entity) in submitted.read() {
        let Ok(field) = fields.get(*entity) else {
            continue;
        };
        let mut texts = states
            .get_mut(field.owner)
            .unwrap_or_else(|error| panic!("Missing text parameters for {}: {error}", field.owner));
        let edit = Edit {
            control: field.id.clone(),
            parameter: field.parameter.clone(),
            value: texts.get(&field.parameter).value.clone(),
        };
        texts.last_submission = Some(edit.clone());
        let owner = field.owner;
        commands.queue(move |world: &mut World| {
            artifact_action::enqueue(
                world,
                owner,
                ReplyArtifactEvent::Submit {
                    source: edit.control,
                    parameter: edit.parameter,
                    value: edit.value,
                },
            );
        });
    }
}

pub(super) fn apply(
    world: &mut World,
    owner: Entity,
    name: &str,
    value: &str,
    sync_input: bool,
) -> bool {
    let mut texts = world
        .get_mut::<Texts>(owner)
        .unwrap_or_else(|| panic!("Missing text parameters for {owner}"));
    let Some(parameter) = texts.parameters.get_mut(name) else {
        return false;
    };
    if sync_input {
        value.clone_into(&mut parameter.value);
        project_fields(world, owner, name, value, None);
    }
    project_text(world, owner, name, value);
    true
}

fn project_fields(world: &mut World, owner: Entity, name: &str, value: &str, source: Option<&str>) {
    let fields: Vec<_> = world
        .query::<(Entity, &Field)>()
        .iter(world)
        .filter(|(_, field)| {
            Some(field.id.as_str()) != source && field.owner == owner && field.parameter == name
        })
        .map(|(entity, _)| entity)
        .collect();
    for field in fields {
        WidgetryTextFieldHeadless::set_text_in_world(world, field, value)
            .unwrap_or_else(|error| panic!("Cannot synchronize text field {field}: {error}"));
    }
}

fn project_text(world: &mut World, owner: Entity, name: &str, value: &str) {
    for (display, mut text) in world.query::<(&DisplayText, &mut Text)>().iter_mut(world) {
        if display.owner == owner && display.parameter == name {
            value.clone_into(&mut text.0);
        }
    }
}

#[cfg(feature = "brp")]
#[derive(serde::Serialize, schemars::JsonSchema)]
struct BindingState {
    entity: u64,
    artifact_root: u64,
    parameter: String,
    value: String,
    displayed: String,
    control: Option<String>,
    editor: Option<u64>,
    caret_byte: Option<usize>,
    disabled: bool,
    input: Option<Edit>,
    submitted: Option<Edit>,
}

#[cfg(feature = "brp")]
fn binding_states(
    In(params): agentelier_ui_runtime::brp::Request,
    world: &mut World,
) -> Result<Vec<BindingState>, agentelier_ui_runtime::brp::BrpError> {
    params?;
    let state = |world: &World, entity: Entity, owner: Entity, parameter: &str| {
        let texts = world
            .get::<Texts>(owner)
            .unwrap_or_else(|| panic!("Missing text parameters for {owner}"));
        BindingState {
            entity: entity.to_bits(),
            artifact_root: owner.to_bits(),
            parameter: parameter.to_owned(),
            value: texts.get(parameter).value.clone(),
            displayed: String::new(),
            control: None,
            editor: None,
            caret_byte: None,
            disabled: world.get::<InteractionDisabled>(entity).is_some(),
            input: texts.last_input.clone(),
            submitted: texts.last_submission.clone(),
        }
    };
    let mut result: Vec<_> = world
        .query::<(Entity, &Field, &WidgetryTextFieldHeadless)>()
        .iter(world)
        .map(|(entity, field, widget)| {
            let editor = world
                .get::<EditableText>(widget.editor)
                .unwrap_or_else(|| panic!("Missing editor for {entity}"));
            let mut view = state(world, entity, field.owner, &field.parameter);
            view.displayed = editor.value().to_string();
            view.control = Some(field.id.clone());
            view.editor = Some(widget.editor.to_bits());
            view.caret_byte = Some(editor.editor().raw_selection().focus().index());
            view
        })
        .collect();
    result.extend(
        world
            .query::<(Entity, &DisplayText, &Text)>()
            .iter(world)
            .map(|(entity, binding, text)| {
                let mut view = state(world, entity, binding.owner, &binding.parameter);
                view.displayed = text.0.clone();
                view
            }),
    );
    Ok(result)
}

use crate::transcript;
use agentelier_bridge_connection::{
    ArtifactId, SessionId, SliderDefinition, SliderScript, SliderVersion,
};
use agentelier_ui_agent_host::{InteractiveArtifactRoot, MountedSlider};
use agentelier_ui_chat_session::address_scene;
use agentelier_ui_chat_session::{Chat, Records, SliderValueWrites};
use bevy::{
    input_focus::tab_navigation::TabIndex,
    prelude::*,
    tasks::{AsyncComputeTaskPool, IoTaskPool, Task, futures::check_ready},
    ui_widgets::ValueChange,
    window::RequestRedraw,
};
use bevy_widgetry::{scene::WidgetrySceneCommandsExt, slider::WidgetrySlider};
use std::{collections::VecDeque, sync::Arc};

#[cfg(feature = "brp")]
use {bevy::ui::Pressed, bevy_widgetry::slider::WidgetrySliderLinear};

const MAX_WIDTH: f32 = 360.0;
const ERROR_COLOR: Color = Color::srgb_u8(0x93, 0x37, 0x32);

#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct SliderReference {
    pub session: SessionId,
    pub artifact: ArtifactId,
    pub version: u32,
}

#[derive(Component)]
struct SliderLoading(Task<Result<PreparedSlider, String>>);

struct PreparedSlider {
    definition: SliderDefinition,
    value: f64,
    result: String,
    script: SliderScript,
}

#[derive(Component, Clone)]
struct SliderRun {
    script: Arc<SliderScript>,
    result: Entity,
    error: Entity,
}

#[derive(Component, Clone, Default)]
struct SliderQueue(VecDeque<f64>);

#[derive(Component)]
struct SliderCalculation(Task<(f64, Result<String, String>)>);

#[derive(Component, FromTemplate)]
struct SliderValueLabel(Entity);

pub(super) fn install(app: &mut App) {
    app.add_systems(
        Update,
        (start, finish, complete_calculations, dispatch_calculations)
            .chain()
            .after(transcript::show_progress),
    );
    #[cfg(feature = "brp")]
    agentelier_ui_runtime::brp::register_method(
        app,
        "chat_artifact_sliders",
        "Read the controls, displayed results, current input and valid values in the transcript.",
        slider_states,
    );
}

pub(super) fn scene(reference: SliderReference, address: String) -> impl Scene {
    let address = format!("{}/{}/{address}", reference.session, reference.artifact);
    let result_address = format!("{address}/result");
    bsn! {
        Name("ChatArtifactSlider")
        InteractiveArtifactRoot
        template(move |_| Ok(reference))
        SliderContent { entity: #SliderContent, result: #SliderResult, error: #SliderError }
        @address_scene(address)
        Node { width: percent(100), max_width: px(MAX_WIDTH), min_width: px(0),
            flex_direction: FlexDirection::Column, align_self: AlignSelf::Start }
        Children [
            #SliderContent Name("ChatArtifactSliderContent")
            Node { width: percent(100), min_width: px(0), flex_direction: FlexDirection::Column, row_gap: px(4) }
            Children [
                #SliderResult @result_scene("正在加载滑块…".to_owned(), result_address)--
                #SliderError Text("") TextColor(ERROR_COLOR)
                TextLayout::linebreak(bevy::text::LineBreak::WordOrCharacter)
                Node { display: Display::None, width: percent(100), min_width: px(0) }
            ]
        ]
    }
}

#[derive(Component, FromTemplate)]
struct SliderContent {
    entity: Entity,
    result: Entity,
    error: Entity,
}

fn start(
    added: Query<(Entity, &SliderReference), Added<SliderReference>>,
    records: Res<Records>,
    mut commands: Commands,
) {
    for (entity, &reference) in &added {
        let store = Arc::clone(records.sessions());
        let task = IoTaskPool::get().spawn(async move {
            let loaded = store
                .load_slider(reference.session, reference.artifact)
                .map_err(|error| error.to_string())?
                .ok_or_else(|| "找不到已交付的滑块定义".to_owned())?;
            if loaded.artifact.version != reference.version {
                return Err("滑块定义已更新，正在等待会话刷新".to_owned());
            }
            let value = loaded
                .artifact
                .saved_value
                .unwrap_or(loaded.definition.input.initial);
            let script = SliderScript::compile(loaded.definition.input.clone(), &loaded.source)
                .map_err(|error| error.to_string())?;
            let result = script.evaluate(value).map_err(|error| error.to_string())?;
            Ok(PreparedSlider {
                definition: loaded.definition,
                value,
                result,
                script,
            })
        });
        commands.entity(entity).insert(SliderLoading(task));
    }
}

fn finish(
    mut loading: Query<(Entity, &SliderReference, &SliderContent, &mut SliderLoading)>,
    mut labels: Query<&mut Text>,
    mut commands: Commands,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    for (entity, &reference, content, mut task) in &mut loading {
        redraw.write(RequestRedraw);
        let Some(result) = check_ready(&mut task.0) else {
            continue;
        };
        let mut label = labels
            .get_mut(content.result)
            .unwrap_or_else(|error| panic!("Missing slider result: {error}"));
        match result {
            Ok(ready) => {
                label.0 = ready.result;
                let run = SliderRun {
                    script: Arc::new(ready.script),
                    result: content.result,
                    error: content.error,
                };
                let mounted = MountedSlider {
                    key: SliderVersion {
                        session: reference.session,
                        artifact: reference.artifact,
                        version: reference.version,
                    },
                    selected_value: ready.value,
                    effective_value: ready.value,
                };
                let control = commands
                    .spawn_scene_with_error_handler(control(ready.definition, run, mounted))
                    .id();
                commands
                    .entity(content.entity)
                    .insert_children(0, &[control]);
            }
            Err(error) => label.0 = format!("滑块无法显示：{error}"),
        }
        commands.entity(entity).remove::<SliderLoading>();
    }
}

fn result_scene(result: String, address: String) -> impl Scene {
    bsn! {
        Name("ChatArtifactSliderResult") Text(result) @agentelier_markdown::message_ink()
        @address_scene(address)
        TextLayout::linebreak(bevy::text::LineBreak::WordOrCharacter)
        Node { width: percent(100), min_width: px(0) }
    }
}

fn control(definition: SliderDefinition, run: SliderRun, mounted: MountedSlider) -> impl Scene {
    let value = mounted.selected_value;
    let input = definition.input;
    let value_text = value.to_string();
    let label = input.label;
    let min = input.min as f32;
    let max = input.max as f32;
    let step = input.step as f32;
    bsn! {
        Node { width: percent(100), min_width: px(0), flex_direction: FlexDirection::Column }
        Children [
            Node { width: percent(100), min_width: px(0), justify_content: JustifyContent::SpaceBetween, column_gap: px(8) }
            Children [
                Text(label) @agentelier_markdown::message_ink()
                TextLayout::linebreak(bevy::text::LineBreak::WordOrCharacter)
                Node { min_width: px(0), flex_grow: 1.0 }--
                #SliderValue Name("ChatArtifactSliderValue") Text(value_text) @agentelier_markdown::message_ink()
            ]--
            Name("ChatArtifactSliderInput")
            template(|_| Ok(SliderQueue::default()))
            @WidgetrySlider { @min: min, @max: max, @step: {Some(step)}, @value: {Some(value as f32)} }
            Node { width: percent(100) }
            SliderValueLabel(#SliderValue)
            template(move |_| Ok(run.clone()))
            template(move |_| Ok(mounted))
            TabIndex(0)
            on(change_value)
        ]
    }
}

fn change_value(
    event: On<ValueChange<f32>>,
    chat: Res<Chat>,
    mut sliders: Query<(
        &SliderRun,
        &mut MountedSlider,
        &SliderValueLabel,
        &mut SliderQueue,
    )>,
    mut texts: Query<&mut Text>,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    let (run, mut mounted, value_label, mut queue) = sliders
        .get_mut(event.source)
        .unwrap_or_else(|error| panic!("Missing active slider: {error}"));
    if !is_current(&chat, mounted.key) {
        return;
    }
    let input = run.script.input();
    let value = input.selection_from_widget(event.value);
    if mounted.selected_value == value {
        return;
    }
    mounted.selected_value = value;
    texts
        .get_mut(value_label.0)
        .unwrap_or_else(|error| panic!("Missing slider value: {error}"))
        .0 = value.to_string();
    queue.0.push_back(value);
    redraw.write(RequestRedraw);
}

fn is_current(chat: &Chat, key: SliderVersion) -> bool {
    chat.session()
        .filter(|session| session.id == key.session)
        .and_then(|session| session.slider(key.artifact))
        .is_some_and(|artifact| artifact.version == key.version)
}

fn dispatch_calculations(
    chat: Res<Chat>,
    mut sliders: Query<
        (Entity, &SliderRun, &MountedSlider, &mut SliderQueue),
        Without<SliderCalculation>,
    >,
    mut commands: Commands,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    for (entity, run, mounted, mut queue) in &mut sliders {
        if is_current(&chat, mounted.key)
            && let Some(value) = queue.0.pop_front()
        {
            let script = Arc::clone(&run.script);
            let task = AsyncComputeTaskPool::get().spawn(async move {
                (
                    value,
                    script.evaluate(value).map_err(|error| error.to_string()),
                )
            });
            commands.entity(entity).insert(SliderCalculation(task));
            redraw.write(RequestRedraw);
        }
    }
}

fn complete_calculations(
    chat: Res<Chat>,
    mut sliders: Query<(
        Entity,
        &SliderRun,
        &mut MountedSlider,
        &mut SliderCalculation,
    )>,
    mut texts: Query<&mut Text>,
    mut nodes: Query<&mut Node>,
    mut writes: ResMut<SliderValueWrites>,
    mut commands: Commands,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    for (entity, run, mut mounted, mut task) in &mut sliders {
        if !is_current(&chat, mounted.key) {
            commands.entity(entity).remove::<SliderCalculation>();
            continue;
        }
        redraw.write(RequestRedraw);
        let Some((value, completed)) = check_ready(&mut task.0) else {
            continue;
        };
        let [mut result, mut error] = texts
            .get_many_mut([run.result, run.error])
            .unwrap_or_else(|error| panic!("Missing slider result: {error}"));
        let mut error_node = nodes
            .get_mut(run.error)
            .unwrap_or_else(|error| panic!("Missing slider error node: {error}"));
        match completed {
            Ok(text) => {
                result.0 = text;
                error.0.clear();
                error_node.display = Display::None;
                if mounted.effective_value != value {
                    mounted.effective_value = value;
                    writes.schedule(mounted.key, value);
                }
            }
            Err(reason) => {
                error.0 = reason;
                error_node.display = Display::Flex;
            }
        }
        commands.entity(entity).remove::<SliderCalculation>();
    }
}

#[cfg(feature = "brp")]
#[derive(serde::Serialize, schemars::JsonSchema)]
struct SliderState {
    input: u64,
    track: u64,
    thumb: u64,
    result: u64,
    session: String,
    artifact: String,
    version: u32,
    selected_value: f64,
    effective_value: f64,
    text: String,
    error: String,
    pressed: bool,
    queued: usize,
    running: bool,
}

#[cfg(feature = "brp")]
fn slider_states(
    In(params): agentelier_ui_runtime::brp::Request,
    sliders: Query<(
        Entity,
        &SliderRun,
        &WidgetrySliderLinear,
        &MountedSlider,
        Has<Pressed>,
        &SliderQueue,
        Has<SliderCalculation>,
    )>,
    labels: Query<&Text>,
) -> Result<Vec<SliderState>, agentelier_ui_runtime::brp::BrpError> {
    params?;
    Ok(sliders
        .iter()
        .map(|(entity, run, linear, mounted, pressed, queue, running)| {
            let text = |entity| {
                labels
                    .get(entity)
                    .unwrap_or_else(|error| panic!("Missing slider text: {error}"))
                    .0
                    .clone()
            };
            SliderState {
                input: entity.to_bits(),
                track: linear.track.to_bits(),
                thumb: linear.thumb.to_bits(),
                result: run.result.to_bits(),
                session: mounted.key.session.to_string(),
                artifact: mounted.key.artifact.to_string(),
                version: mounted.key.version,
                selected_value: mounted.selected_value,
                effective_value: mounted.effective_value,
                text: text(run.result),
                error: text(run.error),
                pressed,
                queued: queue.0.len(),
                running,
            }
        })
        .collect())
}

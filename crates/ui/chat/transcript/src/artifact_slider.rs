use crate::{artifacts::address_scene, transcript};
use agentelier_bridge_connection::{
    ArtifactId, SessionId, SliderDefinition, SliderScript, SliderTick, SliderVersion,
};
use agentelier_ui_agent_host::{InteractiveArtifactRoot, MountedSlider};
use agentelier_ui_chat_session::{Chat, Records, SliderValueWrites};
use bevy::{
    input_focus::{InputFocus, InputFocusVisible, tab_navigation::TabIndex},
    prelude::*,
    tasks::{IoTaskPool, Task, futures::check_ready},
    ui::{Pressed, UiTransform, Val2},
    ui_widgets::ValueChange,
    window::RequestRedraw,
};
use bevy_widgetry::{
    scene::WidgetrySceneCommandsExt,
    slider::{WidgetrySliderHeadless, WidgetrySliderLinear, WidgetrySliderOrientation},
};
use std::sync::Arc;

const MAX_WIDTH: f32 = 360.0;
const MIN_TRACK_HIT_HEIGHT: f32 = 24.0;
const THUMB_BORDER: f32 = 1.0;
const DRAG_BORDER: f32 = 2.0;
const FOCUS_GAP: f32 = 3.0;
const FOCUS_RING: Color = Color::srgb_u8(0x74, 0xDE, 0xAF);
const ERROR_COLOR: Color = Color::srgb_u8(0x93, 0x37, 0x32);
const MAJOR_TICK_HEIGHT: f32 = 7.0;
const MINOR_TICK_HEIGHT: f32 = 4.0;
const TICK_LABEL_SIZE: f32 = 11.0;
const TICK_COLOR: Color = Color::srgb_u8(0x56, 0x62, 0x5C);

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

#[derive(Component, FromTemplate)]
struct SliderParts {
    value: Entity,
    fill: Entity,
    thumb: Entity,
}

pub(super) fn install(app: &mut App) {
    app.add_systems(
        Update,
        (start, finish).chain().after(transcript::show_progress),
    );
    app.add_systems(
        PostUpdate,
        sync_indicator.before(bevy::ui::UiSystems::Content),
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
        Name("ChatArtifactSliderResult") Text(result) @transcript::message_ink()
        @address_scene(address)
        TextLayout::linebreak(bevy::text::LineBreak::WordOrCharacter)
        Node { width: percent(100), min_width: px(0) }
    }
}

fn ratio(value: f64, min: f64, max: f64) -> f32 {
    ((value - min) / (max - min)) as f32 * 100.0
}

fn color(value: &str) -> Color {
    Srgba::hex(value)
        .unwrap_or_else(|error| panic!("Validated slider color {value}: {error}"))
        .into()
}

fn control(definition: SliderDefinition, run: SliderRun, mounted: MountedSlider) -> impl Scene {
    let value = mounted.selected_value;
    let SliderDefinition { input, appearance } = definition;
    let value_text = value.to_string();
    let position = ratio(value, input.min, input.max);
    let label = input.label;
    let min = input.min as f32;
    let max = input.max as f32;
    let step = input.step as f32;
    let track_height = appearance.track_height;
    let diameter = appearance.thumb_size;
    let inset = diameter / 2.0;
    let hit_height = MIN_TRACK_HIT_HEIGHT.max(diameter).max(track_height);
    let track_color = color(&appearance.remaining_color);
    let fill_color = color(&appearance.fill_color);
    let thumb_color = color(&appearance.thumb_color);
    let border_color = color(&appearance.thumb_border_color);
    let ticks = appearance
        .ticks
        .into_iter()
        .map(|tick| {
            let position = ratio(tick.value(), input.min, input.max);
            tick_scene(tick, position)
        })
        .collect::<Vec<_>>();
    let show_ticks = if ticks.is_empty() {
        Display::None
    } else {
        Display::Flex
    };
    bsn! {
        Node { width: percent(100), min_width: px(0), flex_direction: FlexDirection::Column }
        Children [
            Node { width: percent(100), min_width: px(0), justify_content: JustifyContent::SpaceBetween, column_gap: px(8) }
            Children [
                Text(label) @transcript::message_ink()
                TextLayout::linebreak(bevy::text::LineBreak::WordOrCharacter)
                Node { min_width: px(0), flex_grow: 1.0 }--
                #SliderValue Name("ChatArtifactSliderValue") Text(value_text) @transcript::message_ink()
            ]--
            Name("ChatArtifactSliderInput")
            @WidgetrySliderHeadless { @min: min, @max: max, @step: {Some(step)}, @value: {Some(value as f32)} }
            WidgetrySliderLinear { track: #SliderTrack, thumb: #SliderThumb, orientation: WidgetrySliderOrientation::Horizontal }
            SliderParts { value: #SliderValue, fill: #SliderFill, thumb: #SliderThumb }
            template(move |_| Ok(run.clone()))
            template(move |_| Ok(mounted))
            TabIndex(0)
            on(change_value)
            Node { width: percent(100), height: px(hit_height), align_items: AlignItems::Center,
                padding: {UiRect::horizontal(px(inset))} }
            Children [
                #SliderTrack Name("ChatArtifactSliderTrack") Pickable::IGNORE
                Node { width: percent(100), height: px(track_height), border_radius: BorderRadius::MAX }
                BackgroundColor(track_color)
                Children [
                    #SliderFill Name("ChatArtifactSliderFill") Pickable::IGNORE
                    Node { position_type: PositionType::Absolute, width: percent(position), height: percent(100), border_radius: BorderRadius::MAX }
                    BackgroundColor(fill_color)--
                    #SliderThumb Name("ChatArtifactSliderThumb") Pickable::IGNORE
                    Node { position_type: PositionType::Absolute, width: px(diameter), height: px(diameter),
                        left: percent(position), top: percent(50), border: UiRect::all(px(THUMB_BORDER)), border_radius: BorderRadius::MAX }
                    UiTransform { translation: {Val2::percent(-50, -50)} }
                    BackgroundColor(thumb_color) template(move |_| Ok(BorderColor::all(border_color)))
                    Outline { width: px(1), offset: px(FOCUS_GAP), color: Color::NONE }
                ]
            ]--
            Node { display: show_ticks, width: percent(100), padding: {UiRect::horizontal(px(inset))} }
            Children [
                Node { width: percent(100), height: px(24) }
                Children [{ticks}]
            ]
        ]
    }
}

fn tick_scene(tick: SliderTick, position: f32) -> impl Scene {
    let (height, label) = match tick {
        SliderTick::Major { label, .. } => (MAJOR_TICK_HEIGHT, Some(label)),
        SliderTick::Minor { .. } => (MINOR_TICK_HEIGHT, None),
    };
    let text = label.map(|label| {
        bsn! {
            Text(label) TextColor(TICK_COLOR) TextFont { font_size: TICK_LABEL_SIZE }
            TextLayout::linebreak(bevy::text::LineBreak::NoWrap)
        }
    });
    bsn! {
        Name("ChatArtifactSliderTick") Pickable::IGNORE
        Node { position_type: PositionType::Absolute, left: percent(position), width: px(0),
            align_items: AlignItems::Center, flex_direction: FlexDirection::Column, row_gap: px(1) }
        Children [Node { width: px(1), height: px(height) } BackgroundColor(TICK_COLOR)-- @{text}]
    }
}

fn change_value(
    event: On<ValueChange<f32>>,
    chat: Res<Chat>,
    mut sliders: Query<(&SliderRun, &mut MountedSlider, &SliderParts)>,
    mut texts: Query<&mut Text>,
    mut nodes: Query<&mut Node>,
    mut writes: ResMut<SliderValueWrites>,
) {
    let (run, mut mounted, parts) = sliders
        .get_mut(event.source)
        .unwrap_or_else(|error| panic!("Missing active slider: {error}"));
    let current = chat
        .session()
        .filter(|session| session.id == mounted.key.session)
        .and_then(|session| session.slider(mounted.key.artifact));
    if current.is_none_or(|artifact| artifact.version != mounted.key.version) {
        return;
    }
    let input = run.script.input();
    let value = input.selection_from_widget(event.value);
    let position = ratio(value, input.min, input.max);
    if mounted.selected_value == value {
        return;
    }
    mounted.selected_value = value;
    let [mut number, mut result, mut error] = texts
        .get_many_mut([parts.value, run.result, run.error])
        .unwrap_or_else(|error| panic!("Missing slider text: {error}"));
    number.0 = value.to_string();
    let [mut fill, mut thumb, mut error_node] = nodes
        .get_many_mut([parts.fill, parts.thumb, run.error])
        .unwrap_or_else(|error| panic!("Missing slider node: {error}"));
    fill.width = percent(position);
    thumb.left = percent(position);
    match run.script.evaluate(value) {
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
            error.0 = reason.to_string();
            error_node.display = Display::Flex;
        }
    }
}

fn sync_indicator(
    focus: Res<InputFocus>,
    visible: Res<InputFocusVisible>,
    controls: Query<(Entity, &SliderParts, Has<Pressed>)>,
    mut thumbs: Query<(&mut Node, &mut Outline)>,
) {
    for (entity, parts, pressed) in &controls {
        let (mut thumb, mut outline) = thumbs
            .get_mut(parts.thumb)
            .unwrap_or_else(|error| panic!("Missing slider thumb: {error}"));
        let border = if pressed { DRAG_BORDER } else { THUMB_BORDER };
        thumb
            .reborrow()
            .map_unchanged(|node| &mut node.border)
            .set_if_neq(UiRect::all(px(border)));
        let color = if visible.0 && focus.get() == Some(entity) {
            FOCUS_RING
        } else {
            Color::NONE
        };
        outline
            .reborrow()
            .map_unchanged(|outline| &mut outline.color)
            .set_if_neq(color);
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
    )>,
    labels: Query<&Text>,
) -> Result<Vec<SliderState>, agentelier_ui_runtime::brp::BrpError> {
    params?;
    Ok(sliders
        .iter()
        .map(|(entity, run, linear, mounted, pressed)| {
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
            }
        })
        .collect())
}

use crate::{artifacts::address_scene, transcript};
use agentelier_bridge_connection::{
    ArtifactId, SessionId, SliderDefinition, SliderScript, SliderTick,
};
use agentelier_ui_chat_session::Records;
use bevy::{
    prelude::*,
    tasks::{IoTaskPool, Task, futures::check_ready},
    ui::{UiTransform, Val2},
    window::RequestRedraw,
};
use bevy_widgetry::{scene::WidgetrySceneCommandsExt, slider::WidgetrySliderHeadless};
use std::sync::Arc;

const MAX_WIDTH: f32 = 360.0;
const MIN_TRACK_HIT_HEIGHT: f32 = 24.0;
const THUMB_BORDER: f32 = 1.0;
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
}

pub(super) fn install(app: &mut App) {
    app.add_systems(
        Update,
        (start, finish).chain().after(transcript::show_progress),
    );
}

pub(super) fn scene(reference: SliderReference, address: String) -> impl Scene {
    let address = format!("{}/{}/{address}", reference.session, reference.artifact);
    let result_address = format!("{address}/result");
    bsn! {
        Name("ChatArtifactSlider")
        template(move |_| Ok(reference))
        SliderContent { entity: #SliderContent }
        @address_scene(address)
        Node { width: percent(100), max_width: px(MAX_WIDTH), min_width: px(0),
            flex_direction: FlexDirection::Column, align_self: AlignSelf::Start }
        Children [
            #SliderContent Name("ChatArtifactSliderContent")
            Node { width: percent(100), min_width: px(0), flex_direction: FlexDirection::Column, row_gap: px(4) }
            Children [@result_scene("正在加载滑块…".to_owned(), result_address)]
        ]
    }
}

#[derive(Component, FromTemplate)]
struct SliderContent {
    entity: Entity,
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
            let value = loaded.definition.input.initial;
            let script = SliderScript::compile(loaded.definition.input.clone(), &loaded.source)
                .map_err(|error| error.to_string())?;
            let result = script.evaluate(value).map_err(|error| error.to_string())?;
            Ok(PreparedSlider {
                definition: loaded.definition,
                value,
                result,
            })
        });
        commands.entity(entity).insert(SliderLoading(task));
    }
}

fn finish(
    mut loading: Query<(Entity, &SliderContent, &mut SliderLoading)>,
    contents: Query<&Children>,
    mut labels: Query<&mut Text>,
    mut commands: Commands,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    for (entity, content, mut task) in &mut loading {
        redraw.write(RequestRedraw);
        let Some(result) = check_ready(&mut task.0) else {
            continue;
        };
        let result_entity = contents
            .get(content.entity)
            .unwrap_or_else(|error| panic!("Missing slider content: {error}"))[0];
        let mut label = labels
            .get_mut(result_entity)
            .unwrap_or_else(|error| panic!("Missing slider result: {error}"));
        match result {
            Ok(ready) => {
                label.0 = ready.result;
                let control = commands
                    .spawn_scene_with_error_handler(control(ready.definition, ready.value))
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

fn control(definition: SliderDefinition, value: f64) -> impl Scene {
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
                Name("ChatArtifactSliderValue") Text(value_text) @transcript::message_ink()
            ]--
            Name("ChatArtifactSliderInput")
            @WidgetrySliderHeadless { @min: min, @max: max, @step: {Some(step)}, @value: {Some(value as f32)} }
            Node { width: percent(100), height: px(hit_height), align_items: AlignItems::Center,
                padding: {UiRect::horizontal(px(inset))} }
            Children [
                Name("ChatArtifactSliderTrack") Pickable::IGNORE
                Node { width: percent(100), height: px(track_height), border_radius: BorderRadius::MAX }
                BackgroundColor(track_color)
                Children [
                    Name("ChatArtifactSliderFill") Pickable::IGNORE
                    Node { position_type: PositionType::Absolute, width: percent(position), height: percent(100), border_radius: BorderRadius::MAX }
                    BackgroundColor(fill_color)--
                    Name("ChatArtifactSliderThumb") Pickable::IGNORE
                    Node { position_type: PositionType::Absolute, width: px(diameter), height: px(diameter),
                        left: percent(position), top: percent(50), border: UiRect::all(px(THUMB_BORDER)), border_radius: BorderRadius::MAX }
                    UiTransform { translation: {Val2::percent(-50, -50)} }
                    BackgroundColor(thumb_color) template(move |_| Ok(BorderColor::all(border_color)))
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

use crate::composer::{Composer, composer_entity};
use agentelier_bridge_connection::is_skill_name_character;
use agentelier_ui_agent_host::AgentHost;
use agentelier_ui_theme::{DIVIDER, SIDEBAR, WORKSPACE};
use bevy::{
    input::{
        ButtonState,
        keyboard::{Key, KeyboardInput, NativeKey, NativeKeyCode},
    },
    input_focus::{AcquireFocus, InputFocus},
    picking::pointer::PointerButton,
    prelude::*,
    text::{EditableText, FontCx, LayoutCx, LineBreak},
};
use bevy_widgetry::{
    scene::WidgetrySceneCommandsExt,
    scroll_area::{WidgetryScrollArea, WidgetryScrollIntoView},
    text::WidgetryText,
    text_field::WidgetryTextFieldHeadless,
};
use std::ops::Range;

const ROW_HEIGHT: f32 = 30.0;
const ROW_GAP: f32 = 2.0;
const VISIBLE_ROWS: usize = 5;
const POPUP_PADDING: f32 = 4.0;
const POPUP_BORDER: f32 = 1.0;
const HIGHLIGHT: Color = Color::srgb_u8(0x4C, 0x65, 0x57);

#[derive(Resource, Default)]
pub(crate) struct SkillCompletion {
    query: Option<SkillQuery>,
    names: Vec<String>,
    selected: usize,
}

#[derive(Clone, PartialEq, Eq)]
struct SkillQuery {
    range: Range<usize>,
    prefix: String,
}

#[derive(Component, Default)]
struct Popup {
    names: Vec<String>,
}

#[derive(Component)]
struct Rows;

#[derive(Component)]
struct Candidate {
    index: usize,
    name: String,
}

pub(super) fn install(app: &mut App) {
    app.init_resource::<SkillCompletion>()
        .add_systems(Update, (update_query, sync_popup, highlight).chain());
}

impl SkillCompletion {
    pub(crate) fn shortcut(&mut self, event: &mut KeyboardInput, commands: &mut Commands) -> bool {
        let key = event.key_code;
        if self.names.is_empty()
            || !matches!(
                key,
                KeyCode::ArrowUp
                    | KeyCode::ArrowDown
                    | KeyCode::Escape
                    | KeyCode::Tab
                    | KeyCode::Enter
                    | KeyCode::NumpadEnter
            )
        {
            return false;
        }
        // Tab navigation reads the physical key even when the logical key is cleared.
        event.key_code = KeyCode::Unidentified(NativeKeyCode::Unidentified);
        event.logical_key = Key::Unidentified(NativeKey::Unidentified);
        event.text = None;
        if event.state == ButtonState::Pressed {
            match key {
                KeyCode::ArrowUp => self.selected = self.selected.saturating_sub(1),
                KeyCode::ArrowDown => self.selected = (self.selected + 1).min(self.names.len() - 1),
                KeyCode::Escape => self.names.clear(),
                KeyCode::Tab | KeyCode::Enter | KeyCode::NumpadEnter if !event.repeat => {
                    let name = self.names[self.selected].clone();
                    commands.queue(move |world: &mut World| confirm(world, &name));
                }
                _ => {}
            }
        }
        true
    }

    #[cfg(feature = "brp")]
    pub(super) fn choices(&self) -> Option<(&str, &[String], &str)> {
        Some((
            &self.query.as_ref()?.prefix,
            &self.names,
            self.names.get(self.selected)?,
        ))
    }
}

fn query_at(text: &str, caret: usize) -> Option<SkillQuery> {
    let (offset, marker) = text[..caret]
        .char_indices()
        .rev()
        .find(|&(_, ch)| !is_skill_name_character(ch))?;
    if marker != '$'
        || text.as_bytes()[..offset]
            .iter()
            .rev()
            .take_while(|&&byte| byte == b'\\')
            .count()
            % 2
            != 0
    {
        return None;
    }
    let suffix = &text[caret..];
    let end = caret
        + suffix
            .find(|ch| !is_skill_name_character(ch))
            .unwrap_or(suffix.len());
    Some(SkillQuery {
        range: offset..end,
        prefix: text[offset + 1..caret].to_owned(),
    })
}

fn editor_query(editor: &EditableText) -> Option<SkillQuery> {
    let selection = editor.editor().raw_selection();
    if editor.is_composing() || !selection.text_range().is_empty() {
        return None;
    }
    query_at(&editor.value().to_string(), selection.focus().index())
}

fn update_query(
    fields: Query<&WidgetryTextFieldHeadless, With<Composer>>,
    editors: Query<&EditableText>,
    focus: Res<InputFocus>,
    host: Res<AgentHost>,
    mut completion: ResMut<SkillCompletion>,
) {
    let query = fields
        .single()
        .ok()
        .filter(|field| focus.get() == Some(field.editor))
        .and_then(|field| {
            let editor = editors
                .get(field.editor)
                .unwrap_or_else(|error| panic!("Missing composer editor: {error}"));
            editor_query(editor)
        });
    if query == completion.query {
        return;
    }
    completion.names.clear();
    completion.selected = 0;
    if let Some(query) = &query {
        match host.skill_catalog() {
            Ok(catalog) => completion.names = catalog.complete(&query.prefix),
            Err(error) => tracing::error!(%error, "无法读取 Skill 候选"),
        }
    }
    completion.query = query;
}

pub(super) fn popup() -> impl Scene {
    bsn! {
        Name("ChatSkillCompletion") template(|_| Ok(Popup::default()))
        on(keep_editor_focus)
        ZIndex(1)
        Node {
            position_type: PositionType::Absolute, left: px(12), bottom: percent(100),
            width: px(360), max_width: percent(94), display: Display::None,
            padding: UiRect::all(px(POPUP_PADDING)), border: UiRect::all(px(POPUP_BORDER)),
            border_radius: BorderRadius::all(px(6)),
        }
        BackgroundColor(SIDEBAR) template(|_| Ok(BorderColor::all(DIVIDER)))
        Children [
            @WidgetryScrollArea { @children: bsn_list! {
                template(|_| Ok(Rows))
                on(keep_editor_focus)
                Node {
                    width: percent(100), flex_shrink: 0.0,
                    flex_direction: FlexDirection::Column, row_gap: px(ROW_GAP),
                }
            } }
            Node { width: percent(100), height: percent(100) }
        ]
    }
}

fn keep_editor_focus(mut event: On<AcquireFocus>) {
    event.propagate(false);
}

fn sync_popup(
    completion: Res<SkillCompletion>,
    mut popups: Query<(&mut Popup, &mut Node)>,
    rows: Query<Entity, With<Rows>>,
    mut commands: Commands,
) {
    let (Ok((mut popup, mut node)), Ok(rows)) = (popups.single_mut(), rows.single()) else {
        return;
    };
    if popup.names == completion.names {
        return;
    }
    popup.names.clone_from(&completion.names);
    node.display = if popup.names.is_empty() {
        Display::None
    } else {
        Display::Flex
    };
    let visible_rows = popup.names.len().min(VISIBLE_ROWS);
    node.height = Val::Px(
        ROW_HEIGHT * visible_rows as f32
            + ROW_GAP * visible_rows.saturating_sub(1) as f32
            + 2.0 * (POPUP_PADDING + POPUP_BORDER),
    );
    commands.entity(rows).despawn_children();
    for (index, name) in popup.names.iter().cloned().enumerate() {
        let candidate = Candidate {
            index,
            name: name.clone(),
        };
        commands
            .spawn_scene_with_error_handler(bsn! {
                Text({name.clone()}) WidgetryText
                Name("ChatSkillCandidate") template(move |_| Ok(Candidate {
                    index: candidate.index, name: candidate.name.clone(),
                }))
                Node {
                    width: percent(100), height: px(ROW_HEIGHT), flex_shrink: 0.0,
                    padding: UiRect::horizontal(px(8)), align_items: AlignItems::Center,
                    border_radius: BorderRadius::all(px(4)),
                }
                TextLayout { linebreak: LineBreak::NoWrap }
                BackgroundColor(WORKSPACE) on(click)
            })
            .insert(ChildOf(rows));
    }
}

fn highlight(
    completion: Res<SkillCompletion>,
    mut rows: Query<(Entity, &Candidate, &mut BackgroundColor)>,
    mut commands: Commands,
) {
    for (entity, candidate, mut color) in &mut rows {
        let selected = candidate.index == completion.selected;
        let background = if selected { HIGHLIGHT } else { WORKSPACE };
        if color.0 != background {
            color.0 = background;
            if selected {
                commands.trigger(WidgetryScrollIntoView { entity });
            }
        }
    }
}

fn click(event: On<PointerClick>, rows: Query<&Candidate>, mut commands: Commands) {
    if event.button == PointerButton::Primary {
        let name = rows
            .get(event.entity)
            .unwrap_or_else(|error| panic!("Missing Skill candidate: {error}"))
            .name
            .clone();
        commands.queue(move |world: &mut World| confirm(world, &name));
    }
}

fn confirm(world: &mut World, name: &str) {
    let Some(field) = composer_entity(world) else {
        return;
    };
    let editor = WidgetryTextFieldHeadless::editor(world, field)
        .unwrap_or_else(|error| panic!("Missing composer editor: {error}"));
    let Some(query) = editor_query(editor) else {
        return;
    };
    let completion = world.resource::<SkillCompletion>();
    if completion.query.as_ref() != Some(&query)
        || !completion.names.iter().any(|entry| entry == name)
    {
        return;
    }
    let mut text = editor.value().to_string();
    let replacement = format!("${name}");
    let name_end = query.range.start + replacement.len();
    text.replace_range(query.range, &replacement);
    let separator = ' ';
    if !text[name_end..].starts_with(separator) {
        text.insert(name_end, separator);
    }
    let caret = name_end + separator.len_utf8();
    let entity = WidgetryTextFieldHeadless::editor_entity(world, field)
        .unwrap_or_else(|error| panic!("Missing composer editor: {error}"));
    WidgetryTextFieldHeadless::set_text_in_world(world, field, &text)
        .unwrap_or_else(|error| panic!("Cannot insert Skill reference: {error}"));
    world.resource_scope(|world, mut font: Mut<FontCx>| {
        world.resource_scope(|world, mut layout: Mut<LayoutCx>| {
            let mut editor = world
                .get_mut::<EditableText>(entity)
                .unwrap_or_else(|| panic!("Missing composer editor {entity}"));
            editor
                .editor_mut()
                .driver(&mut font, &mut layout.0)
                .move_to_byte(caret);
        });
    });
    WidgetryTextFieldHeadless::focus_in_world(world, field)
        .unwrap_or_else(|error| panic!("Cannot focus composer: {error}"));
    let mut completion = world.resource_mut::<SkillCompletion>();
    completion.query = None;
    completion.names.clear();
}

use crate::composer::{Composer, composer_entity};
use agentelier_bridge_connection::{
    McpCatalog, is_mcp_name_character, is_mcp_reference_start, is_skill_name_character,
};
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
use std::{ops::Range, sync::Arc};
use uuid::Uuid;

const ROW_HEIGHT: f32 = 30.0;
const ROW_GAP: f32 = 2.0;
const VISIBLE_ROWS: usize = 5;
const POPUP_PADDING: f32 = 4.0;
const POPUP_BORDER: f32 = 1.0;
const HIGHLIGHT: Color = Color::srgb_u8(0x4C, 0x65, 0x57);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReferenceKind {
    Skill,
    Mcp,
}

impl ReferenceKind {
    fn marker(self) -> char {
        match self {
            Self::Skill => '$',
            Self::Mcp => '#',
        }
    }

    fn name_character(self, ch: char) -> bool {
        match self {
            Self::Skill => is_skill_name_character(ch),
            Self::Mcp => is_mcp_name_character(ch),
        }
    }
}

#[derive(Resource, Default)]
pub(crate) struct ReferenceCompletion {
    query: Option<ReferenceQuery>,
    choices: Vec<Choice>,
    selected: usize,
    dismissed: bool,
    catalog: Option<Arc<McpCatalog>>,
}

#[derive(Clone, PartialEq, Eq)]
struct ReferenceQuery {
    kind: ReferenceKind,
    range: Range<usize>,
    prefix: String,
}

#[derive(Clone, PartialEq, Eq)]
struct Choice {
    name: String,
    server_id: Option<Uuid>,
}

#[derive(Component, Default)]
struct Popup {
    choices: Vec<Choice>,
}

#[derive(Component)]
struct Rows;

#[derive(Component, Clone)]
struct Candidate {
    index: usize,
    choice: Choice,
}

pub(super) fn install(app: &mut App) {
    app.init_resource::<ReferenceCompletion>()
        .add_systems(Update, (update_query, sync_popup, highlight).chain());
}

impl ReferenceCompletion {
    pub(crate) fn shortcut(&mut self, event: &mut KeyboardInput, commands: &mut Commands) -> bool {
        let key = event.key_code;
        if self.choices.is_empty()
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
                KeyCode::ArrowDown => {
                    self.selected = (self.selected + 1).min(self.choices.len() - 1)
                }
                KeyCode::Escape => {
                    self.dismissed = true;
                    self.choices.clear();
                }
                KeyCode::Tab | KeyCode::Enter | KeyCode::NumpadEnter if !event.repeat => {
                    let choice = self.choices[self.selected].clone();
                    commands.queue(move |world: &mut World| confirm(world, &choice));
                }
                _ => {}
            }
        }
        true
    }

    #[cfg(feature = "brp")]
    pub(super) fn choices(&self) -> Option<(ReferenceKind, &str, Vec<String>, &str)> {
        let query = self.query.as_ref()?;
        Some((
            query.kind,
            &query.prefix,
            self.choices
                .iter()
                .map(|choice| choice.name.clone())
                .collect(),
            &self.choices.get(self.selected)?.name,
        ))
    }
}

fn query_at(text: &str, caret: usize, kind: ReferenceKind) -> Option<ReferenceQuery> {
    let (offset, marker) = text[..caret]
        .char_indices()
        .rev()
        .find(|&(_, ch)| !kind.name_character(ch))?;
    if marker != kind.marker() {
        return None;
    }
    let valid = match kind {
        ReferenceKind::Mcp => is_mcp_reference_start(text, offset),
        ReferenceKind::Skill => text.as_bytes()[..offset]
            .iter()
            .rev()
            .take_while(|&&byte| byte == b'\\')
            .count()
            .is_multiple_of(2),
    };
    if !valid {
        return None;
    }
    let suffix = &text[caret..];
    let end = caret
        + suffix
            .find(|ch| !kind.name_character(ch))
            .unwrap_or(suffix.len());
    Some(ReferenceQuery {
        kind,
        range: offset..end,
        prefix: text[offset + 1..caret].to_owned(),
    })
}

fn editor_query(editor: &EditableText) -> Option<ReferenceQuery> {
    let selection = editor.editor().raw_selection();
    if editor.is_composing() || !selection.text_range().is_empty() {
        return None;
    }
    let text = editor.value().to_string();
    let caret = selection.focus().index();
    query_at(&text, caret, ReferenceKind::Skill)
        .or_else(|| query_at(&text, caret, ReferenceKind::Mcp))
}

fn update_query(
    fields: Query<&WidgetryTextFieldHeadless, With<Composer>>,
    editors: Query<&EditableText>,
    focus: Res<InputFocus>,
    host: Res<AgentHost>,
    mut completion: ResMut<ReferenceCompletion>,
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
    let changed = query != completion.query;
    if changed {
        completion.query = query;
        completion.choices.clear();
        completion.selected = 0;
        completion.dismissed = false;
        completion.catalog = None;
    }
    let Some(query) = completion.query.as_ref() else {
        return;
    };
    if completion.dismissed {
        return;
    }
    match query.kind {
        ReferenceKind::Skill if changed => match host.skill_catalog() {
            Ok(catalog) => {
                completion.choices = catalog
                    .complete(&query.prefix)
                    .into_iter()
                    .map(|name| Choice {
                        name,
                        server_id: None,
                    })
                    .collect();
            }
            Err(error) => tracing::error!(%error, "无法读取 Skill 候选"),
        },
        ReferenceKind::Skill => {}
        ReferenceKind::Mcp => {
            let catalog = host.mcp_catalog().ok();
            let unchanged = match (&catalog, &completion.catalog) {
                (Some(current), Some(previous)) => Arc::ptr_eq(current, previous),
                (None, None) => true,
                _ => false,
            };
            if unchanged {
                return;
            }
            let selected = completion.choices.get(completion.selected).cloned();
            let fragment = query.prefix.to_lowercase();
            completion.choices = catalog
                .as_ref()
                .into_iter()
                .flat_map(|catalog| &catalog.servers)
                .filter(|server| server.name.to_lowercase().contains(&fragment))
                .map(|server| Choice {
                    name: server.name.clone(),
                    server_id: Some(server.id),
                })
                .collect();
            completion.selected = selected
                .and_then(|selected| {
                    completion
                        .choices
                        .iter()
                        .position(|choice| *choice == selected)
                })
                .unwrap_or(0);
            completion.catalog = catalog;
        }
    }
}

pub(super) fn popup() -> impl Scene {
    bsn! {
        Name("ChatReferenceCompletion") template(|_| Ok(Popup::default()))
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
    completion: Res<ReferenceCompletion>,
    mut popups: Query<(Entity, &mut Popup, &mut Node)>,
    rows: Query<Entity, With<Rows>>,
    mut commands: Commands,
) {
    let (Ok((popup_entity, mut popup, mut node)), Ok(rows)) = (popups.single_mut(), rows.single())
    else {
        return;
    };
    if popup.choices == completion.choices {
        return;
    }
    popup.choices.clone_from(&completion.choices);
    node.display = if popup.choices.is_empty() {
        Display::None
    } else {
        Display::Flex
    };
    #[cfg(feature = "brp")]
    {
        use agentelier_ui_runtime::brp::BrpEntity;
        if let Some(choice) = popup.choices.first() {
            let key = if choice.server_id.is_some() {
                "mcp_completion"
            } else {
                "skill_completion"
            };
            commands
                .entity(popup_entity)
                .insert(BrpEntity::new("chat", key));
        } else {
            commands.entity(popup_entity).remove::<BrpEntity>();
        }
    }
    #[cfg(not(feature = "brp"))]
    let _ = popup_entity;
    let visible_rows = popup.choices.len().min(VISIBLE_ROWS);
    node.height = Val::Px(
        ROW_HEIGHT * visible_rows as f32
            + ROW_GAP * visible_rows.saturating_sub(1) as f32
            + 2.0 * (POPUP_PADDING + POPUP_BORDER),
    );
    commands.entity(rows).despawn_children();
    for (index, choice) in popup.choices.iter().cloned().enumerate() {
        let name = choice.name.clone();
        let candidate = Candidate { index, choice };
        #[cfg(feature = "brp")]
        let address = match candidate.choice.server_id {
            Some(id) => format!("mcp_completion/{id}"),
            None => format!("skill_completion/{}", candidate.choice.name),
        };
        let row = bsn! {
            Text({name.clone()}) WidgetryText
            template(move |_| Ok(candidate.clone()))
            Node {
                width: percent(100), height: px(ROW_HEIGHT), flex_shrink: 0.0,
                padding: UiRect::horizontal(px(8)), align_items: AlignItems::Center,
                border_radius: BorderRadius::all(px(4)),
            }
            TextLayout { linebreak: LineBreak::NoWrap }
            BackgroundColor(WORKSPACE) on(click)
        };
        #[cfg(feature = "brp")]
        let row = {
            let address = agentelier_ui_runtime::brp::BrpEntity::new("chat", address);
            bsn! { @{row} template(move |_| Ok(address.clone())) }
        };
        commands
            .spawn_scene_with_error_handler(row)
            .insert(ChildOf(rows));
    }
}

fn highlight(
    completion: Res<ReferenceCompletion>,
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
        let choice = rows
            .get(event.entity)
            .unwrap_or_else(|error| panic!("Missing reference candidate: {error}"))
            .choice
            .clone();
        commands.queue(move |world: &mut World| confirm(world, &choice));
    }
}

fn confirm(world: &mut World, choice: &Choice) {
    let Some(field) = composer_entity(world) else {
        return;
    };
    let editor = WidgetryTextFieldHeadless::editor(world, field)
        .unwrap_or_else(|error| panic!("Missing composer editor: {error}"));
    let Some(query) = editor_query(editor) else {
        return;
    };
    let completion = world.resource::<ReferenceCompletion>();
    if completion.query.as_ref() != Some(&query) || !completion.choices.contains(choice) {
        return;
    }
    let mut text = editor.value().to_string();
    if let Some(id) = choice.server_id
        && !world
            .resource::<AgentHost>()
            .mcp_catalog()
            .is_ok_and(|catalog| {
                catalog
                    .servers
                    .iter()
                    .any(|server| server.id == id && server.name == choice.name)
            })
    {
        return;
    }
    let replacement = format!("{}{}", query.kind.marker(), choice.name);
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
        .unwrap_or_else(|error| panic!("Cannot insert reference: {error}"));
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
    let mut completion = world.resource_mut::<ReferenceCompletion>();
    completion.query = None;
    completion.choices.clear();
}

use crate::{
    composer::{Composer, STATUS_COMMAND, composer_entity},
    draft_files::DraftFiles,
};
use agentelier_bridge_connection::{
    ChatFileCandidate, ChatFileQuery, ChatFileScope, ChatFileUpdate, ConnectionEvent,
    FileReference, McpCatalog, is_mcp_name_character, is_mcp_reference_start,
    is_skill_name_character,
};
use agentelier_ui_agent_host::{AgentHost, AgentMessage};
use agentelier_ui_chat_session::Chat;
use agentelier_ui_theme::{DIVIDER, FOCUS, SELECTED, SIDEBAR, WORKSPACE, Wash, surface};
use bevy::{
    input::{
        ButtonState,
        keyboard::{Key, KeyboardInput, NativeKey, NativeKeyCode},
    },
    input_focus::{AcquireFocus, InputFocus},
    picking::pointer::PointerButton,
    prelude::*,
    text::{EditableText, EditableTextSystems, FontCx, LayoutCx, LineBreak},
    ui_widgets::ScrollbarThumb,
    window::RequestRedraw,
};
use bevy_widgetry::{
    scene::WidgetrySceneCommandsExt,
    scroll_area::{ScrollbarPolicy, ScrollbarVisibility, WidgetryScrollArea},
    text::WidgetryText,
    text_field::WidgetryTextFieldHeadless,
};
use std::{ops::Range, sync::Arc};
use uuid::Uuid;

const ROW_HEIGHT: f32 = 30.0;
const ROW_GAP: f32 = 2.0;
const SCROLLBAR_GAP: f32 = 4.0;
const VISIBLE_ROWS: usize = 5;
const POPUP_PADDING: f32 = 4.0;
const POPUP_BORDER: f32 = 1.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CompletionKind {
    Skill,
    Mcp,
    File,
    Command,
}

impl CompletionKind {
    fn marker(self) -> char {
        match self {
            Self::Skill => '$',
            Self::Mcp => '#',
            Self::File => '@',
            Self::Command => '/',
        }
    }

    fn name_character(self, ch: char) -> bool {
        match self {
            Self::Skill => is_skill_name_character(ch),
            Self::Mcp => is_mcp_name_character(ch),
            Self::File => {
                ch != '@'
                    && !ch.is_whitespace()
                    && !matches!(ch, '<' | '>' | '"' | '|' | '?' | '*' | ':')
            }
            Self::Command => ch.is_ascii_alphabetic(),
        }
    }
}

#[derive(Resource, Default)]
pub(crate) struct ComposerCompletion {
    query: Option<CompletionQuery>,
    choices: Vec<Choice>,
    selected: usize,
    dismissed: bool,
    catalog: Option<Arc<McpCatalog>>,
    files: Option<FileSearch>,
    confirmation: Option<(CompletionQuery, Choice)>,
}

#[derive(Clone, PartialEq, Eq)]
struct CompletionQuery {
    kind: CompletionKind,
    range: Range<usize>,
    prefix: String,
}

#[derive(Clone, PartialEq, Eq)]
struct Choice {
    name: Arc<str>,
    target: ChoiceTarget,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ChoiceTarget {
    Skill,
    Mcp(Uuid),
    File { operation: u64, index: usize },
    Command,
}

impl ChoiceTarget {
    #[cfg(feature = "brp")]
    fn key(self) -> &'static str {
        match self {
            Self::Skill => "skill_completion",
            Self::Mcp(_) => "mcp_completion",
            Self::File { .. } => "file_completion",
            Self::Command => "command_completion",
        }
    }
}

struct FileSearch {
    scope: ChatFileScope,
    query: ChatFileQuery,
    paths: FilePaths,
    fragment: Option<String>,
}

enum FilePaths {
    Scanning(Vec<ChatFileCandidate>),
    Cached(Arc<[ChatFileCandidate]>),
    Finished(Arc<[ChatFileCandidate]>),
}

impl FilePaths {
    fn paths(&self) -> &[ChatFileCandidate] {
        match self {
            Self::Scanning(paths) => paths,
            Self::Cached(paths) | Self::Finished(paths) => paths,
        }
    }
}

#[derive(Component, Default)]
struct Popup {
    rows: Vec<Choice>,
    visible: Range<usize>,
    selected: Option<(usize, Choice)>,
    count: usize,
}

#[derive(Component)]
struct Rows;

#[derive(Component, Clone)]
struct Candidate {
    index: usize,
    choice: Choice,
}

pub(super) fn install(app: &mut App) {
    app.init_resource::<ComposerCompletion>().add_systems(
        PostUpdate,
        (confirm_pending, update_query, sync_popup, highlight)
            .chain()
            .after(EditableTextSystems),
    );
}

impl ComposerCompletion {
    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }

    pub(crate) fn shortcut(&mut self, event: &mut KeyboardInput) -> bool {
        let key = event.key_code;
        let waiting = self
            .files
            .as_ref()
            .is_some_and(|search| !matches!(search.paths, FilePaths::Finished(_)));
        if (self.choices.is_empty() && (!waiting || key != KeyCode::Escape))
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
                    self.files = None;
                    self.confirmation = None;
                }
                KeyCode::Tab | KeyCode::Enter | KeyCode::NumpadEnter if !event.repeat => {
                    let choice = self.choices[self.selected].clone();
                    self.queue_confirmation(choice);
                }
                _ => {}
            }
        }
        true
    }

    fn queue_confirmation(&mut self, choice: Choice) {
        if let Some(query) = &self.query
            && self.choices.contains(&choice)
        {
            self.confirmation = Some((query.clone(), choice));
        }
    }

    #[cfg(feature = "brp")]
    pub(super) fn file_search_state(&self) -> Option<(bool, bool)> {
        let files = self.files.as_ref()?;
        Some((
            matches!(files.paths, FilePaths::Cached(_)),
            matches!(files.paths, FilePaths::Finished(_)),
        ))
    }

    #[cfg(feature = "brp")]
    pub(super) fn choices(&self) -> Option<(CompletionKind, &str, Vec<String>, &str)> {
        let query = self.query.as_ref()?;
        Some((
            query.kind,
            &query.prefix,
            self.choices
                .iter()
                .map(|choice| choice.name.to_string())
                .collect(),
            &self.choices.get(self.selected)?.name,
        ))
    }
}

fn query_at(text: &str, caret: usize, kind: CompletionKind) -> Option<CompletionQuery> {
    let (offset, marker) = text[..caret]
        .char_indices()
        .rev()
        .find(|&(_, ch)| !kind.name_character(ch))?;
    if marker != kind.marker() {
        return None;
    }
    let suffix = &text[caret..];
    let end = if kind == CompletionKind::File {
        caret
    } else {
        caret
            + suffix
                .find(|ch| !kind.name_character(ch))
                .unwrap_or(suffix.len())
    };
    let valid = match kind {
        CompletionKind::Mcp => is_mcp_reference_start(text, offset),
        CompletionKind::File => text[..offset]
            .chars()
            .next_back()
            .is_none_or(|ch| ch.is_whitespace() || matches!(ch, '(' | '[' | '{' | '"' | '\'')),
        CompletionKind::Skill => text.as_bytes()[..offset]
            .iter()
            .rev()
            .take_while(|&&byte| byte == b'\\')
            .count()
            .is_multiple_of(2),
        CompletionKind::Command => {
            text[..offset].trim().is_empty() && text[end..].trim().is_empty()
        }
    };
    if !valid {
        return None;
    }
    Some(CompletionQuery {
        kind,
        range: offset..end,
        prefix: text[offset + 1..caret].to_owned(),
    })
}

fn editor_query(
    editor: &EditableText,
    allow_files: bool,
    files: &DraftFiles,
) -> Option<CompletionQuery> {
    let selection = editor.editor().raw_selection();
    if editor.is_composing() || !selection.text_range().is_empty() {
        return None;
    }
    let text = editor.value().to_string();
    let caret = selection.focus().index();
    allow_files
        .then(|| query_at(&text, caret, CompletionKind::File))
        .flatten()
        .or_else(|| query_at(&text, caret, CompletionKind::Skill))
        .or_else(|| query_at(&text, caret, CompletionKind::Mcp))
        .or_else(|| query_at(&text, caret, CompletionKind::Command))
        .filter(|query| {
            !files
                .0
                .iter()
                .any(|file| file.range.contains(&query.range.start))
        })
}

fn update_query(
    fields: Query<&WidgetryTextFieldHeadless, With<Composer>>,
    editors: Query<&EditableText>,
    focus: Res<InputFocus>,
    host: Res<AgentHost>,
    chat: Res<Chat>,
    files: Res<DraftFiles>,
    mut messages: MessageReader<AgentMessage>,
    mut completion: ResMut<ComposerCompletion>,
) {
    let scope = chat.file_scope();
    let query = fields
        .single()
        .ok()
        .filter(|field| focus.get() == Some(field.editor))
        .and_then(|field| {
            let editor = editors
                .get(field.editor)
                .unwrap_or_else(|error| panic!("Missing composer editor: {error}"));
            editor_query(editor, scope.is_some(), &files)
        });
    let file_query = query
        .as_ref()
        .filter(|query| query.kind == CompletionKind::File)
        .map(|query| query.range.start)
        .zip(scope);
    let keep_search = completion
        .files
        .as_ref()
        .zip(file_query.as_ref())
        .is_some_and(|(search, (start, scope))| {
            search.scope == *scope
                && completion
                    .query
                    .as_ref()
                    .is_some_and(|old| old.range.start == *start)
        });
    let scope_changed = completion.files.is_some() && !keep_search;
    if scope_changed {
        completion.files = None;
    }
    let changed = query != completion.query || scope_changed;
    if changed {
        completion.query = query;
        if !keep_search || completion.dismissed {
            completion.choices.clear();
        }
        completion.selected = 0;
        completion.dismissed = false;
        completion.catalog = None;
    }
    let Some(query) = completion.query.clone() else {
        return;
    };
    if completion.dismissed {
        return;
    }
    match query.kind {
        CompletionKind::Skill if changed => match host.skill_catalog() {
            Ok(catalog) => {
                completion.choices = catalog
                    .complete(&query.prefix)
                    .into_iter()
                    .map(|name| Choice {
                        name: name.into(),
                        target: ChoiceTarget::Skill,
                    })
                    .collect();
            }
            Err(error) => tracing::error!(%error, "无法读取 Skill 候选"),
        },
        CompletionKind::Command if changed => {
            let prefix = format!("/{}", query.prefix.to_ascii_lowercase());
            if STATUS_COMMAND.starts_with(&prefix) {
                completion.choices.push(Choice {
                    name: STATUS_COMMAND.into(),
                    target: ChoiceTarget::Command,
                });
            }
        }
        CompletionKind::Skill | CompletionKind::Command => {}
        CompletionKind::Mcp => {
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
                    name: server.name.as_str().into(),
                    target: ChoiceTarget::Mcp(server.id),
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
        CompletionKind::File => {
            let (_, scope) =
                file_query.unwrap_or_else(|| panic!("File query has no chat directory"));
            if completion.files.is_none()
                && let Ok(query) = host.query_chat_files(scope.clone())
            {
                completion.files = Some(FileSearch {
                    scope,
                    query,
                    paths: FilePaths::Scanning(Vec::new()),
                    fragment: None,
                });
            }
            update_file_choices(&mut completion, &query.prefix, changed, messages.read());
        }
    }
}

fn update_file_choices<'a>(
    completion: &mut ComposerCompletion,
    prefix: &str,
    changed: bool,
    messages: impl Iterator<Item = &'a AgentMessage>,
) {
    let Some(search) = &mut completion.files else {
        return;
    };
    let operation = search.query.id();
    let fragment = prefix.replace('\\', "/").to_lowercase();
    let collect = |choices: &mut Vec<Choice>, paths: &[ChatFileCandidate], start: usize| {
        choices.extend(
            paths
                .iter()
                .enumerate()
                .filter(|(_, file)| file.folded_path.contains(&fragment))
                .map(|(index, file)| Choice {
                    name: Arc::clone(&file.path),
                    target: ChoiceTarget::File {
                        operation,
                        index: start + index,
                    },
                }),
        );
    };
    if changed {
        let started = std::time::Instant::now();
        let paths = search.paths.paths();
        let narrow = search
            .fragment
            .as_ref()
            .is_some_and(|old| fragment.starts_with(old) && fragment.len() > old.len());
        let inspected = if narrow {
            completion.choices.len()
        } else {
            paths.len()
        };
        if narrow {
            completion.choices.retain(|choice| {
                let ChoiceTarget::File { index, .. } = choice.target else {
                    unreachable!("Non-file choice during file completion")
                };
                paths[index].folded_path.contains(&fragment)
            });
        } else {
            completion.choices.clear();
            collect(&mut completion.choices, paths, 0);
        }
        search.fragment = Some(fragment.clone());
        tracing::debug!(
            operation,
            narrow,
            inspected,
            matches = completion.choices.len(),
            capacity = completion.choices.capacity(),
            filter_us = started.elapsed().as_micros(),
            "已筛选文件候选"
        );
    }
    for message in messages {
        let ConnectionEvent::ChatFilesUpdated {
            operation_id,
            update,
        } = &message.0
        else {
            continue;
        };
        if *operation_id != operation {
            continue;
        }
        match update {
            ChatFileUpdate::Batch(batch) => {
                let FilePaths::Scanning(paths) = &mut search.paths else {
                    panic!("File batch arrived after a catalog snapshot");
                };
                collect(&mut completion.choices, batch, paths.len());
                paths.extend_from_slice(batch);
            }
            ChatFileUpdate::Cached(paths) | ChatFileUpdate::Finished(paths) => {
                let selected = completion.choices.get(completion.selected).cloned();
                completion.choices.clear();
                collect(&mut completion.choices, paths, 0);
                completion.selected = selected
                    .and_then(|choice| {
                        completion
                            .choices
                            .iter()
                            .position(|candidate| candidate.name == choice.name)
                    })
                    .unwrap_or(0);
                search.paths = match update {
                    ChatFileUpdate::Cached(_) => FilePaths::Cached(Arc::clone(paths)),
                    ChatFileUpdate::Finished(_) => FilePaths::Finished(Arc::clone(paths)),
                    ChatFileUpdate::Batch(_) => unreachable!("Batch handled above"),
                };
            }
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
            border_radius: BorderRadius::all(px(10)),
        }
        @surface(Wash::Glaze) BackgroundColor(SIDEBAR) template(|_| Ok(BorderColor::all(DIVIDER)))
        Children [
            @WidgetryScrollArea {
                @scrollbar_visibility: {ScrollbarVisibility {
                    vertical: ScrollbarPolicy::Always,
                    ..default()
                }},
                @children: bsn_list! {
                template(|_| Ok(Rows))
                on(keep_editor_focus)
                Node {
                    width: percent(100), flex_shrink: 0.0,
                    flex_direction: FlexDirection::Column, row_gap: px(ROW_GAP),
                }
            } }
            Node {
                width: percent(100), height: percent(100),
                grid_template_columns: vec![RepeatedGridTrack::flex(1, 1.0), RepeatedGridTrack::px(1, 0.0)],
            }
        ]
    }
}

fn keep_editor_focus(mut event: On<AcquireFocus>) {
    event.propagate(false);
}

fn sync_popup(
    completion: Res<ComposerCompletion>,
    mut popups: Query<(Entity, &mut Popup, &mut Node), Without<Rows>>,
    mut rows: Query<(Entity, &ChildOf, &mut Node), With<Rows>>,
    mut scroll_nodes: Query<(&mut Node, &mut Visibility), (Without<Popup>, Without<Rows>)>,
    parents: Query<&ChildOf>,
    children: Query<&Children>,
    thumbs: Query<(), With<ScrollbarThumb>>,
    mut scroll: Query<&mut ScrollPosition>,
    mut redraw: MessageWriter<RequestRedraw>,
    mut commands: Commands,
) {
    let (Ok((popup_entity, mut popup, mut node)), Ok((rows, parent, mut rows_node))) =
        (popups.single_mut(), rows.single_mut())
    else {
        return;
    };
    if popup.count == 0 && completion.choices.is_empty() {
        return;
    }
    let viewport = parents
        .get(parent.parent())
        .unwrap_or_else(|error| panic!("Missing completion viewport: {error}"))
        .parent();
    let mut position = scroll
        .get_mut(viewport)
        .unwrap_or_else(|error| panic!("Missing completion scroll position: {error}"));
    let stride = ROW_HEIGHT + ROW_GAP;
    let count = completion.choices.len();
    let visible_rows = count.min(VISIBLE_ROWS);
    let overflows = count > VISIBLE_ROWS;
    let scanning = completion
        .files
        .as_ref()
        .is_some_and(|files| matches!(files.paths, FilePaths::Scanning(_)));
    let scroll_area = parents
        .get(viewport)
        .unwrap_or_else(|error| panic!("Missing completion scroll area: {error}"))
        .parent();
    let scroll_children = children
        .get(scroll_area)
        .unwrap_or_else(|error| panic!("Missing completion scroll area children: {error}"));
    // Widgetry can detach the scrollbar component while the thumb and track stay in the tree.
    let track = scroll_children
        .iter()
        .find(|&child| {
            children
                .get(child)
                .is_ok_and(|parts| parts.iter().any(|part| thumbs.contains(part)))
        })
        .unwrap_or_else(|| panic!("Missing completion scrollbar"));
    let (mut bar, mut bar_visibility) = scroll_nodes
        .get_mut(track)
        .unwrap_or_else(|error| panic!("Missing completion scrollbar node: {error}"));
    // The viewport can scroll while results stream in. Draw the thumb once the result count settles.
    let visibility = if overflows && !scanning {
        Visibility::Inherited
    } else {
        Visibility::Hidden
    };
    let max_width = if overflows { Val::Auto } else { px(0) };
    let bar_changed = bar.max_width != max_width || *bar_visibility != visibility;
    if bar_changed {
        bar.max_width = max_width;
        *bar_visibility = visibility;
    }

    let overflow_changed = (popup.count > VISIBLE_ROWS) != overflows;
    if overflow_changed {
        let (mut area, _) = scroll_nodes
            .get_mut(scroll_area)
            .unwrap_or_else(|error| panic!("Missing completion scroll area node: {error}"));
        area.grid_template_columns[1] = if overflows {
            RepeatedGridTrack::auto(1)
        } else {
            RepeatedGridTrack::px(1, 0.0)
        };
    }
    let scrollbar_gap = if overflows { SCROLLBAR_GAP } else { 0.0 };
    let panel_height = stride * visible_rows as f32 - if count == 0 { 0.0 } else { ROW_GAP };
    let total_height = stride * count as f32 - if count == 0 { 0.0 } else { ROW_GAP };
    let selected = completion
        .choices
        .get(completion.selected)
        .cloned()
        .map(|choice| (completion.selected, choice));
    if popup.selected != selected {
        if let Some((index, _)) = &selected {
            let top = stride * *index as f32;
            position.y = position.y.clamp(top + ROW_HEIGHT - panel_height, top);
        }
        popup.selected = selected;
    }
    let offset = position.y.clamp(0.0, total_height - panel_height);
    if position.y != offset {
        position.y = offset;
    }
    let first = (offset / stride).floor() as usize;
    let visible = first.min(count)..(first + VISIBLE_ROWS + 1).min(count);
    let shown = &completion.choices[visible.clone()];
    let replace_rows = visible != popup.visible || shown != popup.rows || overflow_changed;
    if !replace_rows && !bar_changed && popup.count == count {
        return;
    }
    popup.count = count;
    rows_node.height = px(total_height);
    node.display = if count == 0 {
        Display::None
    } else {
        Display::Flex
    };
    #[cfg(feature = "brp")]
    {
        use agentelier_ui_runtime::brp::BrpEntity;
        if let Some(choice) = completion.choices.first() {
            let key = choice.target.key();
            commands
                .entity(popup_entity)
                .insert(BrpEntity::new("chat", key));
        } else {
            commands.entity(popup_entity).remove::<BrpEntity>();
        }
    }
    #[cfg(not(feature = "brp"))]
    let _ = popup_entity;
    node.height = px(panel_height + 2.0 * (POPUP_PADDING + POPUP_BORDER));
    // Completion changes happen after UI layout and need another frame in reactive mode.
    redraw.write(RequestRedraw);
    if !replace_rows {
        return;
    }
    popup.visible = visible.clone();
    popup.rows = shown.to_vec();
    commands.entity(rows).despawn_children();
    for index in visible {
        let choice = completion.choices[index].clone();
        let top = stride * index as f32;
        let name = choice.name.to_string();
        let candidate = Candidate { index, choice };
        #[cfg(feature = "brp")]
        let address = match candidate.choice.target {
            ChoiceTarget::Mcp(id) => format!("mcp_completion/{id}"),
            ChoiceTarget::Command => format!("command_completion{}", candidate.choice.name),
            target => format!("{}/{}", target.key(), candidate.choice.name),
        };
        let row = bsn! {
            Text({name.clone()}) WidgetryText
            template(move |_| Ok(candidate.clone()))
            Node {
                position_type: PositionType::Absolute, top: px(top),
                left: px(0), right: px(scrollbar_gap), height: px(ROW_HEIGHT), flex_shrink: 0.0,
                padding: UiRect::horizontal(px(8)), align_items: AlignItems::Center,
                border: UiRect::left(px(3)), border_radius: BorderRadius::all(px(5)),
            }
            TextLayout { linebreak: LineBreak::NoWrap }
            BackgroundColor(WORKSPACE) BorderColor::all(Color::NONE) on(click)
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
    completion: Res<ComposerCompletion>,
    mut rows: Query<(&Candidate, &mut BackgroundColor, &mut BorderColor)>,
) {
    for (candidate, mut color, mut edge) in &mut rows {
        let selected = candidate.index == completion.selected;
        let background = if selected { SELECTED } else { WORKSPACE };
        edge.set_if_neq(BorderColor::all(if selected { FOCUS } else { Color::NONE }));
        color.set_if_neq(BackgroundColor(background));
    }
}

fn click(
    event: On<PointerClick>,
    rows: Query<&Candidate>,
    mut completion: ResMut<ComposerCompletion>,
) {
    if event.button == PointerButton::Primary {
        let choice = rows
            .get(event.entity)
            .unwrap_or_else(|error| panic!("Missing completion candidate: {error}"))
            .choice
            .clone();
        completion.queue_confirmation(choice);
    }
}

fn confirm_pending(world: &mut World) {
    let Some((queued_query, choice)) = world
        .resource_mut::<ComposerCompletion>()
        .confirmation
        .take()
    else {
        return;
    };
    let Some(field) = composer_entity(world) else {
        return;
    };
    let editor = WidgetryTextFieldHeadless::editor(world, field)
        .unwrap_or_else(|error| panic!("Missing composer editor: {error}"));
    let scope = world.resource::<Chat>().file_scope();
    let Some(query) = editor_query(editor, scope.is_some(), world.resource::<DraftFiles>()) else {
        return;
    };
    let completion = world.resource::<ComposerCompletion>();
    if query != queued_query
        || completion.query.as_ref() != Some(&query)
        || !completion.choices.contains(&choice)
    {
        return;
    }
    let directory = if let ChoiceTarget::File { operation, .. } = choice.target {
        let Some(search) = &completion.files else {
            return;
        };
        let Some(scope) =
            scope.filter(|scope| *scope == search.scope && operation == search.query.id())
        else {
            return;
        };
        Some(scope.directory)
    } else {
        None
    };
    if let ChoiceTarget::Mcp(id) = choice.target
        && !world
            .resource::<AgentHost>()
            .mcp_catalog()
            .is_ok_and(|catalog| {
                catalog
                    .servers
                    .iter()
                    .any(|server| server.id == id && server.name == choice.name.as_ref())
            })
    {
        return;
    }
    let before = crate::draft_history::capture(world, field);
    let mut text = before.draft.text.clone();
    let replacement = match choice.target {
        ChoiceTarget::File { .. } | ChoiceTarget::Command => choice.name.to_string(),
        ChoiceTarget::Skill | ChoiceTarget::Mcp(_) => {
            format!("{}{}", query.kind.marker(), choice.name)
        }
    };
    let start = query.range.start;
    let name_end = start + replacement.len();
    text.replace_range(query.range.clone(), &replacement);
    let separator = ' ';
    let insert_separator = !text[name_end..].starts_with(separator);
    if insert_separator {
        text.insert(name_end, separator);
    }
    let caret = name_end + separator.len_utf8();
    let entity = WidgetryTextFieldHeadless::editor_entity(world, field)
        .unwrap_or_else(|error| panic!("Missing composer editor: {error}"));
    WidgetryTextFieldHeadless::set_text_in_world(world, field, &text)
        .unwrap_or_else(|error| panic!("Cannot insert completion candidate: {error}"));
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
    let mut files = world.resource_mut::<DraftFiles>();
    files.replace(
        query.range,
        replacement.len()
            + if insert_separator {
                separator.len_utf8()
            } else {
                0
            },
    );
    if let Some(directory) = directory {
        files.0.push(FileReference {
            relative_path: choice.name.to_string(),
            directory,
            range: start..name_end,
        });
        files.0.sort_unstable_by_key(|file| file.range.start);
    }
    world
        .resource_mut::<crate::draft_history::DraftHistory>()
        .record_confirmation(before);
    world.resource_mut::<ComposerCompletion>().reset();
}

use crate::window::SettingsWindow;
use agentelier_ui_agent_host::AgentHost;
use agentelier_ui_chat_session::archive::{
    ArchiveAction, ArchiveList, ArchiveQuery, ArchivedSession, ProjectId, SessionId,
};
use agentelier_ui_runtime::window::{FinishWindowClosing, WindowClosePhase, modal};
use agentelier_ui_shell::secondary_button;
use bevy::{
    prelude::*,
    text::EditableText,
    ui_widgets::{Activate, ValueChange},
    window::{CursorSystems, WindowCloseRequested},
};
use bevy_widgetry::{
    combo_box::{WidgetryComboBox, WidgetryComboBoxAppExt},
    list_view::{WidgetryListItemId, WidgetryListModel, WidgetryListViewRenderer},
    scene::{WidgetrySceneCommandsExt, spawn_scene},
    scroll_area::WidgetryScrollArea,
    text::WidgetryText,
    text_field::{WidgetryTextField, WidgetryTextFieldHeadless},
    window::{WidgetryModalWindow, widgetry_window_target},
};
use std::collections::HashMap;
use time::{OffsetDateTime, UtcOffset};

mod actions;
#[cfg(feature = "brp")]
mod brp;
mod project_option;

const WINDOW_SIZE: (u32, u32) = (960, 600);
const PROJECT_FILTER_WIDTH: f32 = 280.0;

#[derive(Clone, Copy, Eq, PartialEq)]
enum Filter {
    All,
    Independent,
    Project(ProjectId),
}

#[derive(PartialEq)]
struct Choice(Filter, String);

#[derive(Component)]
struct Manager {
    model: Entity,
    data: Option<ArchiveList>,
    search: String,
    filter: Filter,
}

#[derive(Component)]
struct Search;

#[derive(Component)]
struct Selector;

#[derive(Component)]
struct Rows;

#[derive(Component, Clone, Copy)]
struct Row(SessionId);

pub(super) fn install(app: &mut App) {
    app.register_widgetry_combo_box::<Choice>()
        .unwrap_or_else(|reason| panic!("Cannot register archive project selector: {reason}"))
        .add_systems(Update, (receive, search, render).chain())
        .add_systems(
            PostUpdate,
            project_option::fit.after(bevy::ui::UiSystems::Layout),
        )
        .add_systems(
            Last,
            native_close
                .after(CursorSystems::Update)
                .before(FinishWindowClosing),
        );
    #[cfg(feature = "brp")]
    brp::install(app);
    actions::install(app);
}

pub(super) fn is_open(world: &mut World) -> bool {
    world
        .query_filtered::<Entity, With<Manager>>()
        .iter(world)
        .next()
        .is_some()
}

pub(super) fn open(world: &mut World) -> bool {
    if world.resource::<AgentHost>().is_closing() || is_open(world) {
        return false;
    }
    let Ok(settings) = world
        .query_filtered::<Entity, (With<SettingsWindow>, Without<WindowClosePhase>)>()
        .single(world)
    else {
        return false;
    };
    let Some(parent) = widgetry_window_target(world, settings) else {
        return false;
    };
    let model = world.spawn(WidgetryListModel::<Choice>::default()).id();
    let root = spawn_scene(world, dialog(parent, model))
        .unwrap_or_else(|reason| panic!("Cannot open the archive manager: {reason}"));
    world.entity_mut(model).insert(ChildOf(root));
    world.write_message(ArchiveQuery(root));
    tracing::info!("已打开归档聊天管理窗口");
    true
}

fn dialog(parent: Entity, model: Entity) -> impl Scene {
    bsn! {
        Name("ArchiveManager")
        template(move |_| Ok(Manager { model, data: None, search: String::new(), filter: Filter::All }))
        template(|_| Ok(actions::Pending::default()))
        @modal(parent, "已归档的聊天", WINDOW_SIZE, bsn_list! {
            Node { width: percent(100), height: percent(100), flex_direction: FlexDirection::Column,
                padding: UiRect::all(px(16)), row_gap: px(12) }
            Children [
                Node { align_items: AlignItems::Center, column_gap: px(10) }
                Children [
                    Text("搜索名称") WidgetryText--
                    Name("ArchiveSearch") @WidgetryTextField {} template(|_| Ok(Search))
                    template(|_| Ok(AccessibleLabel::new("搜索会话名称")))
                    Node { flex_grow: 1.0, min_width: px(0) }--
                    Text("项目") WidgetryText--
                    Name("ArchiveProjectSelector") template(|_| Ok(Selector))
                    template(|_| Ok(AccessibleLabel::new("按项目筛选")))
                    @WidgetryComboBox::<Choice> {
                        @source: model,
                        @renderer: {WidgetryListViewRenderer::new(project_option::scene)},
                    }
                    Node { width: px(PROJECT_FILTER_WIDTH), flex_shrink: 0.0 } on(change_project)--
                    Name("ArchiveClearFilters") @secondary_button(bsn_list! { Text("清除筛选") WidgetryText })
                    Node { width: Val::Auto }
                    on(|_: On<Activate>, mut commands: Commands| commands.queue(|world: &mut World| { clear_filters(world); }))
                ]--
                @actions::feedback()--
                Name("ArchiveScroll")
                @WidgetryScrollArea { @children: bsn_list! {
                    Name("ArchiveResults") template(|_| Ok(Rows))
                    Node { width: percent(100), flex_direction: FlexDirection::Column, row_gap: px(8), flex_shrink: 0.0 }
                } }
                Node { flex_grow: 1.0, min_height: px(0) }
            ]
        })
    }
}

fn project_labels(
    data: &ArchiveList,
    number_duplicate: fn(&str, usize) -> String,
) -> impl Iterator<Item = (ProjectId, String)> {
    let mut names = HashMap::new();
    for project in &data.projects {
        names.entry(project.name.as_str()).or_insert((0, 0)).0 += 1;
    }
    data.projects.iter().map(move |project| {
        let (count, ordinal) = names
            .get_mut(project.name.as_str())
            .unwrap_or_else(|| panic!("Missing archive project name count"));
        *ordinal += 1;
        let name = if *count > 1 {
            number_duplicate(&project.name, *ordinal)
        } else {
            project.name.clone()
        };
        (project.id, name)
    })
}

fn choices(data: &ArchiveList) -> Vec<Choice> {
    let mut choices = vec![
        Choice(Filter::All, "所有项目".into()),
        Choice(Filter::Independent, "独立会话".into()),
    ];
    let projects = project_labels(data, |name, ordinal| format!("（{ordinal}）{name}"));
    choices.extend(projects.map(|(id, label)| Choice(Filter::Project(id), label)));
    choices
}

fn receive(
    mut events: MessageReader<ArchiveList>,
    mut managers: Query<&mut Manager, Without<WindowClosePhase>>,
    selectors: Query<Entity, With<Selector>>,
    mut models: Query<&mut WidgetryListModel<Choice>>,
    mut commands: Commands,
) {
    for data in events.read() {
        let Ok(mut manager) = managers.get_mut(data.window) else {
            continue;
        };
        if manager.data.as_ref().is_some_and(|previous| {
            previous.projects == data.projects && previous.sessions == data.sessions
        }) {
            continue;
        }
        let mut model = models
            .get_mut(manager.model)
            .unwrap_or_else(|reason| panic!("Missing archive project options: {reason}"));
        let options = choices(data);
        if options.len() != model.len()
            || options
                .iter()
                .enumerate()
                .any(|(i, option)| model.get(i) != Some(option))
        {
            if !options.iter().any(|option| option.0 == manager.filter) {
                manager.filter = Filter::All;
            }
            let selector = selectors
                .single()
                .unwrap_or_else(|reason| panic!("Missing archive selector: {reason}"));
            model.clear();
            for option in options {
                let selected = manager.filter == option.0;
                let id = model.push(option).unwrap_or_else(|reason| {
                    panic!("Cannot insert archive project option: {reason}")
                });
                if selected {
                    WidgetryComboBox::<Choice>::select_id(&mut commands, selector, id);
                }
            }
        }
        manager.data = Some(data.clone());
    }
}

fn change_project(
    event: On<ValueChange<Option<WidgetryListItemId>>>,
    mut manager: Single<&mut Manager>,
    models: Query<&WidgetryListModel<Choice>>,
) {
    let Some(id) = event.value else { return };
    let model = models
        .get(manager.model)
        .unwrap_or_else(|reason| panic!("Missing archive project options: {reason}"));
    if let Some(choice) = model.get_by_id(id)
        && manager.filter != choice.0
    {
        manager.filter = choice.0;
    }
}

fn search(
    mut managers: Query<&mut Manager>,
    fields: Query<&WidgetryTextFieldHeadless, With<Search>>,
    editors: Query<&EditableText, Changed<EditableText>>,
) {
    let (Ok(mut manager), Ok(field)) = (managers.single_mut(), fields.single()) else {
        return;
    };
    if let Ok(editor) = editors.get(field.editor) {
        let text = editor.value().to_string();
        if manager.search != text {
            manager.search = text;
        }
    }
}

fn clear_filters(world: &mut World) -> bool {
    let Ok(root) = world
        .query_filtered::<Entity, (With<Manager>, Without<WindowClosePhase>)>()
        .single(world)
    else {
        return false;
    };
    let field = world
        .query_filtered::<Entity, With<Search>>()
        .single(world)
        .unwrap_or_else(|reason| panic!("Missing archive search field: {reason}"));
    let selector = world
        .query_filtered::<Entity, With<Selector>>()
        .single(world)
        .unwrap_or_else(|reason| panic!("Missing archive project selector: {reason}"));
    WidgetryTextFieldHeadless::set_text_in_world(world, field, "")
        .unwrap_or_else(|reason| panic!("Cannot clear archive search: {reason}"));
    let mut manager = world
        .get_mut::<Manager>(root)
        .unwrap_or_else(|| panic!("Archive manager disappeared"));
    manager.search.clear();
    if manager.filter != Filter::All {
        manager.filter = Filter::All;
        WidgetryComboBox::<Choice>::select_index(&mut world.commands(), selector, 0);
    }
    true
}

struct Group<'a> {
    project_id: Option<ProjectId>,
    name: String,
    sessions: Vec<&'a ArchivedSession>,
}

impl Manager {
    fn groups(&self) -> Vec<Group<'_>> {
        let Some(data) = &self.data else {
            return Vec::new();
        };
        let search = self.search.trim().to_lowercase();
        let mut groups = HashMap::<_, Vec<_>>::new();
        for session in &data.sessions {
            let project = session
                .project_id
                .map_or(Filter::Independent, Filter::Project);
            if (self.filter == Filter::All || self.filter == project)
                && (search.is_empty() || session.title.to_lowercase().contains(&search))
            {
                groups.entry(session.project_id).or_default().push(session);
            }
        }
        let projects = project_labels(data, |name, ordinal| format!("{name}（{ordinal}）"))
            .map(|(id, name)| (Some(id), name))
            .chain(std::iter::once((None, "独立会话".into())));
        projects
            .filter_map(|(project_id, name)| {
                groups.remove(&project_id).map(|sessions| Group {
                    project_id,
                    name,
                    sessions,
                })
            })
            .collect()
    }
}

fn render(
    managers: Query<&Manager, Changed<Manager>>,
    roots: Query<Entity, With<Rows>>,
    mut commands: Commands,
) {
    let (Ok(manager), Ok(root)) = (managers.single(), roots.single()) else {
        return;
    };
    commands.entity(root).despawn_children();
    let groups = manager.groups();
    if groups.is_empty() {
        let message = if manager.data.is_none() {
            "正在读取已归档的会话…"
        } else if manager.search.trim().is_empty() && manager.filter == Filter::All {
            "暂无已归档的会话"
        } else {
            "没有符合筛选条件的已归档会话"
        };
        commands
            .spawn_scene_with_error_handler(bsn! { Text(message) WidgetryText })
            .insert(ChildOf(root));
    }
    for group in groups {
        let name = group.name;
        let group_name = group.project_id.map_or_else(
            || "ArchiveIndependent".to_owned(),
            |id| format!("ArchiveProject/{id}"),
        );
        let section = commands.spawn_scene_with_error_handler(bsn! {
            Name({group_name.clone()})
            Node { width: percent(100), flex_direction: FlexDirection::Column, row_gap: px(4), flex_shrink: 0.0 }
            Children [ Text({name.clone()}) WidgetryText ]
        }).insert(ChildOf(root)).id();
        #[cfg(feature = "brp")]
        brp::track_group(&mut commands, section, group.project_id);
        for session in group.sessions {
            commands
                .spawn_scene_with_error_handler(row(session))
                .insert(ChildOf(section));
        }
    }
}

fn date(timestamp: u64) -> String {
    const NANOS_PER_MILLISECOND: i128 = 1_000_000;
    let utc =
        OffsetDateTime::from_unix_timestamp_nanos(i128::from(timestamp) * NANOS_PER_MILLISECOND)
            .unwrap_or_else(|reason| panic!("Invalid archive timestamp {timestamp}: {reason}"));
    let offset = UtcOffset::local_offset_at(utc)
        .unwrap_or_else(|reason| panic!("Cannot determine local date for {timestamp}: {reason}"));
    utc.to_offset(offset).date().to_string()
}

fn row(session: &ArchivedSession) -> impl Scene + use<> {
    let row = Row(session.id);
    let name = format!("ArchivedSession/{}", row.0);
    let title = session.title.clone();
    let date = date(session.updated_at);
    bsn! {
        Name({name.clone()}) template(move |_| Ok(row))
        Node { width: percent(100), align_items: AlignItems::Center, padding: UiRect::axes(px(12), px(6)), column_gap: px(12) }
        Children [
            Text({title.clone()}) WidgetryText Node { flex_grow: 1.0, min_width: px(0) }--
            Text({date.clone()}) WidgetryText Node { flex_shrink: 0.0 }--
            @actions::button(row.0, ArchiveAction::Unarchive)--
            @actions::button(row.0, ArchiveAction::Delete)
        ]
    }
}

fn native_close(
    mut events: MessageReader<WindowCloseRequested>,
    managers: Query<Entity, With<Manager>>,
    mut commands: Commands,
) {
    let Ok(root) = managers.single() else {
        events.clear();
        return;
    };
    for event in events.read() {
        let window = event.window;
        commands.queue(move |world: &mut World| {
            if widgetry_window_target(world, root) == Some(window) {
                close(world, root);
            }
        });
    }
}

fn close(world: &mut World, root: Entity) -> bool {
    if world.get::<Manager>(root).is_none() || world.get::<WindowClosePhase>(root).is_some() {
        return false;
    }
    if let Some(window) = widgetry_window_target(world, root)
        && world
            .query::<&WidgetryModalWindow>()
            .iter(world)
            .any(|dialog| dialog.parent == window)
    {
        return false;
    }
    world.entity_mut(root).insert(WindowClosePhase::Requested);
    tracing::info!("已关闭归档聊天管理窗口");
    true
}

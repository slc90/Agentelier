use super::{Choice, Filter, Manager, Row, Selector};
use agentelier_ui_chat_session::archive::{ArchiveAction, ProjectId, SessionId};
use agentelier_ui_runtime::brp::{
    BrpEntity, BrpError, BrpRegistrationPlugin, Request, register_close_button, register_method,
    track_named_entities,
};
use bevy::prelude::*;
use bevy_widgetry::{
    combo_box::WidgetryComboBoxParts,
    list_view::{WidgetryListModel, WidgetryListViewItem},
    window::widgetry_window_target,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

const SCOPE: &str = "settings.archive";

pub(super) fn install(app: &mut App) {
    if !app.is_plugin_added::<BrpRegistrationPlugin>() {
        return;
    }
    track_named_entities(
        app,
        SCOPE,
        &[
            ("ArchiveManager", "window.root"),
            ("ArchiveSearch", "search"),
            ("ArchiveProjectSelector", "project"),
            ("ArchiveResults", "results"),
            ("ArchiveScroll", "scroll"),
            ("ArchiveClearFilters", "clear"),
            ("ArchiveFeedback", "feedback"),
        ],
    );
    app.add_systems(Last, (track_window, track_selector, track_options))
        .add_observer(
            |event: On<Insert<Row>>, rows: Query<&Row>, mut commands: Commands| {
                let row = rows
                    .get(event.entity)
                    .unwrap_or_else(|reason| panic!("Missing archived chat row: {reason}"));
                commands
                    .entity(event.entity)
                    .insert(BrpEntity::new(SCOPE, format!("session/{}", row.0)));
            },
        );
    app.add_observer(
        |event: On<Insert<super::actions::ActionButton>>,
         buttons: Query<&super::actions::ActionButton>,
         mut commands: Commands| {
            let button = buttons
                .get(event.entity)
                .unwrap_or_else(|reason| panic!("Missing archive action button: {reason}"));
            let action = match button.action {
                ArchiveAction::Unarchive => "unarchive",
                ArchiveAction::Delete => "delete",
            };
            commands.entity(event.entity).insert(BrpEntity::new(
                SCOPE,
                format!("session/{}/{action}", button.id),
            ));
        },
    );
    register_method(
        app,
        "settings_archive_unarchive",
        "Request restoring a visible archived session. Returns whether the request was submitted.",
        |In(params): Request<SessionParams>, world: &mut World| {
            Ok(super::actions::request(
                world,
                params?.id,
                ArchiveAction::Unarchive,
            ))
        },
    );
    register_method(
        app,
        "settings_archive_delete",
        "Request deletion confirmation for a visible archived session. Returns whether the request was submitted.",
        |In(params): Request<SessionParams>, world: &mut World| {
            Ok(super::actions::request(
                world,
                params?.id,
                ArchiveAction::Delete,
            ))
        },
    );
    register_method(
        app,
        "settings_archive_state",
        "Read the archive manager's search, selected project and matching groups in display order.",
        state,
    );
    register_method(
        app,
        "settings_archive_clear_filters",
        "Clear the archive search and show all projects.",
        |In(params): Request, world: &mut World| {
            params?;
            Ok(super::clear_filters(world))
        },
    );
    register_method(
        app,
        "settings_archive_close",
        "Close the archive manager.",
        |In(params): Request, world: &mut World| {
            params?;
            let root = world
                .query_filtered::<Entity, With<Manager>>()
                .single(world)
                .ok();
            Ok(root.is_some_and(|root| super::close(world, root)))
        },
    );
}

pub(super) fn track_group(commands: &mut Commands, section: Entity, project: Option<ProjectId>) {
    let id = project.map_or_else(|| "independent".into(), |id| id.to_string());
    commands
        .entity(section)
        .insert(BrpEntity::new(SCOPE, format!("group/{id}")));
}

fn track_window(roots: Query<Entity, Added<Manager>>, mut commands: Commands) {
    for root in &roots {
        commands.queue(move |world: &mut World| {
            let native = widgetry_window_target(world, root)
                .unwrap_or_else(|| panic!("Missing archive manager window"));
            world
                .entity_mut(native)
                .insert(BrpEntity::new(SCOPE, "window.native"));
            register_close_button(world, root, SCOPE);
        });
    }
}

fn track_selector(
    selectors: Query<&WidgetryComboBoxParts, (With<Selector>, Changed<WidgetryComboBoxParts>)>,
    mut commands: Commands,
) {
    for parts in &selectors {
        commands
            .entity(parts.trigger)
            .try_insert(BrpEntity::new(SCOPE, "project.trigger"));
        commands
            .entity(parts.list)
            .try_insert(BrpEntity::new(SCOPE, "project.options"));
    }
}

fn track_options(
    managers: Query<&Manager>,
    selectors: Query<&WidgetryComboBoxParts, With<Selector>>,
    models: Query<&WidgetryListModel<Choice>>,
    changed: Query<(Entity, &WidgetryListViewItem), Changed<WidgetryListViewItem>>,
    parents: Query<&ChildOf>,
    mut commands: Commands,
) {
    let (Ok(manager), Ok(parts)) = (managers.single(), selectors.single()) else {
        return;
    };
    let model = models
        .get(manager.model)
        .unwrap_or_else(|reason| panic!("Missing archive project options: {reason}"));
    for (row, item) in &changed {
        if parents.iter_ancestors(row).any(|p| p == parts.list)
            && let Some(choice) = model.get_by_id(item.id)
        {
            commands.entity(row).try_insert(BrpEntity::new(
                SCOPE,
                format!("project.option/{}", filter_key(choice.0)),
            ));
        }
    }
}

fn filter_key(filter: Filter) -> String {
    match filter {
        Filter::All => "all".into(),
        Filter::Independent => "independent".into(),
        Filter::Project(id) => id.to_string(),
    }
}

#[derive(Serialize, JsonSchema)]
struct View {
    search: String,
    filter: String,
    groups: Vec<GroupView>,
    feedback: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SessionParams {
    #[schemars(with = "String")]
    id: SessionId,
}

#[derive(Serialize, JsonSchema)]
struct GroupView {
    project_id: Option<String>,
    name: String,
    sessions: Vec<SessionView>,
}

#[derive(Serialize, JsonSchema)]
struct SessionView {
    id: String,
    title: String,
    date: String,
}

fn state(
    In(params): Request,
    managers: Query<&Manager>,
    feedback: Query<&Text, With<super::actions::Feedback>>,
) -> Result<Option<View>, BrpError> {
    params?;
    Ok(managers.single().ok().map(|manager| View {
        search: manager.search.clone(),
        filter: filter_key(manager.filter),
        feedback: feedback
            .single()
            .unwrap_or_else(|reason| panic!("Missing archive feedback: {reason}"))
            .0
            .clone(),
        groups: manager
            .groups()
            .into_iter()
            .map(|group| GroupView {
                project_id: group.project_id.map(|id| id.to_string()),
                name: group.name,
                sessions: group
                    .sessions
                    .iter()
                    .map(|s| SessionView {
                        id: s.id.to_string(),
                        title: s.title.clone(),
                        date: super::date(s.updated_at),
                    })
                    .collect(),
            })
            .collect(),
    }))
}

use crate::{
    Records,
    history::{
        CollapsedGroups, Group, GroupContent, flat_button, group_button, section_button,
        sidebar_icon,
    },
};
use agentelier_bridge_connection::{Project, ProjectId};
use bevy::{asset::AssetPath, prelude::*, ui_widgets::Activate};
use bevy_widgetry::{icon::WidgetryIcon, scene::WidgetrySceneCommandsExt, text::WidgetryText};
use bevy_widgetry_asset::BuiltinIcon;
use tracing::error;

#[cfg(feature = "brp")]
mod brp;
pub(super) mod directory;

#[derive(Default, Resource)]
pub(super) struct Projects {
    pub(super) entries: Vec<Project>,
    load_error: Option<String>,
}

impl Projects {
    fn get(&self, id: ProjectId) -> Option<&Project> {
        self.entries.iter().find(|project| project.id == id)
    }

    fn replace(&mut self, project: Project) {
        let entry = self
            .entries
            .iter_mut()
            .find(|entry| entry.id == project.id)
            .unwrap_or_else(|| panic!("Missing updated project {}", project.id));
        *entry = project;
    }

    fn insert(&mut self, project: Project) {
        let position = self
            .entries
            .partition_point(|p| p.newest_first() < project.newest_first());
        self.entries.insert(position, project);
    }
}

pub(super) fn get(world: &World, id: ProjectId) -> Option<&Project> {
    world.resource::<Projects>().get(id)
}

pub(super) fn create(world: &mut World, name: &str) -> std::io::Result<()> {
    let project = world.resource::<Records>().projects.create(name)?;
    tracing::info!(project_id = %project.id, "已创建项目");
    world.resource_mut::<Projects>().insert(project);
    Ok(())
}

pub(super) fn rename(world: &mut World, id: ProjectId, name: &str) -> std::io::Result<()> {
    let project = world.resource::<Records>().projects.rename(id, name)?;
    tracing::info!(project_id = %id, "已保存项目名称");
    world.resource_mut::<Projects>().replace(project);
    Ok(())
}

#[derive(Component)]
struct Rows {
    open_folder: AssetPath<'static>,
    add_icon: AssetPath<'static>,
}

#[derive(Component)]
struct NewChat(ProjectId);

#[derive(Component, Clone)]
struct ProjectFolder {
    project: ProjectId,
    open: AssetPath<'static>,
}

impl ProjectFolder {
    fn path(&self, collapsed: &CollapsedGroups) -> AssetPath<'static> {
        if collapsed.expanded(Group::Project(self.project)) {
            self.open.clone()
        } else {
            BuiltinIcon::FileDialogFolder.path()
        }
    }
}

pub(super) fn install(app: &mut App) {
    app.init_resource::<Projects>()
        .add_systems(Startup, load)
        .add_systems(
            Update,
            (
                populate.before(crate::history::populate),
                sync_folders.run_if(resource_changed::<CollapsedGroups>),
            )
                .chain(),
        );
    directory::install(app);
    #[cfg(feature = "brp")]
    brp::install(app);
}

fn load(records: Res<Records>, mut projects: ResMut<Projects>) {
    match records.projects.list() {
        Ok(entries) => projects.entries = entries,
        Err(reason) => {
            error!(error = %reason, "读取项目列表失败");
            projects.load_error = Some(format!("无法读取项目列表：{reason}"));
        }
    }
}

pub(super) fn section(
    add_icon: AssetPath<'static>,
    open_folder: AssetPath<'static>,
) -> impl SceneList {
    let new_chat_icon = add_icon.clone();
    bsn_list! {
        Node { width: percent(100), align_items: AlignItems::Center, column_gap: px(4) }
        Children [
            Name("ProjectsToggle") @section_button(Group::Projects, "项目")
            Node { width: Val::Auto, flex_grow: 1.0 }--
            Name("ProjectCreate") @flat_button(JustifyContent::Center, bsn_list! {
                @sidebar_icon(add_icon, 16)
            })
            template(|_| Ok(AccessibleLabel::new("创建项目")))
            Node { width: px(32), height: px(32), padding: UiRect::ZERO }
            on(crate::naming::open_clicked)
        ]--
        Name("ProjectList") template(move |_| Ok(Rows {
            open_folder: open_folder.clone(),
            add_icon: new_chat_icon.clone(),
        }))
        template(|_| Ok(GroupContent(Group::Projects)))
        Node { width: percent(100), flex_direction: FlexDirection::Column, flex_shrink: 0.0, row_gap: px(3) }
    }
}

fn populate(
    projects: Res<Projects>,
    collapsed: Res<CollapsedGroups>,
    roots: Query<(Entity, Ref<Rows>)>,
    mut commands: Commands,
) {
    for (root, rows) in &roots {
        if !projects.is_changed() && !rows.is_added() {
            continue;
        }
        commands.entity(root).despawn_children();
        if let Some(reason) = &projects.load_error {
            commands
                .spawn_scene_with_error_handler(bsn! {
                    Name("ProjectListError") Text({reason.clone()}) WidgetryText
                })
                .insert(ChildOf(root));
        }
        for project in &projects.entries {
            let id = project.id;
            let group = Group::Project(id);
            let folder = ProjectFolder {
                project: project.id,
                open: rows.open_folder.clone(),
            };
            let path = folder.path(&collapsed);
            let icon = bsn_list! {
                @sidebar_icon(path, 16) template(move |_| Ok(folder.clone()))
            };
            let new_chat_label = format!("在「{}」中新建聊天", project.name);
            commands
                .spawn_scene_with_error_handler(bsn! {
                    Node { flex_direction: FlexDirection::Column, flex_shrink: 0.0, padding: UiRect::left(px(12)) }
                    Children [
                        Node { width: percent(100), align_items: AlignItems::Center, column_gap: px(4) }
                        Children [
                            @group_button(group, &project.name, icon)
                            Node { width: Val::Auto, flex_grow: 1.0, flex_shrink: 1.0 }--
                            @crate::history::indicator::project(id)--
                            @crate::row_menu::button(crate::row_menu::Target::Project(id), &project.name)--
                            @flat_button(JustifyContent::Center, bsn_list! {
                                @sidebar_icon(rows.add_icon.clone(), 16)
                            })
                            template(move |_| Ok(NewChat(id)))
                            template(move |_| Ok(AccessibleLabel::new(new_chat_label.clone())))
                            Node { width: px(32), height: px(32), padding: UiRect::ZERO }
                            on(new_chat_clicked)
                        ]--
                        template(move |_| Ok(GroupContent(group)))
                        Node { flex_direction: FlexDirection::Column, flex_shrink: 0.0,
                            row_gap: px(3), padding: UiRect::left(px(12)) }
                    ]
                })
                .insert(ChildOf(root));
        }
    }
}

fn new_chat_clicked(event: On<Activate>, buttons: Query<&NewChat>, mut commands: Commands) {
    let id = buttons
        .get(event.entity)
        .unwrap_or_else(|reason| panic!("Missing project chat button: {reason}"))
        .0;
    commands.queue(move |world: &mut World| {
        crate::prepare(world, Some(id));
    });
}

fn sync_folders(
    collapsed: Res<CollapsedGroups>,
    folders: Query<(Entity, &ProjectFolder, &WidgetryIcon)>,
    mut commands: Commands,
) {
    for (entity, folder, icon) in &folders {
        let path = folder.path(&collapsed);
        if icon.path() != Some(&path) {
            WidgetryIcon::set_svg(&mut commands, entity, path);
        }
    }
}

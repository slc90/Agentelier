use agentelier_bridge_connection::ProjectId;
use agentelier_ui_chat_session::Projects;
use agentelier_ui_navigation_sidebar::{
    CollapsedGroups, Group, GroupContent, SIDEBAR_LEVEL_INDENT, group_button, section_button,
    sidebar_action, sidebar_icon,
};
use bevy::{asset::AssetPath, prelude::*, ui_widgets::Activate};
use bevy_widgetry::{icon::WidgetryIcon, scene::WidgetrySceneCommandsExt, text::WidgetryText};
use bevy_widgetry_asset::BuiltinIcon;

#[cfg(feature = "brp")]
mod brp;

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
    app.add_systems(
        Update,
        (
            populate.before(agentelier_ui_navigation_sessions::SessionsPopulate),
            sync_folders.run_if(resource_changed::<CollapsedGroups>),
        )
            .chain(),
    );
    #[cfg(feature = "brp")]
    brp::install(app);
}

pub(super) fn section(
    add_icon: AssetPath<'static>,
    open_folder: AssetPath<'static>,
) -> impl SceneList {
    let new_chat_icon = add_icon.clone();
    bsn_list! {
        Name("ProjectsToggle") @section_button(Group::Projects, "项目")
        Children [
            Name("ProjectCreate") @sidebar_action(add_icon)
            template(|_| Ok(AccessibleLabel::new("创建项目")))
            on(|_: On<Activate>, mut names: MessageWriter<agentelier_ui_chat_session::NameRequest>| {
                names.write(agentelier_ui_chat_session::NameRequest::CreateProject);
            })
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
        if let Some(reason) = projects.load_error() {
            commands
                .spawn_scene_with_error_handler(bsn! {
                    Name("ProjectListError") Text({reason.to_owned()}) WidgetryText
                })
                .insert(ChildOf(root));
        }
        for project in projects.entries() {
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
                    Node { flex_direction: FlexDirection::Column, flex_shrink: 0.0,
                        padding: UiRect::left(px(SIDEBAR_LEVEL_INDENT)) }
                    Children [
                        @group_button(group, &project.name, icon)
                        Children [
                            @agentelier_ui_navigation_sessions::project_indicator(id)--
                            @agentelier_ui_navigation_sidebar::menu_button(agentelier_ui_navigation_sidebar::Target::Project(id), &project.name)--
                            @sidebar_action(rows.add_icon.clone())
                            template(move |_| Ok(NewChat(id)))
                            template(move |_| Ok(AccessibleLabel::new(new_chat_label.clone())))
                            on(new_chat_clicked)
                        ]--
                        template(move |_| Ok(GroupContent(group)))
                        Node { flex_direction: FlexDirection::Column, flex_shrink: 0.0,
                            row_gap: px(3), padding: UiRect::left(px(SIDEBAR_LEVEL_INDENT)) }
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
        agentelier_ui_chat_session::prepare(world, Some(id));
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

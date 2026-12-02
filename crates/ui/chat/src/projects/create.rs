use super::Projects;
use crate::{
    Records,
    history::{flat_button, label},
};
use agentelier_bridge_connection::ProjectId;
use agentelier_ui_runtime::{
    AgentHost,
    window::{FinishWindowClosing, WindowClosePhase, WindowClosingPlugin, modal},
};
use bevy::{
    prelude::*,
    text::EditableText,
    ui::InteractionDisabled,
    ui_widgets::Activate,
    window::{CursorSystems, PrimaryWindow, WindowCloseRequested},
};
use bevy_widgetry::{
    button::WidgetryButton,
    scene::spawn_scene,
    text::WidgetryText,
    text_field::{WidgetryTextField, WidgetryTextFieldHeadless},
    window::{WidgetryWindowInitialFocus, widgetry_window_target},
};
use tracing::{error, info};

const WINDOW_SIZE: (u32, u32) = (440, 250);

#[derive(Component, Clone, Copy)]
pub(super) enum ProjectDialog {
    Create,
    Rename(ProjectId),
}

impl ProjectDialog {
    fn title(self) -> &'static str {
        match self {
            Self::Create => "创建项目",
            Self::Rename(_) => "重命名项目",
        }
    }
}

#[derive(Component, FromTemplate, Clone, Copy)]
struct Form {
    name: Entity,
    confirm: Entity,
    feedback: Entity,
}

pub(super) fn install(app: &mut App) {
    if !app.is_plugin_added::<WindowClosingPlugin>() {
        app.add_plugins(WindowClosingPlugin);
    }
    app.add_systems(Update, enable_confirm).add_systems(
        Last,
        native_close
            .after(CursorSystems::Update)
            .before(FinishWindowClosing),
    );
}

pub(super) fn open_clicked(_: On<Activate>, mut commands: Commands) {
    commands.queue(|world: &mut World| {
        open(world);
    });
}

pub(super) fn open(world: &mut World) -> bool {
    open_dialog(world, ProjectDialog::Create, String::new())
}

pub(super) fn open_rename(world: &mut World, id: ProjectId) -> bool {
    let Some(project) = world.resource::<Projects>().get(id) else {
        return false;
    };
    let name = project.name.clone();
    open_dialog(world, ProjectDialog::Rename(id), name)
}

fn open_dialog(world: &mut World, mode: ProjectDialog, name: String) -> bool {
    if world.resource::<AgentHost>().is_closing()
        || world.query::<&ProjectDialog>().iter(world).next().is_some()
    {
        return false;
    }
    let parent = world
        .query_filtered::<Entity, With<PrimaryWindow>>()
        .single(world)
        .unwrap_or_else(|reason| panic!("Cannot find the primary window: {reason}"));
    spawn_scene(world, dialog(parent, mode, name))
        .unwrap_or_else(|reason| panic!("Cannot open the project dialog: {reason}"));
    true
}

fn dialog(parent: Entity, mode: ProjectDialog, name: String) -> impl Scene {
    let (prefix, field_name, confirm_label) = match mode {
        ProjectDialog::Create => ("ProjectCreate", "ProjectName", "创建"),
        ProjectDialog::Rename(_) => ("ProjectRename", "ProjectRenameName", "保存"),
    };
    bsn! {
        Name({format!("{prefix}Dialog")}) template(move |_| Ok(mode))
        @modal(parent, mode.title(), WINDOW_SIZE, bsn_list! {
            Form { name: #Field, confirm: #Confirm, feedback: #Feedback }
            Node { width: percent(100), height: percent(100), flex_direction: FlexDirection::Column, padding: UiRect::all(px(20)), row_gap: px(8) }
            Children [
                Text("项目名称") WidgetryText--
                #Field Name(field_name) @WidgetryTextField { @value: {name.clone()} }
                WidgetryWindowInitialFocus(0) template(|_| Ok(AccessibleLabel::new("项目名称")))
                Node { width: percent(100) }--
                #Feedback Name({format!("{prefix}Feedback")}) Text("") WidgetryText
                Node { flex_grow: 1.0, min_height: px(0) }--
                Node { justify_content: JustifyContent::End, column_gap: px(8), flex_shrink: 0.0 }
                Children [
                    Name({format!("{prefix}Cancel")}) @flat_button(JustifyContent::Center, bsn_list! { @label("取消") })
                    Node { width: Val::Auto }
                    on(|_: On<Activate>, mut commands: Commands| commands.queue(|world: &mut World| { cancel(world); }))--
                    #Confirm Name({format!("{prefix}Confirm")}) @WidgetryButton {
                        @children: {Some(Box::new(bsn_list! { @label(confirm_label) }) as Box<dyn SceneList>)},
                    }
                    InteractionDisabled
                    on(|_: On<Activate>, mut commands: Commands| commands.queue(|world: &mut World| { confirm(world); }))
                ]
            ]
        })
    }
}

fn enable_confirm(
    forms: Query<&Form>,
    fields: Query<&WidgetryTextFieldHeadless>,
    editors: Query<&EditableText>,
    disabled: Query<(), With<InteractionDisabled>>,
    mut commands: Commands,
) {
    for form in &forms {
        let field = fields
            .get(form.name)
            .unwrap_or_else(|reason| panic!("Missing project name field: {reason}"));
        let editor = editors
            .get(field.editor)
            .unwrap_or_else(|reason| panic!("Missing project name editor: {reason}"));
        let blank = editor.value().chars().all(char::is_whitespace);
        if blank != disabled.contains(form.confirm) {
            if blank {
                commands.entity(form.confirm).insert(InteractionDisabled);
            } else {
                commands
                    .entity(form.confirm)
                    .remove::<InteractionDisabled>();
            }
        }
    }
}

pub(super) fn active_dialog(world: &mut World) -> Option<(Entity, ProjectDialog)> {
    world
        .query_filtered::<(Entity, &ProjectDialog), Without<WindowClosePhase>>()
        .single(world)
        .ok()
        .map(|(root, mode)| (root, *mode))
}

pub(super) fn confirm(world: &mut World) -> bool {
    let Some((root, mode)) = active_dialog(world) else {
        return false;
    };
    if world.resource::<AgentHost>().is_closing() {
        return false;
    }
    let form = *world
        .query::<&Form>()
        .single(world)
        .unwrap_or_else(|reason| panic!("Missing project form: {reason}"));
    let name = WidgetryTextFieldHeadless::text(world, form.name)
        .unwrap_or_else(|reason| panic!("Cannot read project name: {reason}"));
    if name.trim().is_empty() {
        return false;
    }
    let records = &world.resource::<Records>().projects;
    let saved = match mode {
        ProjectDialog::Create => records.create(&name),
        ProjectDialog::Rename(id) => records.rename(id, &name),
    };
    match saved {
        Ok(project) => {
            let mut projects = world.resource_mut::<Projects>();
            match mode {
                ProjectDialog::Create => {
                    info!(project_id = %project.id, "已创建项目");
                    projects.insert(project);
                }
                ProjectDialog::Rename(id) => {
                    info!(project_id = %id, "已保存项目名称");
                    projects.replace(project);
                }
            }
            world.entity_mut(root).insert(WindowClosePhase::Requested);
            true
        }
        Err(reason) => {
            error!(action = mode.title(), error = %reason, "保存项目名称失败");
            world
                .get_mut::<Text>(form.feedback)
                .unwrap_or_else(|| panic!("Missing project name feedback"))
                .0 = format!("无法{}：{reason}", mode.title());
            false
        }
    }
}

pub(super) fn cancel(world: &mut World) -> bool {
    let Some((root, mode)) = active_dialog(world) else {
        return false;
    };
    world.entity_mut(root).insert(WindowClosePhase::Requested);
    info!(action = mode.title(), "已取消项目名称编辑");
    true
}

fn native_close(mut requests: MessageReader<WindowCloseRequested>, mut commands: Commands) {
    for request in requests.read() {
        let native = request.window;
        commands.queue(move |world: &mut World| {
            if let Some((root, _)) = active_dialog(world)
                && widgetry_window_target(world, root) == Some(native)
            {
                cancel(world);
            }
        });
    }
}

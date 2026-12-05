use crate::{history::label, projects};
use agentelier_bridge_connection::{ProjectId, SessionId};
use agentelier_ui_agent_host::AgentHost;
use agentelier_ui_chat_session::History;
use agentelier_ui_runtime::window::{
    FinishWindowClosing, WindowClosePhase, WindowClosingPlugin, modal,
};
use agentelier_ui_shell::flat_button::flat_button;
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

#[cfg(feature = "brp")]
mod brp;

const WINDOW_SIZE: (u32, u32) = (440, 250);

#[derive(Component, Clone, Copy)]
pub(super) enum NameDialog {
    CreateProject,
    RenameProject(ProjectId),
    RenameSession(SessionId),
}

impl NameDialog {
    fn title(self) -> &'static str {
        match self {
            Self::CreateProject => "创建项目",
            Self::RenameProject(_) => "重命名项目",
            Self::RenameSession(_) => "重命名会话",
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
    #[cfg(feature = "brp")]
    brp::install(app);
    app.add_systems(Update, enable_confirm).add_systems(
        Last,
        native_close
            .after(CursorSystems::Update)
            .before(FinishWindowClosing),
    );
}

pub(super) fn open_clicked(_: On<Activate>, mut commands: Commands) {
    commands.queue(|world: &mut World| {
        NameDialog::CreateProject.open(world);
    });
}

impl NameDialog {
    pub(super) fn open(self, world: &mut World) -> bool {
        if world.resource::<AgentHost>().is_closing() || projects::directory::editor_open(world) {
            return false;
        }
        let name = match self {
            Self::CreateProject => String::new(),
            Self::RenameProject(id) => {
                let Some(project) = agentelier_ui_chat_session::projects::get(world, id) else {
                    return false;
                };
                project.name.clone()
            }
            Self::RenameSession(id) => {
                let history = world.resource::<History>();
                let Some(entry) = history
                    .entries()
                    .iter()
                    .find(|entry| entry.id == id && !entry.archived)
                else {
                    return false;
                };
                entry.title.clone()
            }
        };
        let parent = world
            .query_filtered::<Entity, With<PrimaryWindow>>()
            .single(world)
            .unwrap_or_else(|reason| panic!("Cannot find the primary window: {reason}"));
        spawn_scene(world, dialog(parent, self, name))
            .unwrap_or_else(|reason| panic!("Cannot open the name dialog: {reason}"));
        true
    }
}

fn dialog(parent: Entity, mode: NameDialog, name: String) -> impl Scene {
    let (prefix, field_name, field_label, confirm_label) = match mode {
        NameDialog::CreateProject => ("ProjectCreate", "ProjectName", "项目名称", "创建"),
        NameDialog::RenameProject(_) => ("ProjectRename", "ProjectRenameName", "项目名称", "保存"),
        NameDialog::RenameSession(_) => ("SessionRename", "SessionRenameName", "会话名称", "保存"),
    };
    bsn! {
        Name({format!("{prefix}Dialog")}) template(move |_| Ok(mode))
        @modal(parent, mode.title(), WINDOW_SIZE, bsn_list! {
            Form { name: #Field, confirm: #Confirm, feedback: #Feedback }
            Node { width: percent(100), height: percent(100), flex_direction: FlexDirection::Column, padding: UiRect::all(px(20)), row_gap: px(8) }
            Children [
                Text(field_label) WidgetryText--
                #Field Name(field_name) @WidgetryTextField { @value: {name.clone()} }
                WidgetryWindowInitialFocus(0) template(move |_| Ok(AccessibleLabel::new(field_label)))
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
            .unwrap_or_else(|reason| panic!("Missing name field: {reason}"));
        let editor = editors
            .get(field.editor)
            .unwrap_or_else(|reason| panic!("Missing name editor: {reason}"));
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

fn active_dialog(world: &mut World) -> Option<(Entity, NameDialog)> {
    world
        .query_filtered::<(Entity, &NameDialog), Without<WindowClosePhase>>()
        .single(world)
        .ok()
        .map(|(root, mode)| (root, *mode))
}

fn confirm(world: &mut World) -> bool {
    let Some((root, mode)) = active_dialog(world) else {
        return false;
    };
    if world.resource::<AgentHost>().is_closing() {
        return false;
    }
    let form = *world
        .query::<&Form>()
        .single(world)
        .unwrap_or_else(|reason| panic!("Missing name form: {reason}"));
    let name = WidgetryTextFieldHeadless::text(world, form.name)
        .unwrap_or_else(|reason| panic!("Cannot read name: {reason}"));
    if name.trim().is_empty() {
        return false;
    }
    let saved = match mode {
        NameDialog::CreateProject => agentelier_ui_chat_session::projects::create(world, &name),
        NameDialog::RenameProject(id) => {
            agentelier_ui_chat_session::projects::rename(world, id, &name)
        }
        NameDialog::RenameSession(id) => agentelier_ui_chat_session::rename(world, id, &name),
    };
    match saved {
        Ok(()) => {
            world.entity_mut(root).insert(WindowClosePhase::Requested);
            true
        }
        Err(reason) => {
            error!(action = mode.title(), error = %reason, "保存名称失败");
            world
                .get_mut::<Text>(form.feedback)
                .unwrap_or_else(|| panic!("Missing name feedback"))
                .0 = format!("无法{}：{reason}", mode.title());
            false
        }
    }
}

fn cancel(world: &mut World) -> bool {
    let Some((root, mode)) = active_dialog(world) else {
        return false;
    };
    world.entity_mut(root).insert(WindowClosePhase::Requested);
    info!(action = mode.title(), "已取消名称编辑");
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

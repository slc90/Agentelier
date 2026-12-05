use agentelier_ui_agent_host::AgentHost;
use agentelier_ui_chat_session::{Chat, RecordEditor, editor_open};
use agentelier_ui_chat_session::{DeleteRequest, History, RecordTarget as Target, deletion};
use agentelier_ui_runtime::window::{
    FinishWindowClosing, WindowClosePhase, WindowClosingPlugin, modal,
};
use agentelier_ui_shell::flat_button::{flat_button, label};
use agentelier_ui_theme::destructive_button_colors;
use bevy::{
    prelude::*,
    text::LineBreak,
    ui_widgets::Activate,
    window::{CursorSystems, PrimaryWindow, WindowCloseRequested},
};
use bevy_widgetry::{
    button::WidgetryButton,
    scene::spawn_scene,
    scroll_area::WidgetryScrollArea,
    text::WidgetryText,
    window::{WidgetryWindowInitialFocus, widgetry_window_target},
};

#[derive(Component, Clone, Copy)]
pub(super) struct DeleteDialog(Target);

#[derive(Component)]
struct Feedback;

pub(super) fn install(app: &mut App) {
    if !app.is_plugin_added::<WindowClosingPlugin>() {
        app.add_plugins(WindowClosingPlugin);
    }
    app.add_message::<DeleteRequest>()
        .add_systems(Update, open_requested)
        .add_systems(
            Last,
            native_close
                .after(CursorSystems::Update)
                .before(FinishWindowClosing),
        );
}

fn open_requested(mut requests: MessageReader<DeleteRequest>, mut commands: Commands) {
    for &DeleteRequest(target) in requests.read() {
        commands.queue(move |world: &mut World| {
            from_sidebar(world, target);
        });
    }
}

pub(super) fn from_sidebar(world: &mut World, target: Target) -> bool {
    if let Target::Session(id) = target
        && !world
            .resource::<History>()
            .entries()
            .iter()
            .any(|entry| entry.id == id && !entry.archived)
    {
        return false;
    }
    let parent = world
        .query_filtered::<Entity, With<PrimaryWindow>>()
        .single(world)
        .unwrap_or_else(|reason| panic!("Cannot find the primary window: {reason}"));
    match open(world, target, parent) {
        Ok(()) => true,
        Err(reason) => {
            world.resource_mut::<Chat>().set_feedback(reason);
            false
        }
    }
}

pub(super) fn open(world: &mut World, target: Target, parent: Entity) -> Result<(), String> {
    if world.resource::<AgentHost>().is_closing() || editor_open(world) {
        return Err("目前无法打开删除确认窗口".into());
    }
    let (title, prompt) = match target {
        Target::Session(id) => {
            deletion::check(world, id)?;
            let entry = world
                .resource::<History>()
                .entries()
                .iter()
                .find(|entry| entry.id == id)
                .ok_or_else(|| "找不到要删除的会话".to_owned())?;
            (
                "永久删除会话",
                format!("确定永久删除「{}」及其全部聊天记录吗？", entry.title),
            )
        }
        Target::Project(id) => {
            deletion::check_project(world, id)?;
            let project = agentelier_ui_chat_session::projects::get(world, id)
                .ok_or_else(|| "找不到要删除的项目".to_owned())?;
            (
                "永久删除项目",
                format!(
                    "确定永久删除项目「{}」吗？项目中的所有聊天（包括已归档的聊天）都将一并删除。",
                    project.name
                ),
            )
        }
    };
    spawn_scene(world, dialog(parent, DeleteDialog(target), title, prompt))
        .unwrap_or_else(|reason| panic!("Cannot open delete confirmation: {reason}"));
    Ok(())
}

fn dialog(parent: Entity, target: DeleteDialog, title: &'static str, prompt: String) -> impl Scene {
    bsn! {
        Name("DeleteDialog") RecordEditor template(move |_| Ok(target))
        @modal(parent, title, (440, 220), bsn_list! {
            Node { width: percent(100), height: percent(100), flex_direction: FlexDirection::Column, padding: UiRect::all(px(16)), row_gap: px(8) }
            Children [
                @WidgetryScrollArea { @children: bsn_list! {
                    Node { width: percent(100), flex_direction: FlexDirection::Column, row_gap: px(8) }
                    Children [
                        Name("DeletePrompt") Text({prompt.clone()}) WidgetryText TextLayout { linebreak: LineBreak::WordOrCharacter }--
                        Name("DeleteFeedback") template(|_| Ok(Feedback)) Text("") WidgetryText TextLayout { linebreak: LineBreak::WordOrCharacter }
                    ]
                } }
                Node { flex_grow: 1.0, min_height: px(0) }--
                Node { justify_content: JustifyContent::End, column_gap: px(8), flex_shrink: 0.0 }
                Children [
                    Name("DeleteCancel") WidgetryWindowInitialFocus(0)
                    @flat_button(JustifyContent::Center, bsn_list! { @label("取消") })
                    Node { width: Val::Auto }
                    on(|_: On<Activate>, mut commands: Commands| commands.queue(|world: &mut World| { cancel(world); }))--
                    Name("DeleteConfirm") @WidgetryButton {
                        @colors: {destructive_button_colors()},
                        @children: {Some(Box::new(bsn_list! { @label("永久删除") }) as Box<dyn SceneList>)}
                    }
                    on(|_: On<Activate>, mut commands: Commands| commands.queue(|world: &mut World| { confirm(world); }))
                ]
            ]
        })
    }
}

fn active(world: &mut World) -> Option<(Entity, DeleteDialog)> {
    world
        .query_filtered::<(Entity, &DeleteDialog), Without<WindowClosePhase>>()
        .single(world)
        .ok()
        .map(|(root, target)| (root, *target))
}

pub(super) fn cancel(world: &mut World) -> bool {
    let Some((root, target)) = active(world) else {
        return false;
    };
    world.entity_mut(root).insert(WindowClosePhase::Requested);
    match target.0 {
        Target::Session(id) => tracing::info!(session = %id, "已取消删除会话"),
        Target::Project(id) => tracing::info!(project_id = %id, "已取消删除项目"),
    }
    true
}

pub(super) fn confirm(world: &mut World) -> bool {
    let Some((root, target)) = active(world) else {
        return false;
    };
    if world.resource::<AgentHost>().is_closing() {
        return false;
    }
    let result = match target.0 {
        Target::Session(id) => deletion::delete(world, id),
        Target::Project(id) => deletion::delete_project(world, id),
    };
    match result {
        Ok(()) => {
            world.entity_mut(root).insert(WindowClosePhase::Requested);
            true
        }
        Err(reason) => {
            world
                .query_filtered::<&mut Text, With<Feedback>>()
                .single_mut(world)
                .unwrap_or_else(|error| panic!("Missing delete feedback: {error}"))
                .0 = reason;
            false
        }
    }
}

fn native_close(mut requests: MessageReader<WindowCloseRequested>, mut commands: Commands) {
    for request in requests.read() {
        let native = request.window;
        commands.queue(move |world: &mut World| {
            if let Some((root, _)) = active(world)
                && widgetry_window_target(world, root) == Some(native)
            {
                cancel(world);
            }
        });
    }
}

use crate::{
    Chat, deletion,
    history::{History, flat_button, label},
    projects::directory::editor_open,
};
use agentelier_bridge_connection::SessionId;
use agentelier_ui_runtime::{
    AgentHost,
    window::{FinishWindowClosing, WindowClosePhase, modal},
};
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

#[cfg(feature = "brp")]
mod brp;

#[derive(Component, Clone, Copy)]
pub(super) struct DeleteDialog(SessionId);

#[derive(Component)]
struct Feedback;

pub(super) fn install(app: &mut App) {
    app.add_systems(
        Last,
        native_close
            .after(CursorSystems::Update)
            .before(FinishWindowClosing),
    );
    #[cfg(feature = "brp")]
    brp::install(app);
}

pub(super) fn from_sidebar(world: &mut World, id: SessionId) -> bool {
    if !world
        .resource::<History>()
        .entries
        .iter()
        .any(|entry| entry.id == id && !entry.archived)
    {
        return false;
    }
    let parent = world
        .query_filtered::<Entity, With<PrimaryWindow>>()
        .single(world)
        .unwrap_or_else(|reason| panic!("Cannot find the primary window: {reason}"));
    match open(world, id, parent) {
        Ok(()) => true,
        Err(reason) => {
            world.resource_mut::<Chat>().feedback = reason;
            false
        }
    }
}

pub(super) fn open(world: &mut World, id: SessionId, parent: Entity) -> Result<(), String> {
    if world.resource::<AgentHost>().is_closing() || editor_open(world) {
        return Err("目前无法打开删除确认窗口".into());
    }
    deletion::check(world, id)?;
    let entry = world
        .resource::<History>()
        .entries
        .iter()
        .find(|entry| entry.id == id)
        .ok_or_else(|| "找不到要删除的会话".to_owned())?;
    let prompt = format!("确定永久删除「{}」及其全部聊天记录吗？", entry.title);
    spawn_scene(world, dialog(parent, DeleteDialog(id), prompt))
        .unwrap_or_else(|reason| panic!("Cannot open delete confirmation: {reason}"));
    Ok(())
}

fn dialog(parent: Entity, target: DeleteDialog, prompt: String) -> impl Scene {
    bsn! {
        Name("DeleteDialog") template(move |_| Ok(target))
        @modal(parent, "永久删除会话", (440, 220), bsn_list! {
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

fn cancel(world: &mut World) -> bool {
    let Some((root, target)) = active(world) else {
        return false;
    };
    world.entity_mut(root).insert(WindowClosePhase::Requested);
    tracing::info!(session = %target.0, "已取消删除会话");
    true
}

fn confirm(world: &mut World) -> bool {
    let Some((root, target)) = active(world) else {
        return false;
    };
    if world.resource::<AgentHost>().is_closing() {
        return false;
    }
    match deletion::delete(world, target.0) {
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

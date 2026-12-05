use super::{Manager, Row};
use agentelier_ui_agent_host::AgentHost;
use agentelier_ui_chat_session::archive::{
    ArchiveAction, ArchiveRequest, ArchiveResult, SessionId,
};
use agentelier_ui_runtime::window::WindowClosePhase;
use agentelier_ui_theme::{destructive_button_colors, secondary_button_color_overrides};
use bevy::{prelude::*, ui_widgets::Activate};
use bevy_widgetry::{button::WidgetryButton, text::WidgetryText};
use std::collections::HashSet;

#[derive(Component, Default)]
pub(super) struct Pending(HashSet<SessionId>);

#[derive(Component)]
pub(super) struct Feedback;

#[derive(Component, Clone, Copy)]
pub(super) struct ActionButton {
    pub(super) id: SessionId,
    pub(super) action: ArchiveAction,
}

pub(super) fn install(app: &mut App) {
    app.add_systems(Update, receive);
}

pub(super) fn feedback() -> impl Scene {
    bsn! {
        Name("ArchiveFeedback") template(|_| Ok(Feedback))
        Text("") WidgetryText Node { display: Display::None }
    }
}

pub(super) fn button(id: SessionId, action: ArchiveAction) -> impl Scene {
    let (label, colors) = match action {
        ArchiveAction::Unarchive => ("取消归档", secondary_button_color_overrides()),
        ArchiveAction::Delete => ("删除", destructive_button_colors()),
    };
    bsn! {
        template(move |_| Ok(ActionButton { id, action }))
        @WidgetryButton {
            @colors: colors,
            @children: {Some(Box::new(bsn_list! { Text(label) WidgetryText }) as Box<dyn SceneList>)},
        }
        Node { width: Val::Auto, flex_shrink: 0.0 }
        on(|event: On<Activate>, buttons: Query<&ActionButton>, mut commands: Commands| {
            let button = *buttons.get(event.entity).unwrap_or_else(|reason| panic!("Missing archive action target: {reason}"));
            commands.queue(move |world: &mut World| { request(world, button.id, button.action); });
        })
    }
}

pub(super) fn request(world: &mut World, id: SessionId, action: ArchiveAction) -> bool {
    if world.resource::<AgentHost>().is_closing()
        || !world.query::<&Row>().iter(world).any(|row| row.0 == id)
    {
        return false;
    }
    let Ok((window, mut pending)) = world
        .query_filtered::<(Entity, &mut Pending), (With<Manager>, Without<WindowClosePhase>)>()
        .single_mut(world)
    else {
        return false;
    };
    if !pending.0.insert(id) {
        return false;
    }
    let (mut text, mut node) = world
        .query_filtered::<(&mut Text, &mut Node), With<Feedback>>()
        .single_mut(world)
        .unwrap_or_else(|reason| panic!("Missing archive feedback: {reason}"));
    text.0.clear();
    node.display = Display::None;
    world.write_message(ArchiveRequest { window, id, action });
    true
}

fn receive(
    mut results: MessageReader<ArchiveResult>,
    mut pending: Query<&mut Pending, Without<WindowClosePhase>>,
    mut feedback: Query<(&mut Text, &mut Node), With<Feedback>>,
) {
    for result in results.read() {
        let Ok(mut requests) = pending.get_mut(result.window) else {
            continue;
        };
        if requests.0.remove(&result.id)
            && let Err(reason) = &result.result
        {
            let (mut text, mut node) = feedback
                .single_mut()
                .unwrap_or_else(|error| panic!("Missing archive feedback: {error}"));
            text.0.clone_from(reason);
            node.display = Display::Flex;
        }
    }
}

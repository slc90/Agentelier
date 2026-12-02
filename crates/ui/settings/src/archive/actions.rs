use super::{Manager, Row};
use agentelier_ui_runtime::{
    AgentHost,
    archive::{ArchiveAction, ArchiveRequest, ArchiveResult, SessionId},
    window::WindowClosePhase,
};
use bevy::{prelude::*, ui_widgets::Activate};
use bevy_widgetry::{button::WidgetryButton, text::WidgetryText};
use std::collections::HashSet;

#[derive(Component, Default)]
pub(super) struct Pending(HashSet<SessionId>);

#[derive(Component)]
pub(super) struct Feedback;

#[derive(Component)]
pub(super) struct Unarchive(pub(super) SessionId);

pub(super) fn install(app: &mut App) {
    app.add_systems(Update, receive);
}

pub(super) fn feedback() -> impl Scene {
    bsn! {
        Name("ArchiveFeedback") template(|_| Ok(Feedback))
        Text("") WidgetryText Node { display: Display::None }
    }
}

pub(super) fn unarchive_button(id: SessionId) -> impl Scene {
    bsn! {
        template(move |_| Ok(Unarchive(id)))
        @WidgetryButton {
            @children: {Some(Box::new(bsn_list! { Text("取消归档") WidgetryText }) as Box<dyn SceneList>)},
        }
        Node { width: Val::Auto, flex_shrink: 0.0 }
        on(|event: On<Activate>, buttons: Query<&Unarchive>, mut commands: Commands| {
            let id = buttons.get(event.entity).unwrap_or_else(|reason| panic!("Missing unarchive target: {reason}")).0;
            commands.queue(move |world: &mut World| { unarchive(world, id); });
        })
    }
}

pub(super) fn unarchive(world: &mut World, id: SessionId) -> bool {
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
    world.write_message(ArchiveRequest {
        window,
        id,
        action: ArchiveAction::Unarchive,
    });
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

use agentelier_bridge_connection::{PendingQuestion, SessionId};
use agentelier_ui_chat_activity::ChatActivity;
use agentelier_ui_chat_session::{Chat, SessionSystems, address_scene};
use agentelier_ui_question_card::{QuestionCard, Submitted};
use bevy::prelude::*;
use bevy_widgetry::scene::WidgetrySceneCommandsExt;
use std::sync::Arc;

#[derive(Component, Default, Clone)]
pub(super) struct Slot;

#[derive(Component)]
pub(super) struct RequestCard {
    pub session: SessionId,
    pub pending: Arc<PendingQuestion>,
}

pub(super) fn install(app: &mut App) {
    app.add_systems(Update, sync.after(SessionSystems));
}

fn sync(
    chat: Res<Chat>,
    activity: Res<ChatActivity>,
    mut slots: Query<(Entity, &mut Node), With<Slot>>,
    mut cards: Query<(Entity, &RequestCard, &mut Node), Without<Slot>>,
    mut commands: Commands,
) {
    let Ok((slot, mut node)) = slots.single_mut() else {
        return;
    };
    let current = chat.session().map(|s| s.id);
    let questions = &activity.background().questions;
    let mut mount = current.and_then(|id| questions.get(&id).map(|p| (id, p)));
    node.reborrow()
        .map_unchanged(|n| &mut n.display)
        .set_if_neq(if mount.is_some() {
            Display::Flex
        } else {
            Display::None
        });
    for (entity, card, mut node) in &mut cards {
        if questions
            .get(&card.session)
            .is_none_or(|q| q.task != card.pending.task)
        {
            commands.entity(entity).despawn();
        } else {
            let visible = current == Some(card.session);
            if visible {
                mount = None;
            }
            node.reborrow()
                .map_unchanged(|n| &mut n.display)
                .set_if_neq(if visible {
                    Display::Flex
                } else {
                    Display::None
                });
        }
    }
    if let Some((session, pending)) = mount {
        let key = format!("session/{session}/question/{}", pending.task);
        commands
            .spawn_scene_with_error_handler(bsn! {
                @QuestionCard::edit(pending.set.clone()) @address_scene(key) on(submit)
            })
            .insert((
                ChildOf(slot),
                RequestCard {
                    session,
                    pending: Arc::clone(pending),
                },
            ));
    }
}

fn submit(event: On<Submitted>, chat: Res<Chat>, cards: Query<&RequestCard>) {
    let Ok(card) = cards.get(event.entity) else {
        return;
    };
    if chat.session().is_some_and(|s| s.id == card.session) {
        let accepted = card.pending.submit(event.answers.clone());
        tracing::info!(session=%card.session,task_id=%card.pending.task,accepted,"提交提问回答");
    }
}

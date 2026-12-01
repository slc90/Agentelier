use crate::{Chat, composer_entity, prepare, submit};
use agentelier_ui_runtime::brp::{
    BrpError, Request, SelectionView, register_method, track_named_entities,
};
use bevy::prelude::*;
use bevy_widgetry::text_field::WidgetryTextFieldHeadless;
use schemars::JsonSchema;
use serde::Serialize;

pub(super) fn install(app: &mut App) {
    track_named_entities(
        app,
        "chat",
        &[
            ("NewChat", "new"),
            ("ChatComposer", "composer"),
            ("ChatTranscript", "transcript"),
            ("ChatModelFooter", "footer"),
            ("ChatFeedback", "feedback"),
        ],
    );
    register_method(
        app,
        "chat_prepare",
        "Start a new chat draft using the effective defaults.",
        new_chat,
    );
    register_method(
        app,
        "chat_submit",
        "Submit the current message through the composer.",
        send,
    );
    register_method(
        app,
        "chat_state",
        "Read the current chat selection and composer contents.",
        state,
    );
}

fn new_chat(In(params): Request, world: &mut World) -> Result<bool, BrpError> {
    params?;
    Ok(prepare(world))
}
fn send(In(params): Request, world: &mut World) -> Result<bool, BrpError> {
    params?;
    Ok(submit(world))
}

#[derive(Serialize, JsonSchema)]
struct View {
    session: Option<String>,
    read_only: bool,
    turns: usize,
    waiting: bool,
    reply: Option<Result<String, String>>,
    selection: Option<SelectionView>,
    draft: String,
}

fn state(In(params): Request, world: &mut World) -> Result<View, BrpError> {
    params?;
    let draft = match composer_entity(world) {
        Some(field) => WidgetryTextFieldHeadless::text(world, field).map_err(BrpError::internal)?,
        None => String::new(),
    };
    let chat = world.resource::<Chat>();
    Ok(View {
        session: chat.active.as_ref().map(|session| session.id.to_string()),
        read_only: chat.active.is_some(),
        waiting: chat.active.as_ref().is_some_and(|session| {
            world
                .resource::<crate::replies::Requests>()
                .contains(session.id)
        }),
        reply: chat
            .active
            .as_ref()
            .and_then(|session| session.turns.last()?.reply.clone()),
        turns: chat
            .active
            .as_ref()
            .map_or(0, |session| session.turns.len()),
        selection: chat.selection().map(SelectionView::from),
        draft,
    })
}

use crate::{completion::ComposerCompletion, directory, draft_files::DraftFiles, draft_history};
use agentelier_bridge_connection::{FileReference, SessionTarget, SubmitChatError, UserMessage};
use agentelier_ui_agent_host::{AgentHost, ModelDirectory};
use agentelier_ui_chat_session::{
    Chat, DraftAttachments, ReadingPosition, ReadingView, show_status, submit,
};
use bevy::{
    input::{
        ButtonState, InputSystems,
        keyboard::{Key, KeyboardInput, NativeKey},
    },
    input_focus::{InputFocus, InputFocusSystems},
    prelude::*,
    text::{EditableText, EditableTextSystems},
    window::PrimaryWindow,
};
use bevy_widgetry::text_field::WidgetryTextFieldHeadless;

pub(crate) use agentelier_ui_chat_session::Composer;

pub(super) const STATUS_COMMAND: &str = "/status";

#[derive(Message)]
struct Send;

pub(super) fn install(app: &mut App) {
    app.add_message::<Send>()
        .add_systems(
            PreUpdate,
            capture_shortcuts
                .after(InputSystems)
                .before(InputFocusSystems::Dispatch),
        )
        .add_systems(PostUpdate, dispatch_send.after(EditableTextSystems));
}

fn capture_shortcuts(
    mut events: MessageMutator<KeyboardInput>,
    focus: Res<InputFocus>,
    keyboard: Res<ButtonInput<KeyCode>>,
    primary: Query<Entity, With<PrimaryWindow>>,
    fields: Query<&WidgetryTextFieldHeadless, With<Composer>>,
    editors: Query<&EditableText>,
    mut send: MessageWriter<Send>,
    mut completion: ResMut<ComposerCompletion>,
    chat: Res<Chat>,
    host: Res<AgentHost>,
) {
    let (Ok(window), Ok(field)) = (primary.single(), fields.single()) else {
        events.clear();
        return;
    };
    let editor = editors
        .get(field.editor)
        .unwrap_or_else(|reason| panic!("Missing composer editor: {reason}"));
    if focus.get() != Some(field.editor)
        || editor.is_composing()
        || keyboard.any_pressed([
            KeyCode::AltLeft,
            KeyCode::AltRight,
            KeyCode::SuperLeft,
            KeyCode::SuperRight,
        ])
    {
        events.clear();
        return;
    }
    let shift = keyboard.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
    let ctrl = keyboard.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]);
    for event in events.read() {
        if ctrl {
            if event.window == window
                && event.key_code == KeyCode::KeyC
                && !shift
                && event.state == ButtonState::Pressed
                && !event.repeat
                && editor.editor().raw_selection().text_range().is_empty()
            {
                stop(&chat, &host);
            }
            continue;
        }
        if event.window == window && !shift && completion.shortcut(event) {
            continue;
        }
        if event.window != window
            || !matches!(event.key_code, KeyCode::Enter | KeyCode::NumpadEnter)
        {
            continue;
        }
        if shift {
            event.logical_key = Key::Character("\n".into());
            event.text = (event.state == ButtonState::Pressed).then(|| "\n".into());
        } else {
            event.logical_key = Key::Unidentified(NativeKey::Unidentified);
            event.text = None;
            if event.state == ButtonState::Pressed && !event.repeat {
                send.write(Send);
            }
        }
    }
}

fn dispatch_send(mut send: MessageReader<Send>, mut commands: Commands) {
    if send.read().count() > 0 {
        commands.queue(|world: &mut World| {
            send_draft(world);
        });
    }
}

pub(super) fn stop(chat: &Chat, host: &AgentHost) -> bool {
    chat.session()
        .is_some_and(|session| host.stop_reply(session.id))
}

pub(crate) fn composer_entity(world: &mut World) -> Option<Entity> {
    world
        .query_filtered::<Entity, With<Composer>>()
        .single(world)
        .ok()
}

pub(crate) fn send_draft(world: &mut World) -> bool {
    send_draft_with(world, AgentHost::submit_chat)
}

pub(crate) fn send_draft_with(
    world: &mut World,
    send: impl FnOnce(
        &AgentHost,
        SessionTarget,
        UserMessage,
        &[FileReference],
    ) -> Result<(), SubmitChatError>,
) -> bool {
    if directory::picking(world) || world.resource::<AgentHost>().is_closing() {
        return false;
    }
    let Some(field) = composer_entity(world) else {
        return false;
    };
    let draft = draft_history::capture(world, field).draft;
    match draft.text.trim() {
        "" if draft.attachments.is_empty() => return false,
        STATUS_COMMAND if draft.attachments.is_empty() => {
            show_status(world);
            (world.resource::<ReadingView>().restore)(world, ReadingPosition::Bottom);
        }
        _ => {
            let ModelDirectory::Ready(models) = world.resource::<ModelDirectory>() else {
                return false;
            };
            if draft.attachments.has_images()
                && !world
                    .resource::<Chat>()
                    .selection()
                    .is_some_and(|selection| {
                        models.iter().any(|model| {
                            model.id == selection.model && model.supports_image_input()
                        })
                    })
            {
                world.resource_mut::<Chat>().set_draft_feedback(
                    draft.text,
                    "当前模型不支持图片输入，请移除图片或将文件改为仅路径。".to_owned(),
                );
                return false;
            }
            if draft.attachments.has_audio()
                && !world
                    .resource::<Chat>()
                    .selection()
                    .is_some_and(|model| model.supports_audio_input())
            {
                world.resource_mut::<Chat>().set_draft_feedback(
                    draft.text,
                    "当前模型不支持音频输入，请移除音频或改为仅路径。".to_owned(),
                );
                return false;
            }
            if !submit(world, draft, |world, target, user, files| {
                send(world.resource::<AgentHost>(), target, user, files)
            }) {
                return false;
            }
            world.resource_mut::<Chat>().dismiss_status();
            crate::stickers::close(world);
        }
    }

    WidgetryTextFieldHeadless::set_text_in_world(world, field, "")
        .unwrap_or_else(|error| panic!("Cannot clear submitted chat draft: {error}"));
    world.resource_mut::<DraftFiles>().0.clear();
    *world.resource_mut::<DraftAttachments>() = default();
    *world.resource_mut::<draft_history::DraftHistory>() = default();
    true
}

use crate::{Composer, submit};
use agentelier_ui_agent_host::AgentHost;
use agentelier_ui_chat_activity::ChatActivity;
use agentelier_ui_chat_session::Chat;
use bevy::{
    input::{
        ButtonState, InputSystems,
        keyboard::{Key, KeyboardInput, NativeKey},
    },
    input_focus::{InputFocus, InputFocusSystems},
    prelude::*,
    text::EditableText,
    window::PrimaryWindow,
};
use bevy_widgetry::text_field::WidgetryTextFieldHeadless;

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
        .add_systems(Update, dispatch_send);
}

fn capture_shortcuts(
    mut events: MessageMutator<KeyboardInput>,
    focus: Res<InputFocus>,
    keyboard: Res<ButtonInput<KeyCode>>,
    primary: Query<Entity, With<PrimaryWindow>>,
    fields: Query<&WidgetryTextFieldHeadless, With<Composer>>,
    editors: Query<&EditableText>,
    mut send: MessageWriter<Send>,
    chat: Res<Chat>,
    requests: Res<ChatActivity>,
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
                stop(&chat, &requests, &host);
            }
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
            submit(world);
        });
    }
}

pub(super) fn stop(chat: &Chat, requests: &ChatActivity, host: &AgentHost) -> bool {
    chat.session()
        .is_some_and(|session| requests.contains(session.id) && host.stop_reply(session.id))
}

use crate::{Composer, submit};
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
            capture_enter
                .after(InputSystems)
                .before(InputFocusSystems::Dispatch),
        )
        .add_systems(Update, dispatch_send);
}

fn capture_enter(
    mut events: MessageMutator<KeyboardInput>,
    focus: Res<InputFocus>,
    keyboard: Res<ButtonInput<KeyCode>>,
    primary: Query<Entity, With<PrimaryWindow>>,
    fields: Query<&WidgetryTextFieldHeadless, With<Composer>>,
    editors: Query<&EditableText>,
    mut send: MessageWriter<Send>,
) {
    let (Ok(window), Ok(field)) = (primary.single(), fields.single()) else {
        events.clear();
        return;
    };
    if focus.get() != Some(field.editor)
        || editors
            .get(field.editor)
            .is_ok_and(EditableText::is_composing)
        || keyboard.any_pressed([
            KeyCode::ControlLeft,
            KeyCode::ControlRight,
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
    for event in events.read() {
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

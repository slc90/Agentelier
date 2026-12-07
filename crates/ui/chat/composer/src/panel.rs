use crate::composer::Composer;
use agentelier_ui_chat_session::{Chat, SessionSystems};
use agentelier_ui_model_controls::{ModelControls, ModelSelectionChanged, model_controls};
use agentelier_ui_theme::danger_text_colors;
use bevy::{
    prelude::*,
    text::{EditableText, LineBreak},
};
use bevy_widgetry::{
    text::{WidgetryText, WidgetryTextColorOverrides},
    text_field::{AutoSize, WidgetryTextField, WidgetryTextFieldHeadless},
};

#[derive(Component)]
struct Footer;

#[derive(Component)]
struct Feedback {
    skill_error: bool,
}

pub fn scene() -> impl Scene {
    bsn! {
    Name("ChatInputArea") Node {
        flex_direction: FlexDirection::Column, flex_shrink: 0.0, padding: UiRect::all(px(12)),
        row_gap: px(8), border: UiRect::top(px(1)),
    } template(|_| Ok(BorderColor::all(Color::srgb_u8(65, 65, 65))))
    Children [
        @crate::completion::popup()--
        Name("ChatFeedback") template(|_| Ok(Feedback { skill_error: false }))
        Text("") WidgetryText TextLayout { linebreak: LineBreak::WordOrCharacter }
        Node { display: Display::None, min_width: px(0) }--
        Name("ChatComposer") template(|_| Ok(Composer))
        @WidgetryTextField { @multiline: true, @auto_size: {Some(AutoSize { min_rows: 2, max_rows: 6 })} }
        template(|_| Ok(AccessibleLabel::new("消息")))
        Node { width: percent(100), min_width: px(0) }--
        Node { align_items: AlignItems::Center, justify_content: JustifyContent::SpaceBetween, column_gap: px(8) }
        Children [
            Name("ChatModelFooter") @model_controls("chat") template(|_| Ok(Footer))
            Node { flex_shrink: 0.0 }
            on(edit_draft)--
            @crate::readout::title()--
            @crate::directory::scene()
        ]
    ]
    }
}

fn bind_footer(chat: Res<Chat>, mut fields: Query<&mut ModelControls, With<Footer>>) {
    for mut field in &mut fields {
        if field.selection.as_ref() != chat.selection() {
            field.selection = chat.selection().cloned();
        }
        if field.read_only != chat.session().is_some() {
            field.read_only = chat.session().is_some();
        }
    }
}

fn edit_draft(
    event: On<ModelSelectionChanged>,
    mut chat: ResMut<Chat>,
    mut fields: Query<&mut ModelControls, With<Footer>>,
) {
    let Some(selection) = chat.draft_selection_mut() else {
        return;
    };
    *selection = Some(event.selection.clone());
    if let Ok(mut field) = fields.get_mut(event.entity) {
        field.selection.clone_from(selection);
    }
}

pub(crate) fn install(app: &mut App) {
    app.add_systems(
        Update,
        (
            bind_footer,
            (dismiss_edited_feedback, show_feedback).chain(),
            crate::readout::display_title,
        )
            .after(SessionSystems),
    );
}

fn dismiss_edited_feedback(
    mut chat: ResMut<Chat>,
    fields: Query<&WidgetryTextFieldHeadless, With<Composer>>,
    editors: Query<&EditableText>,
) {
    if chat.has_skill_feedback()
        && let Ok(field) = fields.single()
    {
        let editor = editors
            .get(field.editor)
            .unwrap_or_else(|error| panic!("Missing composer editor: {error}"));
        chat.dismiss_edited_skill_feedback(&editor.value().to_string());
    }
}

fn show_feedback(
    chat: Res<Chat>,
    mut feedback: Query<(Entity, &mut Feedback, &mut Text, &mut Node)>,
    mut commands: Commands,
) {
    for (entity, mut state, mut text, mut node) in &mut feedback {
        let skill_error = chat.showing_skill_feedback();
        if state.skill_error != skill_error {
            state.skill_error = skill_error;
            let colors = if skill_error {
                danger_text_colors()
            } else {
                default()
            };
            WidgetryTextColorOverrides::set(&mut commands, entity, colors);
        }
        let value = chat.feedback();
        if text.0 != value {
            text.0 = value.to_owned();
            node.display = if value.is_empty() {
                Display::None
            } else {
                Display::Flex
            };
        }
    }
}

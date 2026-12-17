use crate::composer::Composer;
use agentelier_ui_agent_host::{ChatChannel, ModelDirectory, ModelSelection};
use agentelier_ui_chat_session::{Chat, SessionSystems, set_subagent_selection};
use agentelier_ui_model_controls::{
    ChatChannelChanged, ModelControls, ModelSelectionChanged, model_controls,
};
use agentelier_ui_theme::{Wash, danger_text_colors, surface};
use bevy::{
    prelude::*,
    text::{EditableText, LineBreak},
};
use bevy_widgetry::{
    text::{WidgetryText, WidgetryTextColorOverrides},
    text_field::{
        AutoSize, WidgetryTextField, WidgetryTextFieldColorOverrides, WidgetryTextFieldHeadless,
        WidgetryTextFieldInteractionColorOverrides, WidgetryTextFieldStateColorOverrides,
    },
};

#[derive(Component)]
struct Footer;

#[derive(Component)]
struct Feedback {
    draft_error: bool,
}

pub fn scene() -> impl Scene {
    bsn! {
    Name("ChatInputArea") Node {
        flex_direction: FlexDirection::Column, flex_shrink: 0.0, padding: UiRect::all(px(12)),
        row_gap: px(8),
    }
    Children [
        Name("ChatQuestions") crate::questions::Slot
        Node { display: Display::None, flex_direction: FlexDirection::Column,
            width: percent(100), min_width: px(0) }--
        @crate::completion::popup()--
        Name("ChatFeedback") template(|_| Ok(Feedback { draft_error: false }))
        Node { display: Display::None, min_width: px(0), min_height: px(agentelier_markdown::COPY_SPACE),
            align_items: AlignItems::Center, border_radius: BorderRadius::all(px(12)),
            padding: UiRect { right: px(agentelier_markdown::COPY_SPACE), ..UiRect::axes(px(14), px(10)) },
            border: UiRect::left(px(4)) }
        BackgroundColor(agentelier_ui_theme::DIALOG) @surface(Wash::Glaze)
        BorderColor::all(agentelier_ui_theme::FOCUS)
        Children [
            Text("") WidgetryText @agentelier_markdown::selectable()
            Node { width: percent(100), min_width: px(0) } TextLayout { linebreak: LineBreak::WordOrCharacter }--
            @agentelier_markdown::plain_copy_button("feedback".to_owned())
        ]--
        @crate::stickers::panel()--
        @crate::attachments::strip()--
        Node { width: percent(100), min_width: px(0) }
        Children [
            Name("ChatComposer") template(|_| Ok(Composer))
            @WidgetryTextField {
                @multiline: true,
                @colors: {writing_colors()},
                @auto_size: {Some(AutoSize { min_rows: 2, max_rows: 6 })},
            }
            template(|_| Ok(AccessibleLabel::new("消息")))
            on(crate::draft_history::undo_shortcut)
            Node { width: percent(100), min_width: px(0) }--
            @crate::stickers::draft_layer()--
            @washi_tape()
        ]--
        Node { align_items: AlignItems::Center, justify_content: JustifyContent::SpaceBetween,
            flex_wrap: FlexWrap::Wrap, column_gap: px(8), row_gap: px(7) }
        Children [
            Name("ChatModelFooter") @model_controls("chat", true) template(|_| Ok(Footer))
            Node { flex_shrink: 0.0 }
            on(edit_selection) on(change_channel)--
            @crate::stickers::toggle()--
            @crate::readout::title()--
            @crate::directory::scene()
        ]
    ]
    }
}

fn writing_colors() -> WidgetryTextFieldColorOverrides {
    let tint = |alpha| WidgetryTextFieldStateColorOverrides {
        background: Some(agentelier_ui_theme::SIDEBAR.with_alpha(alpha)),
        ..default()
    };
    WidgetryTextFieldColorOverrides {
        editable: WidgetryTextFieldInteractionColorOverrides {
            normal: tint(0.40),
            hovered: tint(0.48),
            focused: tint(0.63),
            ..default()
        },
        ..default()
    }
}

fn washi_tape() -> impl Scene {
    bsn! {
        Pickable::IGNORE
        Node {
            position_type: PositionType::Absolute, right: px(29), top: px(-6),
            width: px(72), height: px(10), border_radius: BorderRadius::all(px(1)),
        }
        template(|_| Ok(UiTransform::from_rotation(Rot2::degrees(4.0))))
        template(|_| Ok(BackgroundGradient::from(LinearGradient::to_right(vec![
            ColorStop::auto(Color::srgba_u8(247, 172, 175, 224)),
            ColorStop::percent(Color::srgba_u8(255, 211, 154, 236), 48.0),
            ColorStop::auto(Color::srgba_u8(248, 173, 167, 222)),
        ]))))
        @surface(Wash::Glaze)
    }
}

fn bind_footer(chat: Res<Chat>, mut fields: Query<&mut ModelControls, With<Footer>>) {
    for mut field in &mut fields {
        if field.selection.as_ref() != chat.selection() {
            field.selection = chat.selection().cloned();
        }
        if field.channel != Some(chat.channel()) {
            field.channel = Some(chat.channel());
        }
        if field.read_only != chat.session().is_some() {
            field.read_only = chat.session().is_some();
        }
    }
}

fn edit_selection(event: On<ModelSelectionChanged>, mut commands: Commands) {
    let selection = event.selection.clone();
    commands.queue(move |world: &mut World| {
        apply_selection(world, selection);
    });
}

fn change_channel(event: On<ChatChannelChanged>, mut commands: Commands) {
    let channel = event.channel;
    commands.queue(move |world: &mut World| {
        apply_channel(world, channel);
    });
}

pub(crate) fn apply_channel(world: &mut World, channel: ChatChannel) -> bool {
    if !matches!(world.resource::<ModelDirectory>(), ModelDirectory::Ready(_)) {
        return false;
    }
    world.resource_mut::<Chat>().set_draft_channel(channel)
}

pub(crate) fn apply_selection(world: &mut World, next: ModelSelection) -> bool {
    if let Some(session) = world.resource::<Chat>().session() {
        if let Some(selection) = next.subagent
            && session.selection.effort == "ultra"
            && session.selection.subagent.as_ref() != Some(&selection)
        {
            return set_subagent_selection(world, session.id, selection).is_ok();
        }
        return false;
    }
    let mut chat = world.resource_mut::<Chat>();
    if !chat.set_draft_selection(next) {
        return false;
    }
    chat.clear_draft_feedback();
    true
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
    if chat.has_draft_feedback()
        && let Ok(field) = fields.single()
    {
        let editor = editors
            .get(field.editor)
            .unwrap_or_else(|error| panic!("Missing composer editor: {error}"));
        chat.dismiss_edited_draft_feedback(&editor.value().to_string());
    }
}

fn show_feedback(
    chat: Res<Chat>,
    mut feedback: Query<(&Children, &mut Feedback, &mut Node)>,
    mut texts: Query<&mut Text>,
    mut commands: Commands,
) {
    for (children, mut state, mut node) in &mut feedback {
        let entity = children[0];
        let mut text = texts
            .get_mut(entity)
            .unwrap_or_else(|error| panic!("Missing feedback text: {error}"));
        let draft_error = chat.showing_draft_feedback();
        if state.draft_error != draft_error {
            state.draft_error = draft_error;
            let colors = if draft_error {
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

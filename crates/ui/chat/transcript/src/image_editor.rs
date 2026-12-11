mod comments;
mod controls;
mod drawing;
mod markup;

use crate::image_window::{ImageEntry, ImageWindow, entry_image, image_surface, open_image_window};
use agentelier_bridge_connection::{ImageEditOperation, ImageEditRequest, SessionImage};
use agentelier_ui_agent_host::AgentHost;
use agentelier_ui_assets::ImageEditorIcon as Icon;
use agentelier_ui_runtime::window::WindowClosePhase;
use bevy::{
    input::{
        InputSystems,
        keyboard::{Key, KeyboardInput, NativeKey},
    },
    input_focus::{InputFocus, InputFocusSystems},
    prelude::*,
    text::{EditableText, EditableTextSystems},
    ui::InteractionDisabled,
    ui_widgets::Activate,
};
use bevy_widgetry::{
    text::WidgetryText,
    text_field::{WidgetryTextField, WidgetryTextFieldHeadless},
    window::WidgetryWindowInitialFocus,
};
use drawing::{Control, Mode};
use markup::Tool;

#[derive(Component)]
struct ImageEditor {
    source: SessionImage,
    drawing: drawing::DrawingDraft,
    tools_eligible: bool,
}

#[derive(Component, FromTemplate, Clone, Copy)]
struct EditorParts {
    field: Entity,
    prompt: Entity,
    feedback: Entity,
    surface: Entity,
    canvas: Entity,
    bar: Entity,
    toolbar: Entity,
    markup_tools: Entity,
    context: Entity,
    brush_slider: Entity,
    instruction: Entity,
    mode_send: Entity,
    markup_undo: Entity,
    context_undo: Entity,
    redo: Entity,
    comment_panel: Entity,
    comment_field: Entity,
    comment_save: Entity,
    ratio_menu: Entity,
    shape_menu: Entity,
    palette_menu: Entity,
}

#[derive(Message)]
struct PromptSubmit(Entity);

pub(super) fn install(app: &mut App) {
    drawing::install(app);
    comments::install(app);
    app.add_message::<PromptSubmit>()
        .add_systems(
            PreUpdate,
            capture_prompt_enter
                .after(InputSystems)
                .before(InputFocusSystems::Dispatch),
        )
        .add_systems(PostUpdate, submit_typed_prompt.after(EditableTextSystems));
    app.add_systems(Update, sync_tool_buttons);
    #[cfg(feature = "brp")]
    brp::install(app);
}

pub(super) fn open(world: &mut World, entry: Entity) -> Option<Entity> {
    let (entry_image, image) = entry_image(world, entry)?;
    if entry_image.animated {
        return None;
    }
    let source = entry_image.source.clone();
    let size = image.rect?.size();
    let tools_eligible = matches!(
        entry_image.format,
        image::ImageFormat::Png | image::ImageFormat::Jpeg | image::ImageFormat::WebP
    );
    let root = open_image_window(
        world,
        entry,
        "编辑图片",
        bsn_list! {
            Name("ChatImageEditor")
            template(move |_| Ok(ImageEditor { source: source.clone(), drawing: drawing::DrawingDraft::default(), tools_eligible }))
            EditorParts { field: #Field, prompt: #Prompt, feedback: #Feedback,
                surface: #Surface, canvas: #Canvas, bar: #Bar, toolbar: #Toolbar, markup_tools: #MarkupTools,
                context: #Context, brush_slider: #BrushSlider,
                instruction: #Instruction, mode_send: #ModeSend,
                markup_undo: #MarkupUndo, context_undo: #ContextUndo, redo: #Redo, comment_panel: #CommentPanel,
                comment_field: #CommentField, comment_save: #CommentSave, ratio_menu: #RatioMenu,
                shape_menu: #ShapeMenu, palette_menu: #PaletteMenu }
            Node { width: percent(100), height: percent(100), min_height: px(0),
                padding: UiRect { left: px(10), right: px(10), top: px(9), bottom: px(8) },
                row_gap: px(5), flex_direction: FlexDirection::Column }
            Children [
                #Canvas Name("ChatImageEditorCanvas")
                Node { width: percent(100), min_height: px(0), flex_grow: 1.0, flex_basis: px(0),
                    align_items: AlignItems::Center, justify_content: JustifyContent::Center, overflow: Overflow::clip() }
                Children [
                    #Surface @image_surface(image, size, None, bsn_list! {
                        @drawing::overlay()--
                        @markup::label_layer()--
                        Name("ChatImageEraseCursor") Pickable::IGNORE
                        template(|_| Ok(drawing::BrushCursor))
                        Node { display: Display::None, position_type: PositionType::Absolute, border_radius: BorderRadius::all(percent(50)),
                            border: UiRect::all(px(1)) }
                        BackgroundColor(Color::srgba(0.86, 0.92, 0.96, 0.23))
                        BorderColor::all(Color::srgba(0.98, 0.98, 0.98, 0.82))
                    }) @drawing::input()--
                    #BrushSlider @controls::erase_slider()--
                    #CommentPanel Name("ChatImageCommentPanel") GlobalZIndex(2)
                    Node { display: Display::None, position_type: PositionType::Absolute, align_items: AlignItems::Center,
                        column_gap: px(6), padding: UiRect::all(px(6)), border: UiRect::all(px(1)),
                        border_radius: BorderRadius::all(px(8)) }
                    BackgroundColor({agentelier_ui_theme::SIDEBAR})
                    BorderColor::all(agentelier_ui_theme::DIVIDER)
                    Children [
                        #CommentField Name("ChatImageCommentField")
                        @WidgetryTextField
                        template(|_| Ok(AccessibleLabel::new("位置说明或标注文字")))
                        Node { flex_grow: 1.0, min_width: px(0) }
                        on(comments::keyboard)--
                        #CommentSave @controls::text_button("添加", Control::SaveComment)--
                        @controls::button("取消输入", Icon::Close, Control::CancelComment)
                    ]
                ]--
                #Bar Name("ChatImageEditorBottomTools")
                Node { display: Display::None, align_self: AlignSelf::Center, max_width: percent(100), flex_shrink: 0.0 }
                Children [
                    #Toolbar Name("ChatImageEditorToolbar") @controls::tool_group()
                    Children [
                        @controls::labeled_button("标注", Icon::Pen, Control::Mode(Mode::Markup))--
                        @controls::labeled_button("添加评论", Icon::Comment, Control::Mode(Mode::Comments))--
                        @controls::labeled_button("移除背景", Icon::Background, Control::RemoveBackground)--
                        @controls::labeled_button("擦除", Icon::Eraser, Control::Mode(Mode::Erase))--
                        Node { flex_shrink: 0.0 }
                        Children [
                            @controls::labeled_button("调整大小", Icon::Resize, Control::ResizeMenu)--
                            #RatioMenu @controls::ratio_menu()
                        ]
                    ]--
                    #MarkupTools Name("ChatImageEditorMarkupTools") @controls::tool_group()
                    Children [
                        @controls::button("选择标注", Icon::Select, Control::MarkupTool(Tool::Select))--
                        @controls::button("画笔", Icon::Pen, Control::MarkupTool(Tool::Pen))--
                        @controls::button("文字标注", Icon::Text, Control::MarkupTool(Tool::Text))--
                        Node { flex_shrink: 0.0 }
                        Children [
                            @controls::button("形状", Icon::Shape, Control::ShapeMenu)--
                            #ShapeMenu @controls::shape_menu()
                        ]--
                        Node { flex_shrink: 0.0 }
                        Children [ @controls::swatch_button()-- #PaletteMenu @controls::palette_menu() ]--
                        @controls::button("擦除标注", Icon::Eraser, Control::MarkupTool(Tool::Eraser))--
                        @controls::divider()--
                        #MarkupUndo @controls::button("撤销标注", Icon::Undo, Control::Undo)--
                        #Redo @controls::button("重做标注", Icon::Redo, Control::Redo)--
                        @controls::divider()--
                        @controls::button("退出标注", Icon::Close, Control::Exit)
                    ]--
                    #Context Name("ChatImageEditorContext") @controls::tool_group()
                    Node { column_gap: px(10) }
                    Children [
                        #Instruction Name("ChatImageEditorInstruction") Text("") WidgetryText--
                        #ContextUndo @controls::button("撤销评论", Icon::Undo, Control::Undo)--
                        #ModeSend @controls::selection_send()--
                        @controls::button("退出工具", Icon::Close, Control::Exit)
                    ]
                ]--
                #Prompt Name("ChatImageEditorPrompt")
                Node { width: percent(100), max_width: px(730), align_self: AlignSelf::Center, flex_shrink: 0.0 }
                Children [
                    #Field Name("ChatImageEditField")
                    @WidgetryTextField { @multiline: true, @visible_lines: {Some(1.0)} }
                    WidgetryWindowInitialFocus(0)
                    template(|_| Ok(AccessibleLabel::new("描述修改内容")))
                    Node { width: percent(100), min_width: px(0) }
                ]--
                #Feedback Name("ChatImageEditFeedback") Text("") WidgetryText
                Node { display: Display::None, align_self: AlignSelf::Center, flex_shrink: 0.0 }
            ]
        },
    )?;
    #[cfg(feature = "brp")]
    brp::register(world, root);
    Some(root)
}

fn capture_prompt_enter(
    mut events: MessageMutator<KeyboardInput>,
    focus: Res<InputFocus>,
    fields: Query<&WidgetryTextFieldHeadless>,
    text: Query<&EditableText>,
    keys: Res<ButtonInput<KeyCode>>,
    parents: Query<&ChildOf>,
    windows: Query<&ImageWindow>,
    editors: Query<(Entity, &ImageEditor, &EditorParts)>,
    mut queued: MessageWriter<PromptSubmit>,
) {
    let Some(field) = focus
        .get()
        .filter(|entity| text.get(*entity).is_ok_and(|text| !text.is_composing()))
    else {
        events.clear();
        return;
    };
    let Some((entity, state, _)) = editors.iter().find(|(_, _, parts)| {
        fields
            .get(parts.field)
            .is_ok_and(|parts| parts.editor == field)
    }) else {
        events.clear();
        return;
    };
    let Some(window) = parents
        .iter_ancestors(entity)
        .find_map(|entity| windows.get(entity).ok())
    else {
        events.clear();
        return;
    };
    if keys.any_pressed([
        KeyCode::AltLeft,
        KeyCode::AltRight,
        KeyCode::ControlLeft,
        KeyCode::ControlRight,
        KeyCode::SuperLeft,
        KeyCode::SuperRight,
    ]) {
        events.clear();
        return;
    }
    let shift = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
    for event in events.read() {
        if event.window != window.native
            || !matches!(event.key_code, KeyCode::Enter | KeyCode::NumpadEnter)
        {
            continue;
        }
        if shift {
            event.logical_key = Key::Character("\n".into());
            event.text = event.state.is_pressed().then(|| "\n".into());
        } else {
            event.logical_key = Key::Unidentified(NativeKey::Unidentified);
            event.text = None;
            if event.state.is_pressed() && !event.repeat && state.drawing.can_submit_prompt() {
                queued.write(PromptSubmit(entity));
            }
        }
    }
}

fn submit_typed_prompt(mut queued: MessageReader<PromptSubmit>, mut commands: Commands) {
    for &PromptSubmit(editor) in queued.read() {
        commands.queue(move |world: &mut World| {
            submit(world, editor);
        });
    }
}

fn send(
    event: On<Activate>,
    parents: Query<&ChildOf>,
    editors: Query<(), With<ImageEditor>>,
    mut commands: Commands,
) {
    if let Some(editor) = parents
        .iter_ancestors(event.entity)
        .find(|entity| editors.contains(*entity))
    {
        commands.queue(move |world: &mut World| {
            submit(world, editor);
        });
    }
}

fn submit(world: &mut World, editor: Entity) -> bool {
    let Some(state) = world.get::<ImageEditor>(editor) else {
        return false;
    };
    if open_editor_window(world, editor).is_none() {
        return false;
    }
    let parts = *world
        .get::<EditorParts>(editor)
        .unwrap_or_else(|| panic!("Image editor has no controls"));
    let markup_enabled = state.tools_eligible
        && world
            .resource::<agentelier_ui_config::AppConfig>()
            .openai_api_enabled();
    let operation = match state.drawing.operation(markup_enabled) {
        Ok(operation) => operation,
        Err(error) => {
            set_feedback(world, parts.feedback, error);
            return false;
        }
    };
    let prompt = if operation.requires_prompt() {
        let text = WidgetryTextFieldHeadless::text(world, parts.field)
            .unwrap_or_else(|error| panic!("Cannot read image edit draft: {error}"));
        if text.trim().is_empty() {
            set_feedback(world, parts.feedback, "请输入图片修改说明。".into());
            return false;
        }
        text
    } else {
        String::new()
    };
    submit_operation(world, editor, operation, prompt)
}

fn submit_shortcut(world: &mut World, editor: Entity, operation: ImageEditOperation) -> bool {
    let allowed = world
        .resource::<agentelier_ui_config::AppConfig>()
        .openai_api_enabled()
        && world
            .get::<ImageEditor>(editor)
            .is_some_and(|state| state.tools_eligible);
    allowed && submit_operation(world, editor, operation, String::new())
}

fn open_editor_window(world: &World, editor: Entity) -> Option<Entity> {
    std::iter::successors(Some(editor), |entity| {
        world.get::<ChildOf>(*entity).map(ChildOf::parent)
    })
    .find(|entity| world.get::<ImageWindow>(*entity).is_some())
    .filter(|entity| world.get::<WindowClosePhase>(*entity).is_none())
}

fn submit_operation(
    world: &mut World,
    editor: Entity,
    operation: ImageEditOperation,
    prompt: String,
) -> bool {
    let Some(window) = open_editor_window(world, editor) else {
        return false;
    };
    let Some(state) = world.get::<ImageEditor>(editor) else {
        return false;
    };
    let request = ImageEditRequest {
        source: state.source.clone(),
        prompt,
        operation,
    };
    match AgentHost::submit_image_edit(world, request) {
        Ok(_) => {
            world.entity_mut(window).insert(WindowClosePhase::Requested);
            true
        }
        Err(reason) => {
            let feedback = world
                .get::<EditorParts>(editor)
                .unwrap_or_else(|| panic!("Image editor has no controls"))
                .feedback;
            set_feedback(world, feedback, reason);
            false
        }
    }
}

fn sync_tool_buttons(
    editors: Query<(&ImageEditor, &EditorParts)>,
    buttons: Query<Has<InteractionDisabled>>,
    mut commands: Commands,
) {
    for (editor, parts) in &editors {
        let undo = editor.drawing.can_undo();
        for (entity, disabled) in [
            (parts.mode_send, !editor.drawing.can_send_selection()),
            (parts.context_undo, !undo),
            (parts.markup_undo, !undo),
            (parts.redo, !editor.drawing.can_redo()),
        ] {
            set_disabled(&buttons, &mut commands, entity, disabled);
        }
    }
}

fn set_disabled(
    buttons: &Query<Has<InteractionDisabled>>,
    commands: &mut Commands,
    entity: Entity,
    disabled: bool,
) {
    if buttons.get(entity).is_ok_and(|value| value != disabled) {
        if disabled {
            commands.entity(entity).insert(InteractionDisabled);
        } else {
            commands.entity(entity).remove::<InteractionDisabled>();
        }
    }
}

fn set_feedback(world: &mut World, entity: Entity, value: String) {
    world
        .get_mut::<Text>(entity)
        .unwrap_or_else(|| panic!("Image editor has no feedback label"))
        .0 = value;
}

pub(super) fn can_open(entry: &ImageEntry) -> bool {
    !entry.animated
}

#[cfg(feature = "brp")]
mod brp {
    use super::*;
    use agentelier_ui_runtime::brp::{
        BrpEntity, Request, register_close_button_at, register_method,
    };
    use schemars::JsonSchema;
    use serde::Deserialize;

    #[derive(Deserialize, JsonSchema)]
    struct EntityParams {
        entity: u64,
    }

    pub(super) fn install(app: &mut App) {
        register_method(
            app,
            "chat_image_editor_open",
            "Open an editor for a loaded static image in the transcript.",
            |In(params): Request<EntityParams>, world: &mut World| {
                Ok(Entity::try_from_bits(params?.entity)
                    .and_then(|entry| open(world, entry))
                    .map(Entity::to_bits))
            },
        );
        register_method(
            app,
            "chat_image_editor_send",
            "Send the current image editor draft to its source chat.",
            |In(params): Request<EntityParams>, world: &mut World| {
                Ok(Entity::try_from_bits(params?.entity)
                    .is_some_and(|editor| submit(world, editor)))
            },
        );
    }

    pub(super) fn register(world: &mut World, root: Entity) {
        let mut editors = world.query::<(Entity, &ImageEditor, &EditorParts)>();
        let (editor, state, parts) = editors
            .iter(world)
            .find(|(entity, _, _)| {
                std::iter::successors(Some(*entity), |entity| {
                    world.get::<ChildOf>(*entity).map(ChildOf::parent)
                })
                .any(|entity| entity == root)
            })
            .unwrap_or_else(|| panic!("Image editor was not mounted"));
        let parts = *parts;
        let native = world
            .get::<crate::image_window::ImageWindow>(root)
            .unwrap_or_else(|| panic!("Missing editor native window"))
            .native;
        let prefix = format!("editor/{}/{}", state.source.session, root.to_bits());
        let controls: Vec<_> = world
            .query::<(Entity, &drawing::Control, &Name)>()
            .iter(world)
            .filter(|(entity, _, _)| {
                std::iter::successors(Some(*entity), |entity| {
                    world.get::<ChildOf>(*entity).map(ChildOf::parent)
                })
                .any(|ancestor| ancestor == editor)
            })
            .map(|(entity, control, name)| {
                let key = match control {
                    drawing::Control::Undo if entity == parts.context_undo => "undo".into(),
                    drawing::Control::Exit
                        if world
                            .get::<ChildOf>(entity)
                            .is_some_and(|parent| parent.parent() == parts.context) =>
                    {
                        "tool-exit".into()
                    }
                    drawing::Control::SaveComment => "comment-save".into(),
                    drawing::Control::CancelComment => "comment-cancel".into(),
                    _ => format!(
                        "tool/{}",
                        name.as_str().trim_start_matches("ChatImageEditor")
                    ),
                };
                (entity, key)
            })
            .collect();
        for (entity, key) in controls {
            world
                .entity_mut(entity)
                .insert(BrpEntity::new("image", format!("{prefix}/{key}")));
        }
        for (entity, key) in [
            (root, "root"),
            (native, "native"),
            (editor, "content"),
            (parts.surface, "surface"),
            (parts.canvas, "canvas"),
            (parts.toolbar, "toolbar"),
            (parts.context, "context"),
            (parts.instruction, "instruction"),
            (parts.mode_send, "selection-send"),
            (parts.ratio_menu, "ratios"),
            (parts.bar, "tools"),
            (parts.markup_tools, "markup"),
            (parts.brush_slider, "brush-panel"),
            (parts.shape_menu, "shapes"),
            (parts.palette_menu, "palette"),
            (parts.comment_panel, "comment-panel"),
            (parts.comment_field, "comment"),
            (parts.prompt, "prompt"),
            (parts.field, "field"),
            (parts.feedback, "feedback"),
        ] {
            world
                .entity_mut(entity)
                .insert(BrpEntity::new("image", format!("{prefix}/{key}")));
        }
        register_close_button_at(
            world,
            root,
            BrpEntity::new("image", format!("{prefix}/close")),
        );
    }
}

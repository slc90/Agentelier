mod drawing;

use crate::image_window::{ImageEntry, entry_image, image_surface, open_image_window};
use agentelier_bridge_connection::{
    ImageEditOperation, ImageEditRequest, ImageEditStatus, MessageId, SessionImage,
};
use agentelier_ui_agent_host::{AgentHost, AgentHostSystems};
use agentelier_ui_runtime::window::WindowClosePhase;
use agentelier_ui_theme::secondary_button;
use bevy::{prelude::*, ui::InteractionDisabled, ui_widgets::Activate};
use bevy_widgetry::{
    text::WidgetryText,
    text_field::{WidgetryTextField, WidgetryTextFieldHeadless},
    window::WidgetryWindowInitialFocus,
};

#[derive(Component)]
struct ImageEditor {
    source: SessionImage,
    pending: Option<PendingEdit>,
    drawing: drawing::DrawingDraft,
    tools_eligible: bool,
}

struct PendingEdit {
    id: MessageId,
    text: Option<String>,
    operation: ImageEditOperation,
}

#[derive(Component, FromTemplate, Clone, Copy)]
struct EditorParts {
    field: Entity,
    send: Entity,
    feedback: Entity,
    surface: Entity,
    toolbar: Entity,
    comment_panel: Entity,
    comment_field: Entity,
    ratio_menu: Entity,
}

pub(super) fn install(app: &mut App) {
    drawing::install(app);
    app.add_systems(
        Update,
        (update_pending, sync_send).chain().after(AgentHostSystems),
    );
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
            template(move |_| Ok(ImageEditor { source: source.clone(), pending: None, drawing: drawing::DrawingDraft::default(), tools_eligible }))
            EditorParts { field: #Field, send: #Send, feedback: #Feedback, surface: #Surface, toolbar: #Toolbar, comment_panel: #CommentPanel, comment_field: #CommentField, ratio_menu: #RatioMenu }
            Node { width: percent(100), height: percent(100), min_height: px(0),
                padding: UiRect::all(px(12)), row_gap: px(8), flex_direction: FlexDirection::Column }
            Children [
                 #Toolbar @drawing::toolbar()--
                #RatioMenu @drawing::ratio_menu()--
                Name("ChatImageEditorCanvas")
                Node { width: percent(100), min_height: px(0), flex_grow: 1.0, flex_basis: px(0),
                    align_items: AlignItems::Center, justify_content: JustifyContent::Center, overflow: Overflow::clip() }
                Children [ #Surface @image_surface(image, size, None, bsn_list! { @drawing::overlay() }) @drawing::input() ]--
                #CommentPanel Name("ChatImageCommentPanel")
                Node { display: Display::None, flex_shrink: 0.0 }
                Children [
                    #CommentField Name("ChatImageCommentField")
                    @WidgetryTextField { @hint_text: {Some("选中图中位置后填写该处的评论".into())} }
                    template(|_| Ok(AccessibleLabel::new("位置评论")))
                    Node { width: percent(100) }
                ]--
                Node { column_gap: px(8), align_items: AlignItems::Center, flex_shrink: 0.0 }
                Children [
                    #Field Name("ChatImageEditField")
                    @WidgetryTextField { @hint_text: {Some("描述修改内容".into())}, @multiline: true, @visible_lines: {Some(2.0)} }
                    WidgetryWindowInitialFocus(0)
                    template(|_| Ok(AccessibleLabel::new("描述修改内容")))
                    Node { flex_grow: 1.0, min_width: px(0) }--
                    #Send Name("ChatImageEditSend")
                    @secondary_button(bsn_list! { Text("发送") WidgetryText })
                    on(send)
                ]--
                #Feedback Name("ChatImageEditFeedback") Text("") WidgetryText
                Node { flex_shrink: 0.0 }
            ]
        },
    )?;
    #[cfg(feature = "brp")]
    brp::register(world, root);
    Some(root)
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
    if state.pending.is_some() || world.get::<WindowClosePhase>(editor).is_some() {
        return false;
    }
    let parts = world
        .get::<EditorParts>(editor)
        .unwrap_or_else(|| panic!("Image editor has no controls"));
    let parts = *parts;
    let text = WidgetryTextFieldHeadless::text(world, parts.field)
        .unwrap_or_else(|error| panic!("Cannot read image edit draft: {error}"));
    let comment = WidgetryTextFieldHeadless::text(world, parts.comment_field)
        .unwrap_or_else(|error| panic!("Cannot read image comment draft: {error}"));
    let operation = match state.drawing.operation(&comment) {
        Ok(operation) => operation,
        Err(error) => {
            set_feedback(world, parts.feedback, error);
            return false;
        }
    };
    if operation.requires_prompt() && text.trim().is_empty() {
        set_feedback(world, parts.feedback, "请输入图片修改说明。".into());
        return false;
    }
    submit_operation(world, editor, Some(text), operation)
}

fn submit_shortcut(world: &mut World, editor: Entity, operation: ImageEditOperation) -> bool {
    let allowed = world
        .resource::<agentelier_ui_config::AppConfig>()
        .openai_api_enabled()
        && world
            .get::<ImageEditor>(editor)
            .is_some_and(|state| state.tools_eligible);
    allowed && submit_operation(world, editor, None, operation)
}

fn submit_operation(
    world: &mut World,
    editor: Entity,
    text: Option<String>,
    operation: ImageEditOperation,
) -> bool {
    let Some(state) = world.get::<ImageEditor>(editor) else {
        return false;
    };
    let closing = std::iter::successors(Some(editor), |entity| {
        world.get::<ChildOf>(*entity).map(ChildOf::parent)
    })
    .any(|entity| world.get::<WindowClosePhase>(entity).is_some());
    if state.pending.is_some() || closing {
        return false;
    }
    let parts = *world
        .get::<EditorParts>(editor)
        .unwrap_or_else(|| panic!("Image editor has no controls"));
    let request = ImageEditRequest {
        source: state.source.clone(),
        prompt: text.clone().unwrap_or_default(),
        operation: operation.clone(),
    };
    match AgentHost::submit_image_edit(world, request) {
        Ok(id) => {
            world
                .get_mut::<ImageEditor>(editor)
                .unwrap_or_else(|| panic!("Image editor disappeared"))
                .pending = Some(PendingEdit {
                id,
                text,
                operation,
            });
            set_feedback(world, parts.feedback, "正在编辑图片…".into());
            true
        }
        Err(reason) => {
            set_feedback(world, parts.feedback, reason);
            false
        }
    }
}

fn update_pending(world: &mut World) {
    let mut editors = world.query::<(Entity, &ImageEditor)>();
    let host = world.resource::<AgentHost>();
    let done: Vec<_> = editors
        .iter(world)
        .filter_map(|(entity, editor)| {
            let status = host.image_edit_status(editor.pending.as_ref()?.id)?;
            match status {
                ImageEditStatus::Pending | ImageEditStatus::Running => None,
                status => Some((entity, status)),
            }
        })
        .collect();
    for (entity, status) in done {
        let pending = world
            .get_mut::<ImageEditor>(entity)
            .and_then(|mut editor| editor.pending.take())
            .unwrap_or_else(|| panic!("Completed edit lost its pending request"));
        let parts = world
            .get::<EditorParts>(entity)
            .unwrap_or_else(|| panic!("Image editor has no controls"));
        let parts = *parts;
        let result = match status {
            ImageEditStatus::Succeeded { .. } => {
                world
                    .get_mut::<ImageEditor>(entity)
                    .unwrap_or_else(|| panic!("Image editor disappeared"))
                    .drawing
                    .clear_sent(&pending.operation);
                let current = WidgetryTextFieldHeadless::text(world, parts.field)
                    .unwrap_or_else(|error| panic!("Cannot read image edit draft: {error}"));
                if pending.text.as_deref() == Some(current.as_str()) {
                    WidgetryTextFieldHeadless::set_text_in_world(world, parts.field, "")
                        .unwrap_or_else(|error| {
                            panic!("Cannot clear submitted edit draft: {error}")
                        });
                }
                "已将新图片交付到来源会话。".into()
            }
            ImageEditStatus::Failed { reason } => reason,
            _ => unreachable!("Pending image edit entered completion"),
        };
        set_feedback(world, parts.feedback, result);
    }
}

fn sync_send(
    editors: Query<(&ImageEditor, &EditorParts)>,
    buttons: Query<Has<InteractionDisabled>>,
    mut commands: Commands,
) {
    for (editor, parts) in &editors {
        let disabled = editor.pending.is_some();
        if buttons.get(parts.send).is_ok_and(|value| value != disabled) {
            if disabled {
                commands.entity(parts.send).insert(InteractionDisabled);
            } else {
                commands.entity(parts.send).remove::<InteractionDisabled>();
            }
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
    use agentelier_ui_runtime::brp::{BrpEntity, Request, register_method};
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
            .get::<Children>(parts.toolbar)
            .into_iter()
            .chain(world.get::<Children>(parts.ratio_menu))
            .flatten()
            .copied()
            .map(|entity| {
                let name = world
                    .get::<Name>(entity)
                    .unwrap_or_else(|| panic!("Unnamed image tool"));
                (
                    entity,
                    name.as_str()
                        .trim_start_matches("ChatImageEditor")
                        .to_owned(),
                )
            })
            .collect();
        for (entity, name) in controls {
            world
                .entity_mut(entity)
                .insert(BrpEntity::new("image", format!("{prefix}/tool/{name}")));
        }
        for (entity, key) in [
            (root, "root"),
            (native, "native"),
            (editor, "content"),
            (parts.surface, "surface"),
            (parts.toolbar, "toolbar"),
            (parts.ratio_menu, "ratios"),
            (parts.comment_field, "comment"),
            (parts.field, "field"),
            (parts.send, "send"),
            (parts.feedback, "feedback"),
        ] {
            world
                .entity_mut(entity)
                .insert(BrpEntity::new("image", format!("{prefix}/{key}")));
        }
    }
}

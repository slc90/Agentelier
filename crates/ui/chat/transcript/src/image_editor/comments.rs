use super::{EditorParts, ImageEditor};
use agentelier_bridge_connection::{ImageComment, ImagePoint, MAX_IMAGE_COMMENTS};
use bevy::{
    input::keyboard::KeyboardInput,
    input_focus::{FocusedInput, InputFocus},
    prelude::*,
    text::EditableText,
    ui::{ComputedNode, InteractionDisabled, UiGlobalTransform, UiSystems},
};
use bevy_widgetry::text_field::WidgetryTextFieldHeadless;

const MIN_PIN_HIT_RADIUS: f32 = 18.0;
const SCALED_PIN_HIT_RADIUS: f32 = 0.018;
const PANEL_WIDTH: f32 = 330.0;
const INITIAL_PANEL_HEIGHT: f32 = 52.0;
const PANEL_OFFSET: f32 = 16.0;

#[derive(Default)]
pub(super) struct Comments {
    pub(super) saved: Vec<ImageComment>,
    editing: Option<CommentEdit>,
}

#[derive(Clone, Copy)]
enum CommentEdit {
    New(ImagePoint),
    Existing(usize),
}

impl Comments {
    fn anchor(&self) -> Option<ImagePoint> {
        match self.editing? {
            CommentEdit::New(point) => Some(point),
            CommentEdit::Existing(index) => Some(self.saved[index].point),
        }
    }

    pub(super) fn preview(&self) -> Vec<ImageComment> {
        let mut comments = self.saved.clone();
        if let Some(CommentEdit::New(point)) = self.editing {
            comments.push(ImageComment {
                point,
                text: String::new(),
            });
        }
        comments
    }

    pub(super) fn editing(&self) -> bool {
        self.editing.is_some()
    }
}

pub(super) fn install(app: &mut App) {
    app.add_systems(PostUpdate, position_panel.before(UiSystems::Layout));
}

pub(super) fn pick(world: &mut World, entity: Entity, point: ImagePoint) {
    let Some(parts) = world.get::<EditorParts>(entity).copied() else {
        return;
    };
    let size = world
        .get::<ComputedNode>(parts.surface)
        .map_or(Vec2::ZERO, |node| node.size() * node.inverse_scale_factor());
    let mut editor = world
        .get_mut::<ImageEditor>(entity)
        .unwrap_or_else(|| panic!("Missing image editor"));
    if !editor.drawing.comment_mode() && !editor.drawing.text_tool() {
        return;
    }
    if editor.drawing.text_tool() {
        if editor.drawing.markup.text_point.is_none() && editor.drawing.markup.can_add_label() {
            editor.drawing.markup.text_point = Some(point);
            open_field(world, parts, "");
        }
        return;
    }
    let comments = &mut editor.drawing.comments;
    if comments.editing() {
        return;
    }
    let hit_radius = MIN_PIN_HIT_RADIUS.max(size.max_element() * SCALED_PIN_HIT_RADIUS);
    let existing = comments.saved.iter().position(|comment| {
        let delta = Vec2::new(comment.point.x - point.x, comment.point.y - point.y) * size;
        delta.length() <= hit_radius
    });
    let text = if let Some(index) = existing {
        comments.editing = Some(CommentEdit::Existing(index));
        comments.saved[index].text.clone()
    } else if comments.saved.len() < MAX_IMAGE_COMMENTS {
        comments.editing = Some(CommentEdit::New(point));
        String::new()
    } else {
        super::set_feedback(
            world,
            parts.feedback,
            format!("最多可添加 {MAX_IMAGE_COMMENTS} 条位置评论。"),
        );
        return;
    };
    open_field(world, parts, &text);
}

fn open_field(world: &mut World, parts: EditorParts, text: &str) {
    WidgetryTextFieldHeadless::set_text_in_world(world, parts.comment_field, text)
        .unwrap_or_else(|error| panic!("Cannot show location comment: {error}"));
    // Window focus validation rejects targets beneath a hidden panel.
    world
        .get_mut::<Node>(parts.comment_panel)
        .unwrap_or_else(|| panic!("Missing image comment panel"))
        .display = Display::Flex;
    WidgetryTextFieldHeadless::focus_in_world(world, parts.comment_field)
        .unwrap_or_else(|error| panic!("Cannot focus location comment: {error}"));
}

pub(super) fn confirm(world: &mut World, entity: Entity) {
    let Some(parts) = world.get::<EditorParts>(entity).copied() else {
        return;
    };
    let text = WidgetryTextFieldHeadless::text(world, parts.comment_field)
        .unwrap_or_else(|error| panic!("Cannot read location comment: {error}"));
    let text = text.trim();
    let mut editor = world
        .get_mut::<ImageEditor>(entity)
        .unwrap_or_else(|| panic!("Missing image editor"));
    if text.is_empty() {
        return;
    }
    if editor.drawing.text_tool() && editor.drawing.markup.text_point.is_some() {
        editor.drawing.markup.confirm_label(text.into());
        clear_focus(world, parts.comment_field);
        return;
    }
    if !editor.drawing.comment_mode() {
        return;
    }
    let comments = &mut editor.drawing.comments;
    match comments.editing.take() {
        Some(CommentEdit::New(point)) => comments.saved.push(ImageComment {
            point,
            text: text.into(),
        }),
        Some(CommentEdit::Existing(index)) => comments.saved[index].text = text.into(),
        None => return,
    }
    clear_focus(world, parts.comment_field);
}

pub(super) fn cancel(world: &mut World, entity: Entity) {
    if let Some(parts) = world.get::<EditorParts>(entity).copied()
        && let Some(mut editor) = world.get_mut::<ImageEditor>(entity)
    {
        let was_comment = editor.drawing.comments.editing.take().is_some();
        let was_label = editor.drawing.markup.text_point.take().is_some();
        if was_comment || was_label {
            clear_focus(world, parts.comment_field);
        }
    }
}

fn clear_focus(world: &mut World, field: Entity) {
    let editor = world
        .get::<WidgetryTextFieldHeadless>(field)
        .map(|field| field.editor);
    let mut focus = world.resource_mut::<InputFocus>();
    if focus.get() == editor {
        focus.clear();
    }
}

pub(super) fn keyboard(
    mut event: On<FocusedInput<KeyboardInput>>,
    text: Query<&EditableText>,
    parents: Query<&ChildOf>,
    editors: Query<&ImageEditor>,
    mut commands: Commands,
) {
    if !matches!(event.input.key_code, KeyCode::Enter | KeyCode::NumpadEnter)
        || !event.input.state.is_pressed()
        || event.input.repeat
        || text
            .get(event.focused_entity)
            .is_ok_and(EditableText::is_composing)
    {
        return;
    }
    if let Some(entity) = parents.iter_ancestors(event.focused_entity).find(|entity| {
        editors.get(*entity).is_ok_and(|editor| {
            editor.drawing.comments.editing() || editor.drawing.markup.text_point.is_some()
        })
    }) {
        event.propagate(false);
        commands.queue(move |world: &mut World| confirm(world, entity));
    }
}

fn position_panel(
    editors: Query<(&ImageEditor, &EditorParts)>,
    layout: Query<(&ComputedNode, &UiGlobalTransform)>,
    mut panels: Query<&mut Node>,
    fields: Query<&WidgetryTextFieldHeadless>,
    text: Query<&EditableText>,
    disabled: Query<Has<InteractionDisabled>>,
    mut commands: Commands,
) {
    for (editor, parts) in &editors {
        let mut panel = panels
            .get_mut(parts.comment_panel)
            .unwrap_or_else(|error| panic!("Missing image comment panel: {error}"));
        let drawing = &editor.drawing;
        let Some(point) = drawing
            .comments
            .anchor()
            .filter(|_| drawing.comment_mode())
            .or_else(|| drawing.markup.text_point.filter(|_| drawing.text_tool()))
        else {
            panel.set_if_neq(Node {
                display: Display::None,
                ..panel.clone()
            });
            continue;
        };
        let (surface, surface_transform) = layout
            .get(parts.surface)
            .unwrap_or_else(|error| panic!("Missing image surface layout: {error}"));
        let (canvas, canvas_transform) = layout
            .get(parts.canvas)
            .unwrap_or_else(|error| panic!("Missing image canvas layout: {error}"));
        let Some(inverse) = canvas_transform.try_inverse() else {
            continue;
        };
        let local = (Vec2::new(point.x, point.y) - 0.5) * surface.size();
        let anchor = (inverse.transform_point2(surface_transform.transform_point2(local))
            + canvas.size() * 0.5)
            * canvas.inverse_scale_factor();
        let bounds = canvas.size() * canvas.inverse_scale_factor();
        let width = PANEL_WIDTH.min(bounds.x);
        let height = layout
            .get(parts.comment_panel)
            .ok()
            .map(|(node, _)| node.size().y * node.inverse_scale_factor())
            .filter(|height| *height > 0.0)
            .unwrap_or(INITIAL_PANEL_HEIGHT);
        let right = anchor.x + PANEL_OFFSET;
        let x = if right + width <= bounds.x {
            right
        } else {
            anchor.x - PANEL_OFFSET - width
        };
        let y = anchor.y - height * 0.5;
        let next = Node {
            display: Display::Flex,
            width: px(width),
            left: px(x.clamp(0.0, (bounds.x - width).max(0.0))),
            top: px(y.clamp(0.0, (bounds.y - height).max(0.0))),
            ..panel.clone()
        };
        panel.set_if_neq(next);
        let is_empty = fields
            .get(parts.comment_field)
            .ok()
            .and_then(|field| text.get(field.editor).ok())
            .is_none_or(|editor| editor.value().to_string().trim().is_empty());
        super::set_disabled(&disabled, &mut commands, parts.comment_save, is_empty);
    }
}

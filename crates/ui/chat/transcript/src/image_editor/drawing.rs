use super::{EditorParts, ImageEditor};
use agentelier_bridge_connection::{
    ImageComment, ImageEditOperation, ImagePoint, ImageRatio, ImageStroke, MAX_IMAGE_COMMENTS,
    paint_comments, paint_erase_preview, paint_markup,
};
use agentelier_ui_config::AppConfig;
use agentelier_ui_theme::secondary_button;
use bevy::{
    asset::RenderAssetUsages,
    picking::{
        events::{PointerDrag, PointerDragEnd, PointerPress, PointerRelease},
        pointer::{PointerButton, PointerId},
    },
    prelude::*,
    ui::{ComputedNode, UiGlobalTransform},
    ui_widgets::Activate,
};
use bevy_widgetry::{text::WidgetryText, text_field::WidgetryTextFieldHeadless};

const PREVIEW_EDGE: f32 = 512.0;
const MAX_DRAFT_STROKES: usize = 128;
const MAX_DRAFT_POINTS: usize = 8192;
const COMMENT_SELECT_RADIUS: f32 = 18.0;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Text,
    Markup,
    Erase,
    Comments,
}

#[derive(Default)]
pub(super) struct DrawingDraft {
    mode: Mode,
    markup: Vec<ImageStroke>,
    erase: Vec<ImageStroke>,
    comments: Vec<ImageComment>,
    selected: Option<usize>,
    ratio_open: bool,
    active: Option<PointerId>,
    replace_next: bool,
}

impl DrawingDraft {
    fn strokes_mut(&mut self) -> Option<&mut Vec<ImageStroke>> {
        match self.mode {
            Mode::Markup => Some(&mut self.markup),
            Mode::Erase => Some(&mut self.erase),
            Mode::Text | Mode::Comments => None,
        }
    }

    pub(super) fn operation(&self, current_comment: &str) -> Result<ImageEditOperation, String> {
        match self.mode {
            Mode::Text => Ok(ImageEditOperation::Text),
            Mode::Markup if self.markup.is_empty() => Err("请先在图片上画出要修改的位置。".into()),
            Mode::Markup => Ok(ImageEditOperation::Markup {
                strokes: self.markup.clone(),
            }),
            Mode::Erase if self.erase.is_empty() => Err("请先涂过要擦除的范围。".into()),
            Mode::Erase => Ok(ImageEditOperation::Erase {
                strokes: self.erase.clone(),
            }),
            Mode::Comments => {
                let mut comments = self.comments.clone();
                if let Some(index) = self.selected {
                    comments[index].text = current_comment.trim().into();
                }
                if comments.is_empty()
                    || comments
                        .iter()
                        .any(|comment| comment.text.trim().is_empty())
                {
                    return Err("请为每个已选位置填写评论，或撤销空白评论。".into());
                }
                Ok(ImageEditOperation::Comments { comments })
            }
        }
    }

    pub(super) fn clear_sent(&mut self, operation: &ImageEditOperation) {
        if matches!(operation, ImageEditOperation::Comments { .. }) {
            self.comments.clear();
            self.selected = None;
        }
        if let ImageEditOperation::Erase { strokes } = operation
            && self.erase == *strokes
        {
            self.erase.clear();
        }
        if let ImageEditOperation::Markup { strokes } = operation
            && self.markup == *strokes
        {
            self.markup.clear();
        }
    }
}

#[derive(Clone, Copy, Component)]
enum Control {
    Mode(Mode),
    Undo,
    Replace,
    RemoveBackground,
    ResizeMenu,
    Reframe(ImageRatio),
}

#[derive(Component)]
struct Overlay;

pub(super) fn install(app: &mut App) {
    app.add_systems(Update, (sync_toolbar, render_drawing).chain());
}

pub(super) fn toolbar() -> impl Scene {
    bsn! {
        Name("ChatImageEditorToolbar")
        Node { display: Display::None, column_gap: px(8), flex_shrink: 0.0 }
        Children [
            @button("文字", Control::Mode(Mode::Text))--
            @button("标注", Control::Mode(Mode::Markup))--
            @button("添加评论", Control::Mode(Mode::Comments))--
            @button("擦除", Control::Mode(Mode::Erase))--
            @button("移除背景", Control::RemoveBackground)--
            @button("调整大小", Control::ResizeMenu)--
            @button("撤销", Control::Undo)--
            @button("重画上一笔", Control::Replace)
        ]
    }
}

pub(super) fn ratio_menu() -> impl Scene {
    bsn! {
        Name("ChatImageAspectRatios")
        Node { display: Display::None, flex_shrink: 0.0, column_gap: px(8), flex_wrap: FlexWrap::Wrap }
        Children [
            @ratio_button(ImageRatio::Square)--
            @ratio_button(ImageRatio::Portrait)--
            @ratio_button(ImageRatio::Landscape)--
            @ratio_button(ImageRatio::Wide)--
            @ratio_button(ImageRatio::Tall)--
            @button("取消", Control::ResizeMenu)
        ]
    }
}

fn ratio_button(ratio: ImageRatio) -> impl Scene {
    button(ratio.label(), Control::Reframe(ratio))
}

fn button(label: &'static str, control: Control) -> impl Scene {
    bsn! {
        Name({format!("ChatImageEditor{label}")})
        template(move |_| Ok(control))
        @secondary_button(bsn_list! { Text({label}) WidgetryText })
        on(activate)
    }
}

pub(super) fn overlay() -> impl Scene {
    bsn! {
        Name("ChatImageDrawingOverlay")
        template(|_| Ok(Overlay))
        Pickable::IGNORE
        ImageNode
        Node { display: Display::None, position_type: PositionType::Absolute, width: percent(100), height: percent(100) }
    }
}

pub(super) fn input() -> impl Scene {
    bsn! { on(press) on(drag) on(end_drag) on(release) }
}

fn activate(
    event: On<Activate>,
    controls: Query<&Control>,
    parents: Query<&ChildOf>,
    mut editors: Query<&mut ImageEditor>,
    config: Res<AppConfig>,
    mut commands: Commands,
) {
    let Some(entity) = parents
        .iter_ancestors(event.entity)
        .find(|entity| editors.contains(*entity))
    else {
        return;
    };
    let mut editor = editors
        .get_mut(entity)
        .unwrap_or_else(|error| panic!("Missing image editor: {error}"));
    if !editor.tools_eligible || !config.openai_api_enabled() || editor.pending.is_some() {
        return;
    }
    let control = controls
        .get(event.entity)
        .unwrap_or_else(|error| panic!("Missing image tool: {error}"));
    match control {
        Control::ResizeMenu => editor.drawing.ratio_open = !editor.drawing.ratio_open,
        Control::Reframe(ratio) => {
            if editor.drawing.ratio_open {
                editor.drawing.ratio_open = false;
                let ratio = *ratio;
                commands.queue(move |world: &mut World| {
                    super::submit_shortcut(world, entity, ImageEditOperation::Reframe { ratio });
                });
            }
        }
        Control::RemoveBackground => {
            commands.queue(move |world: &mut World| {
                super::submit_shortcut(world, entity, ImageEditOperation::RemoveBackground);
            });
        }
        Control::Mode(mode) => {
            editor.drawing.mode = *mode;
            editor.drawing.active = None;
            editor.drawing.replace_next = false;
        }
        Control::Undo if editor.drawing.mode == Mode::Comments => {
            commands.queue(move |world: &mut World| update_comment(world, entity, None));
        }
        Control::Undo => {
            if let Some(strokes) = editor.drawing.strokes_mut() {
                strokes.pop();
            }
            editor.drawing.active = None;
        }
        Control::Replace => {
            editor.drawing.active = None;
            editor.drawing.replace_next = editor
                .drawing
                .strokes_mut()
                .is_some_and(|strokes| !strokes.is_empty());
        }
    }
}

fn sync_toolbar(
    config: Res<AppConfig>,
    mut editors: Query<(&mut ImageEditor, &EditorParts)>,
    mut nodes: Query<&mut Node>,
) {
    for (mut editor, parts) in &mut editors {
        let enabled = editor.tools_eligible && config.openai_api_enabled();
        let display = if enabled {
            Display::Flex
        } else {
            Display::None
        };
        let mut toolbar = nodes
            .get_mut(parts.toolbar)
            .unwrap_or_else(|error| panic!("Missing image editor toolbar: {error}"));
        toolbar
            .reborrow()
            .map_unchanged(|node| &mut node.display)
            .set_if_neq(display);
        let comment_display = if enabled && editor.drawing.mode == Mode::Comments {
            Display::Flex
        } else {
            Display::None
        };
        if let Ok(mut panel) = nodes.get_mut(parts.comment_panel) {
            panel
                .reborrow()
                .map_unchanged(|node| &mut node.display)
                .set_if_neq(comment_display);
        }
        if !enabled && editor.drawing.ratio_open {
            editor.drawing.ratio_open = false;
        }
        let ratio_display = if enabled && editor.drawing.ratio_open {
            Display::Flex
        } else {
            Display::None
        };
        if let Ok(mut ratio_menu) = nodes.get_mut(parts.ratio_menu) {
            ratio_menu
                .reborrow()
                .map_unchanged(|node| &mut node.display)
                .set_if_neq(ratio_display);
        }
        if !enabled && editor.drawing.mode != Mode::Text {
            editor.drawing.mode = Mode::Text;
        }
    }
}

type Surfaces<'w, 's> = Query<'w, 's, (&'static ComputedNode, &'static UiGlobalTransform)>;

fn image_point(surface: Entity, pointer: Vec2, surfaces: &Surfaces) -> Option<ImagePoint> {
    let (node, transform) = surfaces.get(surface).ok()?;
    let local = transform
        .try_inverse()?
        .transform_point2(pointer / node.inverse_scale_factor());
    let uv = local / node.size() + Vec2::splat(0.5);
    ((0.0..=1.0).contains(&uv.x) && (0.0..=1.0).contains(&uv.y))
        .then_some(ImagePoint { x: uv.x, y: uv.y })
}

fn press(
    event: On<PointerPress>,
    surfaces: Surfaces,
    parents: Query<&ChildOf>,
    mut editors: Query<&mut ImageEditor>,
    config: Res<AppConfig>,
    mut commands: Commands,
) {
    let Some(point) = image_point(event.entity, event.pointer.position, &surfaces) else {
        return;
    };
    if event.button != PointerButton::Primary || !config.openai_api_enabled() {
        return;
    }
    if let Some(entity) = parents
        .iter_ancestors(event.entity)
        .find(|entity| editors.contains(*entity))
        && editors.get(entity).is_ok_and(|editor| {
            editor.tools_eligible
                && editor.pending.is_none()
                && editor.drawing.mode == Mode::Comments
        })
    {
        commands.queue(move |world: &mut World| update_comment(world, entity, Some(point)));
        return;
    }
    if let Some(mut editor) = drawing_editor(event.entity, &parents, &mut editors) {
        let draft = &mut editor.drawing;
        draft.active = None;
        let replace = std::mem::take(&mut draft.replace_next);
        if let Some(strokes) = draft.strokes_mut() {
            if replace {
                strokes.pop();
            }
            if strokes.len() < MAX_DRAFT_STROKES
                && strokes.iter().map(Vec::len).sum::<usize>() < MAX_DRAFT_POINTS
            {
                strokes.push(vec![point]);
                draft.active = Some(event.pointer.id);
            }
        }
    }
}

fn update_comment(world: &mut World, entity: Entity, point: Option<ImagePoint>) {
    let Some(parts) = world.get::<EditorParts>(entity).copied() else {
        return;
    };
    let (node, current) = (
        world
            .get::<ComputedNode>(parts.surface)
            .map_or(Vec2::ZERO, ComputedNode::size),
        WidgetryTextFieldHeadless::text(world, parts.comment_field)
            .unwrap_or_else(|error| panic!("Cannot read location comment: {error}")),
    );
    let mut editor = world
        .get_mut::<ImageEditor>(entity)
        .unwrap_or_else(|| panic!("Missing image editor"));
    if editor.pending.is_some() || editor.drawing.mode != Mode::Comments {
        return;
    }
    let draft = &mut editor.drawing;
    if let Some(selected) = draft.selected {
        draft.comments[selected].text = current;
    }
    draft.selected = if let Some(point) = point {
        let selected = draft.comments.iter().position(|comment| {
            let delta = Vec2::new(comment.point.x - point.x, comment.point.y - point.y) * node;
            delta.length() <= COMMENT_SELECT_RADIUS
        });
        selected.or_else(|| {
            if draft.comments.len() >= MAX_IMAGE_COMMENTS {
                return None;
            }
            let index = draft.comments.len();
            draft.comments.push(ImageComment {
                point,
                text: String::new(),
            });
            Some(index)
        })
    } else {
        if let Some(index) = draft.selected {
            draft.comments.remove(index);
        }
        draft.comments.len().checked_sub(1)
    };
    let next = draft
        .selected
        .map_or_else(String::new, |index| draft.comments[index].text.clone());
    WidgetryTextFieldHeadless::set_text_in_world(world, parts.comment_field, &next)
        .unwrap_or_else(|error| panic!("Cannot show location comment: {error}"));
}

fn drag(
    event: On<PointerDrag>,
    surfaces: Surfaces,
    parents: Query<&ChildOf>,
    mut editors: Query<&mut ImageEditor>,
    config: Res<AppConfig>,
) {
    let Some(point) = image_point(event.entity, event.pointer.position, &surfaces) else {
        return;
    };
    if event.button != PointerButton::Primary || !config.openai_api_enabled() {
        return;
    }
    if let Some(mut editor) = drawing_editor(event.entity, &parents, &mut editors)
        && editor.drawing.active == Some(event.pointer.id)
        && let Some(strokes) = editor.drawing.strokes_mut()
        && strokes.iter().map(Vec::len).sum::<usize>() < MAX_DRAFT_POINTS
        && let Some(stroke) = strokes.last_mut()
        && stroke.last() != Some(&point)
    {
        stroke.push(point);
    }
}

fn end_drag(
    event: On<PointerDragEnd>,
    parents: Query<&ChildOf>,
    mut editors: Query<&mut ImageEditor>,
) {
    end_stroke(
        event.entity,
        event.pointer.id,
        event.button,
        &parents,
        &mut editors,
    );
}

fn release(
    event: On<PointerRelease>,
    parents: Query<&ChildOf>,
    mut editors: Query<&mut ImageEditor>,
) {
    end_stroke(
        event.entity,
        event.pointer.id,
        event.button,
        &parents,
        &mut editors,
    );
}

fn end_stroke(
    surface: Entity,
    pointer: PointerId,
    button: PointerButton,
    parents: &Query<&ChildOf>,
    editors: &mut Query<&mut ImageEditor>,
) {
    if button == PointerButton::Primary
        && let Some(mut editor) = drawing_editor(surface, parents, editors)
        && editor.drawing.active == Some(pointer)
    {
        editor.drawing.active = None;
    }
}

fn drawing_editor<'a>(
    surface: Entity,
    parents: &Query<&ChildOf>,
    editors: &'a mut Query<&mut ImageEditor>,
) -> Option<Mut<'a, ImageEditor>> {
    let entity = parents
        .iter_ancestors(surface)
        .find(|entity| editors.contains(*entity))?;
    let editor = editors.get_mut(entity).ok()?;
    (editor.tools_eligible
        && editor.pending.is_none()
        && matches!(editor.drawing.mode, Mode::Markup | Mode::Erase))
    .then_some(editor)
}

fn render_drawing(
    editors: Query<(&ImageEditor, &EditorParts), Changed<ImageEditor>>,
    surface: Query<(&ImageNode, &Children), Without<Overlay>>,
    mut overlays: Query<(&mut ImageNode, &mut Node), With<Overlay>>,
    mut images: ResMut<Assets<Image>>,
) {
    for (editor, parts) in &editors {
        let (original, children) = surface
            .get(parts.surface)
            .unwrap_or_else(|error| panic!("Missing image drawing canvas: {error}"));
        let (mut overlay, mut node) = overlays
            .get_mut(children[0])
            .unwrap_or_else(|error| panic!("Missing image drawing overlay: {error}"));
        let empty = match editor.drawing.mode {
            Mode::Text => true,
            Mode::Markup => editor.drawing.markup.is_empty(),
            Mode::Erase => editor.drawing.erase.is_empty(),
            Mode::Comments => editor.drawing.comments.is_empty(),
        };
        if empty {
            node.display = Display::None;
            continue;
        }
        let size = original
            .rect
            .unwrap_or_else(|| panic!("Image drawing canvas has no source rect"))
            .size();
        let size = (size * (PREVIEW_EDGE / size.max_element()).min(1.0))
            .round()
            .max(Vec2::ONE)
            .as_uvec2();
        let pixels = match editor.drawing.mode {
            Mode::Markup => paint_markup(size.x, size.y, &editor.drawing.markup),
            Mode::Erase => paint_erase_preview(size.x, size.y, &editor.drawing.erase),
            Mode::Comments => paint_comments(size.x, size.y, &editor.drawing.comments),
            Mode::Text => unreachable!("Image drawing has no active overlay"),
        };
        overlay.image = images.add(Image::from_dynamic(
            pixels.into(),
            true,
            RenderAssetUsages::RENDER_WORLD,
        ));
        node.display = Display::Flex;
    }
}

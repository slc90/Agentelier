use super::{
    EditorParts, ImageEditor, comments, controls,
    markup::{self, Markup, Tool},
};
use agentelier_bridge_connection::{
    DEFAULT_ERASE_WIDTH, ImageEditOperation, ImagePoint, ImageRatio, ImageStroke, MarkupColor,
    paint_comments, paint_erase_preview, paint_markup,
};
use agentelier_ui_config::AppConfig;
use bevy::{
    asset::RenderAssetUsages,
    picking::{
        events::{
            PointerClick, PointerDrag, PointerDragEnd, PointerMove, PointerOut, PointerPress,
            PointerRelease,
        },
        pointer::{PointerButton, PointerId},
    },
    prelude::*,
    ui::{ComputedNode, UiGlobalTransform},
    ui_widgets::Activate,
};

const PREVIEW_EDGE: f32 = 512.0;
const MAX_DRAFT_STROKES: usize = 128;
const MAX_DRAFT_POINTS: usize = 8192;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Mode {
    #[default]
    Text,
    Markup,
    Erase,
    Comments,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Menu {
    #[default]
    None,
    Ratios,
    Shapes,
    Palette,
}

pub(super) struct DrawingDraft {
    mode: Mode,
    pub(super) markup: Markup,
    erase: Vec<ImageStroke>,
    erase_widths: Vec<f32>,
    erase_width: f32,
    pub(super) comments: comments::Comments,
    menu: Menu,
    active: Option<PointerId>,
}

impl Default for DrawingDraft {
    fn default() -> Self {
        Self {
            mode: Mode::Text,
            markup: Markup::default(),
            erase: Vec::new(),
            erase_widths: Vec::new(),
            erase_width: DEFAULT_ERASE_WIDTH,
            comments: comments::Comments::default(),
            menu: Menu::None,
            active: None,
        }
    }
}

impl DrawingDraft {
    fn begin_stroke(&mut self, point: ImagePoint, pointer: PointerId) {
        let started = if self.mode == Mode::Markup {
            self.markup.begin(point)
        } else if self.erase.len() < MAX_DRAFT_STROKES
            && self.erase.iter().map(Vec::len).sum::<usize>() < MAX_DRAFT_POINTS
        {
            self.erase.push(vec![point]);
            self.erase_widths.push(self.erase_width);
            true
        } else {
            false
        };
        self.active = started.then_some(pointer);
    }

    pub(super) fn markup_mode(&self) -> bool {
        self.mode == Mode::Markup
    }

    pub(super) fn text_tool(&self) -> bool {
        self.markup_mode() && self.markup.tool == Tool::Text
    }

    pub(super) fn set_erase_width(&mut self, width: f32) {
        self.erase_width = width;
    }

    pub(super) fn highlighted(&self, control: Control) -> bool {
        match control {
            Control::MarkupTool(tool) => self.markup.tool == tool,
            Control::ShapeMenu => {
                matches!(self.markup.tool, Tool::Rectangle | Tool::Ellipse)
                    || self.menu == Menu::Shapes
            }
            Control::ResizeMenu => self.menu == Menu::Ratios,
            _ => false,
        }
    }

    pub(super) fn can_redo(&self) -> bool {
        self.markup_mode() && self.markup.can_redo()
    }

    pub(super) fn can_submit_prompt(&self) -> bool {
        matches!(self.mode, Mode::Text | Mode::Markup) && self.markup.text_point.is_none()
    }

    pub(super) fn comment_mode(&self) -> bool {
        self.mode == Mode::Comments
    }

    pub(super) fn can_send_selection(&self) -> bool {
        match self.mode {
            Mode::Comments => !self.comments.editing() && !self.comments.saved.is_empty(),
            Mode::Erase => !self.erase.is_empty() && self.active.is_none(),
            _ => false,
        }
    }

    pub(super) fn can_undo(&self) -> bool {
        match self.mode {
            Mode::Text => false,
            Mode::Markup => self.markup.can_undo(),
            Mode::Erase => !self.erase.is_empty(),
            Mode::Comments => !self.comments.saved.is_empty() && !self.comments.editing(),
        }
    }

    pub(super) fn operation(&self, markup_enabled: bool) -> Result<ImageEditOperation, String> {
        match self.mode {
            Mode::Text if markup_enabled => Ok(self.markup.operation().unwrap_or_default()),
            Mode::Text => Ok(ImageEditOperation::Text),
            Mode::Markup => self
                .markup
                .operation()
                .ok_or_else(|| "请先完成图片上的标注。".into()),
            Mode::Erase if !self.can_send_selection() => Err("请先涂过要擦除的范围。".into()),
            Mode::Erase => Ok(ImageEditOperation::Erase {
                strokes: self.erase.clone(),
                brush_widths: self.erase_widths.clone(),
            }),
            Mode::Comments if !self.can_send_selection() => {
                Err("请先确认要发送的位置评论。".into())
            }
            Mode::Comments => Ok(ImageEditOperation::Comments {
                comments: self.comments.saved.clone(),
            }),
        }
    }
}

#[derive(Clone, Copy, Component)]
pub(super) enum Control {
    Mode(Mode),
    Undo,
    Exit,
    RemoveBackground,
    ResizeMenu,
    Reframe(ImageRatio),
    MarkupTool(Tool),
    ShapeMenu,
    PaletteMenu,
    MarkupColor(MarkupColor),
    Redo,
    SaveComment,
    CancelComment,
}

#[derive(Component)]
struct Overlay;

#[derive(Component)]
pub(super) struct BrushCursor;

pub(super) fn install(app: &mut App) {
    app.add_systems(
        Update,
        (
            sync_toolbar,
            controls::sync_active_controls,
            render_drawing,
            markup::render_labels,
        )
            .chain(),
    );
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
    bsn! { on(pick_position) on(press) on(drag) on(end_drag) on(release) on(move_cursor) on(hide_cursor) }
}

pub(super) fn activate(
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
    let control = controls
        .get(event.entity)
        .unwrap_or_else(|error| panic!("Missing image tool: {error}"));
    if !editor.tools_eligible || !config.openai_api_enabled() {
        return;
    }
    match control {
        Control::ResizeMenu => {
            editor.drawing.menu = if editor.drawing.menu == Menu::Ratios {
                Menu::None
            } else {
                Menu::Ratios
            };
        }
        Control::Reframe(ratio) => {
            if editor.drawing.menu == Menu::Ratios {
                editor.drawing.menu = Menu::None;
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
            editor.drawing.markup.finish();
            editor.drawing.active = None;
            editor.drawing.menu = Menu::None;
            commands.queue(move |world: &mut World| {
                if let Some(feedback) = world.get::<EditorParts>(entity).map(|parts| parts.feedback)
                {
                    super::set_feedback(world, feedback, String::new());
                }
            });
        }
        Control::Exit => {
            editor.drawing.mode = Mode::Text;
            editor.drawing.markup.finish();
            editor.drawing.active = None;
            editor.drawing.menu = Menu::None;
            commands.queue(move |world: &mut World| comments::cancel(world, entity));
        }
        Control::SaveComment => {
            commands.queue(move |world: &mut World| comments::confirm(world, entity));
        }
        Control::CancelComment => {
            commands.queue(move |world: &mut World| comments::cancel(world, entity));
        }
        Control::MarkupTool(tool) => {
            editor.drawing.markup.finish();
            editor.drawing.active = None;
            editor.drawing.markup.tool = *tool;
            editor.drawing.menu = Menu::None;
            commands.queue(move |world: &mut World| comments::cancel(world, entity));
        }
        Control::ShapeMenu => {
            editor.drawing.menu = if editor.drawing.menu == Menu::Shapes {
                Menu::None
            } else {
                Menu::Shapes
            };
        }
        Control::PaletteMenu => {
            editor.drawing.menu = if editor.drawing.menu == Menu::Palette {
                Menu::None
            } else {
                Menu::Palette
            };
        }
        Control::MarkupColor(color) => {
            editor.drawing.markup.set_color(*color);
            editor.drawing.menu = Menu::None;
        }
        Control::Redo => editor.drawing.markup.redo(),
        Control::Undo if editor.drawing.mode == Mode::Comments => {
            if !editor.drawing.comments.editing() {
                editor.drawing.comments.saved.pop();
            }
        }
        Control::Undo if editor.drawing.markup_mode() => editor.drawing.markup.undo(),
        Control::Undo => {
            editor.drawing.erase.pop();
            editor.drawing.erase_widths.pop();
            editor.drawing.active = None;
        }
    }
}

fn sync_toolbar(
    config: Res<AppConfig>,
    mut editors: Query<(Entity, &mut ImageEditor, &EditorParts)>,
    mut nodes: Query<&mut Node>,
    mut labels: Query<&mut Text>,
    children: Query<&Children>,
    cursors: Query<(), With<BrushCursor>>,
    mut commands: Commands,
) {
    for (entity, mut editor, parts) in &mut editors {
        let enabled = editor.tools_eligible && config.openai_api_enabled();
        if !enabled && (editor.drawing.mode != Mode::Text || editor.drawing.menu != Menu::None) {
            editor.drawing.mode = Mode::Text;
            editor.drawing.active = None;
            editor.drawing.markup.finish();
            editor.drawing.menu = Menu::None;
            commands.queue(move |world: &mut World| comments::cancel(world, entity));
        }
        let draft = &editor.drawing;
        let selection = matches!(draft.mode, Mode::Erase | Mode::Comments);
        let feedback_shown = labels
            .get(parts.feedback)
            .is_ok_and(|text| !text.0.is_empty());
        for (entity, visible) in [
            (parts.bar, enabled),
            (parts.toolbar, enabled && draft.mode == Mode::Text),
            (parts.markup_tools, enabled && draft.mode == Mode::Markup),
            (parts.context, enabled && selection),
            (parts.brush_slider, enabled && draft.mode == Mode::Erase),
            (parts.ratio_menu, enabled && draft.menu == Menu::Ratios),
            (parts.shape_menu, enabled && draft.menu == Menu::Shapes),
            (parts.palette_menu, enabled && draft.menu == Menu::Palette),
            (parts.context_undo, draft.comment_mode()),
            (parts.prompt, !selection),
            (parts.feedback, feedback_shown),
        ] {
            let display = if visible {
                Display::Flex
            } else {
                Display::None
            };
            nodes
                .get_mut(entity)
                .unwrap_or_else(|error| panic!("Missing image editor control layout: {error}"))
                .map_unchanged(|node| &mut node.display)
                .set_if_neq(display);
        }
        if draft.mode != Mode::Erase
            && let Ok(parts) = children.get(parts.surface)
            && let Some(cursor) = parts.iter().find(|entity| cursors.contains(*entity))
            && let Ok(cursor) = nodes.get_mut(cursor)
        {
            cursor
                .map_unchanged(|node| &mut node.display)
                .set_if_neq(Display::None);
        }
        let instruction = match draft.mode {
            Mode::Erase => "在要移除的内容上涂抹".to_owned(),
            Mode::Comments if draft.comments.saved.is_empty() => {
                "点击图片上的位置添加评论".to_owned()
            }
            Mode::Comments => format!("{} 条评论", draft.comments.saved.len()),
            _ => continue,
        };
        labels
            .get_mut(parts.instruction)
            .unwrap_or_else(|error| panic!("Missing image tool instruction: {error}"))
            .map_unchanged(|text| &mut text.0)
            .set_if_neq(instruction);
    }
}

fn stroke_point(surface: Entity, pointer: Vec2, surfaces: &Surfaces) -> Option<ImagePoint> {
    let point = image_coordinates(surface, pointer, surfaces)?;
    Some(ImagePoint {
        x: point.x.clamp(0.0, 1.0),
        y: point.y.clamp(0.0, 1.0),
    })
}

fn image_coordinates(surface: Entity, pointer: Vec2, surfaces: &Surfaces) -> Option<Vec2> {
    let (node, transform) = surfaces.get(surface).ok()?;
    if node.size().min_element() <= 0.0 {
        return None;
    }
    let local = transform
        .try_inverse()?
        .transform_point2(pointer / node.inverse_scale_factor());
    Some(local / node.size() + Vec2::splat(0.5))
}

type Surfaces<'w, 's> = Query<'w, 's, (&'static ComputedNode, &'static UiGlobalTransform)>;

fn image_point(surface: Entity, pointer: Vec2, surfaces: &Surfaces) -> Option<ImagePoint> {
    let uv = image_coordinates(surface, pointer, surfaces)?;
    if uv.cmpge(Vec2::ZERO).all() && uv.cmple(Vec2::ONE).all() {
        Some(ImagePoint { x: uv.x, y: uv.y })
    } else {
        None
    }
}

fn pick_position(
    event: On<PointerClick>,
    surfaces: Surfaces,
    parents: Query<&ChildOf>,
    editors: Query<&ImageEditor>,
    config: Res<AppConfig>,
    mut commands: Commands,
) {
    if event.button != PointerButton::Primary || !config.openai_api_enabled() {
        return;
    }
    let Some(point) = image_point(event.entity, event.pointer.position, &surfaces) else {
        return;
    };
    if let Some(entity) = parents
        .iter_ancestors(event.entity)
        .find(|entity| editors.contains(*entity))
        && editors.get(entity).is_ok_and(|editor| {
            editor.tools_eligible
                && (editor.drawing.comment_mode()
                    || editor.drawing.text_tool()
                    || editor.drawing.menu != Menu::None)
        })
    {
        commands.queue(move |world: &mut World| {
            if let Some(mut editor) = world.get_mut::<ImageEditor>(entity) {
                if editor.drawing.menu != Menu::None {
                    editor.drawing.menu = Menu::None;
                } else {
                    comments::pick(world, entity, point);
                }
            }
        });
    }
}

fn press(
    event: On<PointerPress>,
    surfaces: Surfaces,
    parents: Query<&ChildOf>,
    mut editors: Query<&mut ImageEditor>,
    config: Res<AppConfig>,
) {
    if event.button != PointerButton::Primary || !config.openai_api_enabled() {
        return;
    }
    let Some(point) = image_point(event.entity, event.pointer.position, &surfaces) else {
        return;
    };
    if let Some(mut editor) = drawing_editor(event.entity, &parents, &mut editors) {
        editor.drawing.begin_stroke(point, event.pointer.id);
    }
}

fn drag(
    event: On<PointerDrag>,
    surfaces: Surfaces,
    parents: Query<&ChildOf>,
    mut editors: Query<&mut ImageEditor>,
    config: Res<AppConfig>,
) {
    let Some(point) = stroke_point(event.entity, event.pointer.position, &surfaces) else {
        return;
    };
    if event.button != PointerButton::Primary || !config.openai_api_enabled() {
        return;
    }
    if let Some(mut editor) = drawing_editor(event.entity, &parents, &mut editors)
        && editor.drawing.active == Some(event.pointer.id)
    {
        let draft = &mut editor.drawing;
        if draft.markup_mode() {
            draft.markup.drag(point);
        } else if draft.erase.iter().map(Vec::len).sum::<usize>() < MAX_DRAFT_POINTS
            && let Some(stroke) = draft.erase.last_mut()
            && stroke.last() != Some(&point)
        {
            stroke.push(point);
        }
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
        editor.drawing.markup.finish();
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
        && editor.drawing.menu == Menu::None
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
            Mode::Markup => false,
            Mode::Erase => editor.drawing.erase.is_empty(),
            Mode::Comments => {
                editor.drawing.comments.saved.is_empty() && !editor.drawing.comments.editing()
            }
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
            Mode::Markup => {
                let (strokes, colors) = editor.drawing.markup.paths(true);
                paint_markup(size.x, size.y, &strokes, &colors)
            }
            Mode::Erase => paint_erase_preview(
                size.x,
                size.y,
                &editor.drawing.erase,
                &editor.drawing.erase_widths,
            ),
            Mode::Comments => paint_comments(size.x, size.y, &editor.drawing.comments.preview()),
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

fn move_cursor(
    event: On<PointerMove>,
    parents: Query<&ChildOf>,
    editors: Query<&ImageEditor>,
    surfaces: Surfaces,
    children: Query<&Children>,
    mut cursors: Query<&mut Node, With<BrushCursor>>,
) {
    let Some(editor) = parents
        .iter_ancestors(event.entity)
        .find_map(|entity| editors.get(entity).ok())
    else {
        return;
    };
    if editor.drawing.mode != Mode::Erase {
        return;
    }
    let Ok(children) = children.get(event.entity) else {
        return;
    };
    let Some(entity) = children.iter().find(|child| cursors.contains(*child)) else {
        return;
    };
    let Ok(mut cursor) = cursors.get_mut(entity) else {
        return;
    };
    let Some(point) = image_point(event.entity, event.pointer.position, &surfaces) else {
        cursor.display = Display::None;
        return;
    };
    let surface = surfaces
        .get(event.entity)
        .unwrap_or_else(|error| panic!("Missing brush surface: {error}"))
        .0;
    let diameter = (surface.size().min_element()
        * surface.inverse_scale_factor()
        * editor.drawing.erase_width)
        .max(2.0);
    let next = Node {
        display: Display::Flex,
        left: percent(point.x * 100.0),
        top: percent(point.y * 100.0),
        width: px(diameter),
        height: px(diameter),
        margin: UiRect {
            left: px(-diameter * 0.5),
            top: px(-diameter * 0.5),
            ..default()
        },
        ..cursor.clone()
    };
    cursor.set_if_neq(next);
}

fn hide_cursor(
    event: On<PointerOut>,
    children: Query<&Children>,
    mut nodes: Query<&mut Node, With<BrushCursor>>,
) {
    if let Ok(children) = children.get(event.entity)
        && let Some(entity) = children.iter().find(|child| nodes.contains(*child))
        && let Ok(mut cursor) = nodes.get_mut(entity)
    {
        cursor.display = Display::None;
    }
}

use super::{EditorParts, ImageEditor};
use agentelier_bridge_connection::{ImageEditOperation, ImagePoint, ImageStroke, paint_markup};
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
use bevy_widgetry::text::WidgetryText;

const PREVIEW_EDGE: f32 = 512.0;
const MAX_DRAFT_STROKES: usize = 128;
const MAX_DRAFT_POINTS: usize = 8192;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Text,
    Markup,
}

#[derive(Default)]
pub(super) struct DrawingDraft {
    mode: Mode,
    markup: Vec<ImageStroke>,
    active: Option<PointerId>,
    replace_next: bool,
}

impl DrawingDraft {
    pub(super) fn operation(&self) -> Result<ImageEditOperation, String> {
        match self.mode {
            Mode::Text => Ok(ImageEditOperation::Text),
            Mode::Markup if self.markup.is_empty() => Err("请先在图片上画出要修改的位置。".into()),
            Mode::Markup => Ok(ImageEditOperation::Markup {
                strokes: self.markup.clone(),
            }),
        }
    }

    pub(super) fn clear_sent(&mut self, operation: &ImageEditOperation) {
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
            @button("撤销上一笔", Control::Undo)--
            @button("重画上一笔", Control::Replace)
        ]
    }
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
) {
    let Some(mut editor) = parents
        .iter_ancestors(event.entity)
        .find(|entity| editors.contains(*entity))
        .and_then(|entity| editors.get_mut(entity).ok())
    else {
        return;
    };
    if !editor.tools_eligible || !config.openai_api_enabled() || editor.pending.is_some() {
        return;
    }
    let control = controls
        .get(event.entity)
        .unwrap_or_else(|error| panic!("Missing image tool: {error}"));
    match control {
        Control::Mode(mode) => {
            editor.drawing.mode = *mode;
            editor.drawing.active = None;
            editor.drawing.replace_next = false;
        }
        Control::Undo => {
            editor.drawing.markup.pop();
            editor.drawing.active = None;
        }
        Control::Replace => {
            editor.drawing.active = None;
            editor.drawing.replace_next = !editor.drawing.markup.is_empty();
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
) {
    let Some(point) = image_point(event.entity, event.pointer.position, &surfaces) else {
        return;
    };
    if event.button != PointerButton::Primary || !config.openai_api_enabled() {
        return;
    }
    if let Some(mut editor) = drawing_editor(event.entity, &parents, &mut editors) {
        editor.drawing.active = None;
        if std::mem::take(&mut editor.drawing.replace_next) {
            editor.drawing.markup.pop();
        }
        if editor.drawing.markup.len() < MAX_DRAFT_STROKES
            && editor.drawing.markup.iter().map(Vec::len).sum::<usize>() < MAX_DRAFT_POINTS
        {
            editor.drawing.markup.push(vec![point]);
            editor.drawing.active = Some(event.pointer.id);
        }
    }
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
        && editor.drawing.markup.iter().map(Vec::len).sum::<usize>() < MAX_DRAFT_POINTS
        && let Some(stroke) = editor.drawing.markup.last_mut()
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
    (editor.tools_eligible && editor.pending.is_none() && editor.drawing.mode == Mode::Markup)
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
        if editor.drawing.mode == Mode::Text || editor.drawing.markup.is_empty() {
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
        let pixels = paint_markup(size.x, size.y, &editor.drawing.markup);
        overlay.image = images.add(Image::from_dynamic(
            pixels.into(),
            true,
            RenderAssetUsages::RENDER_WORLD,
        ));
        node.display = Display::Flex;
    }
}

use crate::link::text_point;
use crate::math::FormulaInk;
use bevy::{
    clipboard::Clipboard,
    ecs::system::SystemParam,
    input::{ButtonState, keyboard::KeyboardInput},
    input_focus::{FocusCause, FocusedInput, InputFocus, tab_navigation::TabIndex},
    picking::{
        events::{Pointer, PointerCancel, PointerDrag, PointerDragEnd, PointerPress},
        pointer::{PointerButton, PointerId},
    },
    prelude::*,
    text::{
        ComputedTextBlock, LineBreak, TextBrush, TextCursorStyle, TextLayoutInfo, TextReadWriteMode,
    },
    ui::{UiGlobalTransform, UiSystems},
    window::RequestRedraw,
};
use parley::{
    Layout,
    editing::{Cursor, Selection},
};

#[derive(Clone, Copy)]
enum Position {
    Text(Cursor),
    Formula(usize),
}

struct SelectionLayout {
    buffer: Layout<TextBrush>,
    width: Option<f32>,
    justify: Justify,
}

impl SelectionLayout {
    fn width(node: &ComputedNode, layout: &TextLayout) -> Option<f32> {
        (layout.linebreak != LineBreak::NoWrap).then(|| node.content_box().width())
    }

    fn new(node: &ComputedNode, layout: &TextLayout, block: &ComputedTextBlock) -> Self {
        // UI measurement can rewrap the shared buffer without changing the rendered node.
        // Keep hit testing and selection geometry on the same final content width.
        let width = Self::width(node, layout);
        let mut buffer = block.buffer().clone();
        buffer.break_all_lines(width);
        buffer.align(layout.justify.into(), default());
        Self {
            buffer,
            width,
            justify: layout.justify,
        }
    }
}

struct Selected {
    entity: Entity,
    pointer: PointerId,
    layout: Option<SelectionLayout>,
    anchor: Position,
    end: Position,
    dragged: bool,
}

#[derive(Resource, Default)]
pub(super) struct TextSelection(Option<Selected>);

impl TextSelection {
    pub(super) fn dragged(&self, entity: Entity, pointer: PointerId) -> bool {
        self.0.as_ref().is_some_and(|selected| {
            selected.entity == entity && selected.pointer == pointer && selected.dragged
        })
    }
}

impl Selected {
    fn value<'a>(
        &self,
        text: &Text,
        block: &ComputedTextBlock,
        formula: Option<&FormulaInk>,
        span: impl Fn(Entity) -> Option<&'a str>,
    ) -> Option<String> {
        if let Some(formula) = formula
            && let (Position::Formula(begin), Position::Formula(end)) = (self.anchor, self.end)
        {
            return (begin != end).then(|| {
                formula.glyphs[begin.min(end)..begin.max(end)]
                    .iter()
                    .map(|glyph| glyph.character)
                    .collect()
            });
        }
        let range = self.text_selection()?.text_range();
        if range.is_empty() {
            return None;
        }
        let mut contents = text.0.clone();
        for section in block.entities().iter().skip(1) {
            if let Some(value) = span(section.entity) {
                contents.push_str(value);
            }
        }
        contents.get(range).map(str::to_owned)
    }

    fn text_selection(&self) -> Option<Selection> {
        match (self.anchor, self.end) {
            (Position::Text(anchor), Position::Text(end)) => Some(Selection::new(anchor, end)),
            _ => None,
        }
    }

    fn geometry(&self, formula: Option<&FormulaInk>, size: Vec2) -> Vec<Rect> {
        if let Some(formula) = formula
            && let (Position::Formula(begin), Position::Formula(end)) = (self.anchor, self.end)
        {
            return formula.glyphs[begin.min(end)..begin.max(end)]
                .iter()
                .map(|glyph| Rect {
                    min: glyph.bounds.min * size,
                    max: glyph.bounds.max * size,
                })
                .collect();
        }
        self.text_selection()
            .zip(self.layout.as_ref())
            .into_iter()
            .flat_map(|(selection, layout)| selection.geometry(&layout.buffer))
            .map(|(bounds, _)| {
                Rect::new(
                    bounds.x0 as f32,
                    bounds.y0 as f32,
                    bounds.x1 as f32,
                    bounds.y1 as f32,
                )
            })
            .collect()
    }
}

pub(super) fn install(app: &mut App) {
    app.init_resource::<TextSelection>()
        .add_systems(PostUpdate, paint.after(UiSystems::PostLayout));
}

pub fn selectable() -> impl Scene {
    let cursor = TextCursorStyle {
        selection_color: Color::srgba_u8(224, 151, 87, 118),
        unfocused_selection_color: Color::srgba_u8(172, 142, 197, 105),
        ..default()
    };
    bsn! {
        TextReadWriteMode::ReadOnly
        TabIndex(-1)
        template(move |_| Ok(cursor))
        on(press)
        on(drag)
        on(drag_end)
        on(cancel)
        on(copy)
    }
}

#[derive(SystemParam)]
struct Layouts<'w, 's> {
    text: Query<
        'w,
        's,
        (
            &'static ComputedNode,
            &'static UiGlobalTransform,
            &'static ComputedTextBlock,
            &'static TextLayout,
            Option<&'static FormulaInk>,
        ),
    >,
    windows: Query<'w, 's, &'static Window>,
}

impl Layouts<'_, '_> {
    fn cursor(
        &self,
        entity: Entity,
        pointer: &Pointer,
        snapshot: &mut Option<SelectionLayout>,
    ) -> Option<Position> {
        let (node, transform, text, layout, formula) = self.text.get(entity).ok()?;
        let position = text_point(pointer, node, transform, &self.windows)?;
        if let Some(formula) = formula {
            let size = node.content_box().size();
            if size.min_element() <= 0.0 {
                return None;
            }
            let point = position / size;
            let distance = |bounds: Rect| {
                (point.clamp(bounds.min, bounds.max) * size).distance_squared(point * size)
            };
            let (index, glyph) = formula
                .glyphs
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| distance(a.bounds).total_cmp(&distance(b.bounds)))?;
            return Some(Position::Formula(
                index + usize::from(point.x > glyph.bounds.center().x),
            ));
        }
        let snapshot = snapshot.get_or_insert_with(|| {
            let snapshot = SelectionLayout::new(node, layout, text);
            tracing::debug!(?entity, measured_width = text.buffer().layout_max_advance(),
                width = ?snapshot.width, measured_lines = text.buffer().len(), lines = snapshot.buffer.len(),
                "确定拖选文本布局");
            snapshot
        });
        Some(Position::Text(Cursor::from_point(
            &snapshot.buffer,
            position.x,
            position.y,
        )))
    }
}

fn press(
    mut event: On<PointerPress>,
    layouts: Layouts,
    mut selection: ResMut<TextSelection>,
    mut focus: ResMut<InputFocus>,
) {
    if event.button != PointerButton::Primary {
        return;
    }
    let mut layout = None;
    let cursor = layouts.cursor(event.entity, &event.pointer, &mut layout);
    tracing::debug!(entity = ?event.entity, pointer = ?event.pointer.id, anchor = cursor.is_some(),
        previous_focus = ?focus.get(), "文字收到按下事件");
    if let Some(cursor) = cursor {
        selection.0 = Some(Selected {
            entity: event.entity,
            pointer: event.pointer.id,
            layout,
            anchor: cursor,
            end: cursor,
            dragged: false,
        });
        focus.set(event.entity, FocusCause::Pressed);
        event.propagate(false);
    }
}

fn drag(event: On<PointerDrag>, layouts: Layouts, mut selection: ResMut<TextSelection>) {
    if event.button == PointerButton::Primary
        && let Some(selected) = &mut selection.0
        && selected.entity == event.entity
        && selected.pointer == event.pointer.id
        && let Some(cursor) = layouts.cursor(event.entity, &event.pointer, &mut selected.layout)
    {
        selected.end = cursor;
        if !selected.dragged {
            tracing::debug!(entity = ?selected.entity, pointer = ?selected.pointer, "文字拖选开始");
        }
        selected.dragged = true;
    }
}

fn drag_end(
    event: On<PointerDragEnd>,
    selection: Res<TextSelection>,
    focus: Res<InputFocus>,
    roots: Query<(&Text, &ComputedTextBlock, Option<&FormulaInk>)>,
    spans: Query<&TextSpan>,
) {
    if event.button != PointerButton::Primary || !tracing::enabled!(tracing::Level::DEBUG) {
        return;
    }
    let selected = selection
        .0
        .as_ref()
        .filter(|selected| selected.entity == event.entity && selected.pointer == event.pointer.id);
    let chars = selected
        .and_then(|selected| {
            let (text, block, formula) = roots.get(selected.entity).ok()?;
            selected.value(text, block, formula, |id| {
                spans.get(id).ok().map(|span| span.0.as_str())
            })
        })
        .map_or(0, |value| value.chars().count());
    tracing::debug!(entity = ?event.entity, pointer = ?event.pointer.id, focus = ?focus.get(),
        dragged = selected.is_some_and(|selected| selected.dragged), chars,
        valid = chars > 0 && focus.get() == Some(event.entity), "文字拖选结束");
}

fn cancel(event: On<PointerCancel>, mut selection: ResMut<TextSelection>) {
    if selection.0.as_ref().is_some_and(|selected| {
        selected.entity == event.entity && selected.pointer == event.pointer.id
    }) {
        tracing::debug!(entity = ?event.entity, pointer = ?event.pointer.id, "指针取消，清除文字选区");
        selection.0 = None;
    }
}

fn copy(
    mut event: On<FocusedInput<KeyboardInput>>,
    buttons: Res<ButtonInput<KeyCode>>,
    selection: Res<TextSelection>,
    roots: Query<(&Text, &ComputedTextBlock, Option<&FormulaInk>)>,
    spans: Query<&TextSpan>,
    mut clipboard: ResMut<Clipboard>,
) {
    if event.input.key_code != KeyCode::KeyC
        || event.input.state != ButtonState::Pressed
        || event.input.repeat
        || !buttons.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight])
        || buttons.any_pressed([
            KeyCode::AltLeft,
            KeyCode::AltRight,
            KeyCode::SuperLeft,
            KeyCode::SuperRight,
        ])
    {
        return;
    }
    if let Some(selected) = selection
        .0
        .as_ref()
        .filter(|selected| selected.entity == event.focused_entity)
        && let Ok((text, block, formula)) = roots.get(selected.entity)
        && let Some(value) = selected.value(text, block, formula, |entity| {
            spans.get(entity).ok().map(|span| span.0.as_str())
        })
    {
        clipboard
            .set_text(&value)
            .unwrap_or_else(|error| panic!("Could not copy selected reply text: {error}"));
        event.propagate(false);
    }
}

fn paint(
    mut selection: ResMut<TextSelection>,
    focus: Res<InputFocus>,
    mut layout: Query<(
        &ComputedNode,
        &ComputedTextBlock,
        &TextLayout,
        &mut TextLayoutInfo,
        Option<&FormulaInk>,
    )>,
    mut previous: Local<Option<Entity>>,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    if let Some(selected) = &selection.0
        && (focus.get() != Some(selected.entity) || !layout.contains(selected.entity))
    {
        tracing::debug!(entity = ?selected.entity, pointer = ?selected.pointer, focus = ?focus.get(),
            layout_present = layout.contains(selected.entity), dragged = selected.dragged, "文字失焦或布局移除，清除选区");
        selection.0 = None;
    }
    let entity = selection.0.as_ref().map(|selected| selected.entity);
    if let Some(old) = *previous
        && Some(old) != entity
        && let Ok((_, _, _, mut info, _)) = layout.get_mut(old)
        && !info.selection_rects.is_empty()
    {
        info.selection_rects.clear();
        redraw.write(RequestRedraw);
    }
    *previous = entity;
    if let Some(selected) = &mut selection.0
        && let Ok((node, block, layout, info, formula)) = layout.get_mut(selected.entity)
    {
        if let Some(snapshot) = &mut selected.layout
            && (snapshot.width != SelectionLayout::width(node, layout)
                || snapshot.justify != layout.justify
                || snapshot.buffer.scale() != block.buffer().scale())
        {
            *snapshot = SelectionLayout::new(node, layout, block);
        }
        let rects = selected.geometry(formula, node.content_box().size());
        if info
            .map_unchanged(|info| &mut info.selection_rects)
            .set_if_neq(rects)
        {
            redraw.write(RequestRedraw);
        }
    }
}

#[cfg(feature = "brp")]
pub fn selected_text(world: &World) -> Option<String> {
    let selection = world.resource::<TextSelection>().0.as_ref()?;
    if world.resource::<InputFocus>().get() != Some(selection.entity) {
        return None;
    }
    let text = world.get::<Text>(selection.entity)?;
    let block = world.get::<ComputedTextBlock>(selection.entity)?;
    let formula = world.get::<FormulaInk>(selection.entity);
    selection.value(text, block, formula, |entity| {
        world.get::<TextSpan>(entity).map(|span| span.0.as_str())
    })
}

use crate::link::text_point;
use bevy::{
    clipboard::Clipboard,
    ecs::system::SystemParam,
    input::{ButtonState, keyboard::KeyboardInput},
    input_focus::{FocusCause, FocusedInput, InputFocus, tab_navigation::TabIndex},
    picking::{
        events::{Pointer, PointerCancel, PointerDrag, PointerPress},
        pointer::{PointerButton, PointerId},
    },
    prelude::*,
    text::{ComputedTextBlock, TextCursorStyle, TextLayoutInfo, TextReadWriteMode},
    ui::{UiGlobalTransform, UiSystems},
    window::RequestRedraw,
};
use parley::editing::{Cursor, Selection};

struct Selected {
    entity: Entity,
    pointer: PointerId,
    anchor: Cursor,
    end: Cursor,
    dragged: bool,
}

#[derive(Resource, Default)]
pub(super) struct ReplySelection(Option<Selected>);

impl ReplySelection {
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
        span: impl Fn(Entity) -> Option<&'a str>,
    ) -> Option<String> {
        let range = self.selection().text_range();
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

    fn selection(&self) -> Selection {
        Selection::new(self.anchor, self.end)
    }
}

pub fn install(app: &mut App) {
    app.init_resource::<ReplySelection>()
        .add_systems(PostUpdate, paint.after(UiSystems::PostLayout));
}

pub(super) fn selectable() -> impl Scene {
    bsn! {
        TextReadWriteMode::ReadOnly
        TabIndex(-1)
        template(|_| Ok(TextCursorStyle::default()))
        on(press)
        on(drag)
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
        ),
    >,
    windows: Query<'w, 's, &'static Window>,
}

impl Layouts<'_, '_> {
    fn cursor(&self, entity: Entity, pointer: &Pointer) -> Option<Cursor> {
        let (node, transform, text) = self.text.get(entity).ok()?;
        let position = text_point(pointer, node, transform, &self.windows)?;
        Some(Cursor::from_point(text.buffer(), position.x, position.y))
    }
}

fn press(
    mut event: On<PointerPress>,
    layouts: Layouts,
    mut selection: ResMut<ReplySelection>,
    mut focus: ResMut<InputFocus>,
) {
    if event.button == PointerButton::Primary
        && let Some(cursor) = layouts.cursor(event.entity, &event.pointer)
    {
        selection.0 = Some(Selected {
            entity: event.entity,
            pointer: event.pointer.id,
            anchor: cursor,
            end: cursor,
            dragged: false,
        });
        focus.set(event.entity, FocusCause::Pressed);
        event.propagate(false);
    }
}

fn drag(event: On<PointerDrag>, layouts: Layouts, mut selection: ResMut<ReplySelection>) {
    if event.button == PointerButton::Primary
        && let Some(selected) = &mut selection.0
        && selected.entity == event.entity
        && selected.pointer == event.pointer.id
        && let Some(cursor) = layouts.cursor(event.entity, &event.pointer)
    {
        selected.end = cursor;
        selected.dragged = true;
    }
}

fn cancel(event: On<PointerCancel>, mut selection: ResMut<ReplySelection>) {
    if selection.0.as_ref().is_some_and(|selected| {
        selected.entity == event.entity && selected.pointer == event.pointer.id
    }) {
        selection.0 = None;
    }
}

fn copy(
    mut event: On<FocusedInput<KeyboardInput>>,
    buttons: Res<ButtonInput<KeyCode>>,
    selection: Res<ReplySelection>,
    roots: Query<(&Text, &ComputedTextBlock)>,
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
        && let Ok((text, block)) = roots.get(selected.entity)
        && let Some(value) = selected.value(text, block, |entity| {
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
    mut selection: ResMut<ReplySelection>,
    focus: Res<InputFocus>,
    mut layout: Query<(&ComputedTextBlock, &mut TextLayoutInfo)>,
    mut previous: Local<Option<Entity>>,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    if selection.0.as_ref().is_some_and(|selected| {
        focus.get() != Some(selected.entity) || !layout.contains(selected.entity)
    }) {
        selection.0 = None;
    }
    let entity = selection.0.as_ref().map(|selected| selected.entity);
    if let Some(old) = *previous
        && Some(old) != entity
        && let Ok((_, mut info)) = layout.get_mut(old)
        && !info.selection_rects.is_empty()
    {
        info.selection_rects.clear();
        redraw.write(RequestRedraw);
    }
    *previous = entity;
    if let Some(selected) = &selection.0
        && let Ok((block, info)) = layout.get_mut(selected.entity)
    {
        let rects = selected
            .selection()
            .geometry(block.buffer())
            .into_iter()
            .map(|(bounds, _)| {
                Rect::new(
                    bounds.x0 as f32,
                    bounds.y0 as f32,
                    bounds.x1 as f32,
                    bounds.y1 as f32,
                )
            })
            .collect();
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
    let selection = world.resource::<ReplySelection>().0.as_ref()?;
    if world.resource::<InputFocus>().get() != Some(selection.entity) {
        return None;
    }
    let text = world.get::<Text>(selection.entity)?;
    let block = world.get::<ComputedTextBlock>(selection.entity)?;
    selection.value(text, block, |entity| {
        world.get::<TextSpan>(entity).map(|span| span.0.as_str())
    })
}

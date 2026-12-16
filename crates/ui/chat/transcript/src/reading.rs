use agentelier_ui_chat_session::{ReadingPosition, ReadingView};
use bevy::{prelude::*, ui::ScrollPosition, ui_widgets::Scrollbar, window::RequestRedraw};
use bevy_widgetry::scroll_area::WidgetryScrollAreaViewport;

#[derive(Component)]
pub(super) struct ScrollRoot;

#[derive(Resource, Default)]
pub(super) struct Reading {
    pub(super) target: ReadingPosition,
    pub(super) expand: Option<agentelier_bridge_connection::TurnId>,
    pub(super) window: crate::row_window::RowWindow,
    applied: Option<f32>,
}

impl Reading {
    pub(super) fn restore(&mut self, target: ReadingPosition) {
        self.target = target;
        self.expand = match target {
            ReadingPosition::WorkLog(turn) => Some(turn),
            _ => None,
        };
        self.applied = None;
        self.window.dirty = true;
    }

    fn observed(&self, offset: f32) -> ReadingPosition {
        if self.applied.is_some_and(|previous| offset != previous) {
            return self.window.capture(offset);
        }
        self.target
    }
}

fn limit(node: &ComputedNode) -> f32 {
    ((node.content_size().y - node.size().y) * node.inverse_scale_factor()).max(0.0)
}

fn viewport(world: &mut World) -> Option<Entity> {
    world
        .query_filtered::<&Children, With<ScrollRoot>>()
        .single(world)
        .ok()?
        .iter()
        .find(|child| world.get::<WidgetryScrollAreaViewport>(*child).is_some())
}

pub(super) fn capture(world: &mut World) -> ReadingPosition {
    let view = viewport(world);
    let reading = world.resource::<Reading>();
    view.map_or(reading.target, |entity| {
        let pos = world
            .get::<ScrollPosition>(entity)
            .unwrap_or_else(|| panic!("Transcript viewport {entity} missing scroll position"));
        reading.observed(pos.y)
    })
}

pub(super) fn install(app: &mut App) {
    app.init_resource::<Reading>()
        .insert_resource(ReadingView {
            capture,
            restore: |world, target| world.resource_mut::<Reading>().restore(target),
        })
        .add_systems(
            PostUpdate,
            restore_after_layout.after(bevy::ui::UiSystems::Layout),
        );
    #[cfg(feature = "brp")]
    install_brp(app);
}

fn restore_after_layout(
    roots: Query<&Children, With<ScrollRoot>>,
    mut viewports: Query<(&ComputedNode, &mut ScrollPosition), With<WidgetryScrollAreaViewport>>,
    mut scrollbars: Query<&mut Visibility, With<Scrollbar>>,
    transcripts: Query<(&crate::transcript::Transcript, Option<&Children>)>,
    rows: Query<(&ComputedNode, &Node), With<crate::projection::EntryKey>>,
    mut reading: ResMut<Reading>,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    let Ok(children) = roots.single() else { return };
    let Some(entity) = children.iter().find(|child| viewports.contains(*child)) else {
        return;
    };
    let (node, position) = viewports
        .get_mut(entity)
        .unwrap_or_else(|reason| panic!("Missing transcript viewport: {reason}"));
    let maximum = limit(node);
    let target = reading.observed(position.y);
    let Ok((transcript, mounted)) = transcripts.single() else {
        return;
    };
    if let Some(children) = mounted {
        reading.window.measure(
            node.size().y * node.inverse_scale_factor(),
            children.iter().map(|entity| {
                let (computed, style) = rows
                    .get(entity)
                    .unwrap_or_else(|error| panic!("Missing mounted row {entity}: {error}"));
                let margin = match style.margin.top {
                    Val::Px(px) => px,
                    _ => 0.,
                };
                // Virtual padding replaces flex rows before pixel snapping. Rounded heights depend
                // on the row origin and would feed a different pixel back into the next layout.
                computed.unrounded_size().y * computed.inverse_scale_factor() + margin
            }),
        );
    }
    let offset = reading.window.offset(target, maximum);
    // Resolve the initial jump only once. Growing text, tools and final reflow must not
    // turn the current bottom pixel back into a moving destination.
    let target = if transcript.reply_pending && matches!(target, ReadingPosition::Bottom) {
        reading.window.capture(offset)
    } else {
        target
    };
    reading.target = target;
    reading.applied = Some(offset);
    let mut changed = position
        .map_unchanged(|position| &mut position.y)
        .set_if_neq(offset);
    // Hide the track without releasing its reserved space during text reflow.
    let visibility = if maximum > 0.0 {
        Visibility::Inherited
    } else {
        Visibility::Hidden
    };
    for child in children.iter() {
        if let Ok(mut scrollbar) = scrollbars.get_mut(child) {
            changed |= scrollbar.set_if_neq(visibility);
        }
    }
    if reading.window.refresh(target) || changed {
        redraw.write(RequestRedraw);
    }
}

#[cfg(feature = "brp")]
fn install_brp(app: &mut App) {
    use agentelier_ui_runtime::brp::{BrpError, Request, register_method};
    use schemars::JsonSchema;
    use serde::Serialize;

    #[derive(Serialize, JsonSchema)]
    struct Position {
        offset: f32,
        maximum: f32,
        following: bool,
    }

    fn state(In(params): Request, world: &mut World) -> Result<Option<Position>, BrpError> {
        params?;
        Ok(viewport(world).map(|entity| {
            let node = world
                .get::<ComputedNode>(entity)
                .unwrap_or_else(|| panic!("Transcript viewport {entity} missing layout"));
            let offset = world
                .get::<ScrollPosition>(entity)
                .unwrap_or_else(|| panic!("Transcript viewport {entity} missing scroll position"))
                .y;
            Position {
                offset: node.scroll_position.y * node.inverse_scale_factor(),
                maximum: limit(node),
                following: matches!(
                    world.resource::<Reading>().observed(offset),
                    ReadingPosition::Bottom
                ),
            }
        }))
    }

    agentelier_ui_runtime::brp::track_named_entities(
        app,
        "chat",
        &[("ChatTranscriptScroll", "transcript.scroll")],
    );
    register_method(
        app,
        "chat_reading_position",
        "Read the visible transcript offset, scroll limit and whether the transcript follows new replies.",
        state,
    );
}

use agentelier_ui_theme as theme;
use bevy::{
    picking::{
        cursor::EntityCursor,
        events::{
            PointerCancel, PointerClick, PointerDrag, PointerDragEnd, PointerOut, PointerOver,
        },
        pointer::PointerButton,
    },
    prelude::*,
    ui_widgets::Activate,
    window::SystemCursorIcon,
};

const GOLD: Color = Color::srgb_u8(255, 211, 147);
const PULL_DISTANCE: f32 = 12.;
const MAX_STRETCH: f32 = 32.;
const HOVER_DROP: f32 = 4.;
const CLICK_SLOP: f32 = 4.;

#[derive(Component, FromTemplate)]
pub struct PullCord {
    strand: Entity,
    length: f32,
    dragging: bool,
}

pub(super) fn scene(expanded: bool, hint: &'static str) -> impl Scene {
    let length: f32 = if expanded { 23. } else { 13. };
    let jewel = if expanded {
        theme::PRIMARY
    } else {
        Color::srgb_u8(189, 171, 255)
    };
    bsn! {
        Name("QuestionPullCord")
        PullCord { strand: #Strand, length, dragging: false }
        template(move |_| Ok(AccessibleLabel::new(hint)))
        template(|_| Ok(EntityCursor::System(SystemCursorIcon::Pointer)))
        Node {
            position_type: PositionType::Absolute, top: px(-11), right: px(-9),
            width: px(46), height: px(48), flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
        }
        on(hover) on(leave) on(drag) on(release) on(click) on(cancel)
        Children [
            Pickable::IGNORE Node { width: px(10), height: px(4), border_radius: BorderRadius::MAX, flex_shrink: 0. }
            BackgroundColor(GOLD)--
            #Strand Pickable::IGNORE Node { width: px(2), height: px(length), flex_shrink: 0. }
            BackgroundColor(GOLD)--
            Pickable::IGNORE Node { width: px(6), height: px(6), flex_shrink: 0.,
                margin: UiRect::top(px(-3)), border_radius: BorderRadius::MAX }
            BackgroundColor(theme::TEXT)--
            Pickable::IGNORE
            Node { width: px(18), height: px(18), flex_shrink: 0., margin: UiRect::top(px(1)),
                border_radius: BorderRadius::all(px(4)), border: UiRect::all(px(1.5)),
                align_items: AlignItems::Center, justify_content: JustifyContent::Center }
            UiTransform { rotation: Rot2::degrees(45.) }
            BorderColor::all(GOLD) BackgroundColor(jewel)
            Children [
                Pickable::IGNORE Node { width: px(11), height: px(11), overflow: Overflow::clip(), border_radius: BorderRadius::all(px(5)) }
                BackgroundColor(theme::TEXT)
                UiTransform { rotation: Rot2::degrees(-45.) }
                Children [
                    @facet(-4., -4., jewel)--
                    @facet(5.5, -4., jewel)--
                    @facet(-4., 5.5, jewel)--
                    @facet(5.5, 5.5, jewel)
                ]
            ]
        ]
    }
}

fn facet(x: f32, y: f32, jewel: Color) -> impl Scene {
    bsn! {
        Pickable::IGNORE Node { position_type: PositionType::Absolute, left: px(x), top: px(y),
            width: px(9.5), height: px(9.5), border_radius: BorderRadius::MAX }
        BackgroundColor(jewel)
    }
}

impl PullCord {
    fn stretch(&self, nodes: &mut Query<&mut Node>, delta: f32) {
        let mut strand = nodes
            .get_mut(self.strand)
            .unwrap_or_else(|error| panic!("Missing pull cord strand: {error}"));
        strand.height = px(self.length + delta.clamp(0., MAX_STRETCH));
    }
}

fn hover(event: On<PointerOver>, cords: Query<&PullCord>, mut nodes: Query<&mut Node>) {
    let cord = cords
        .get(event.entity)
        .unwrap_or_else(|e| panic!("Missing pull cord: {e}"));
    if !cord.dragging {
        cord.stretch(&mut nodes, HOVER_DROP);
    }
}

fn leave(event: On<PointerOut>, cords: Query<&PullCord>, mut nodes: Query<&mut Node>) {
    let cord = cords
        .get(event.entity)
        .unwrap_or_else(|e| panic!("Missing pull cord: {e}"));
    if !cord.dragging {
        cord.stretch(&mut nodes, 0.);
    }
}

fn drag(event: On<PointerDrag>, mut cords: Query<&mut PullCord>, mut nodes: Query<&mut Node>) {
    if event.button == PointerButton::Primary {
        let mut cord = cords
            .get_mut(event.entity)
            .unwrap_or_else(|e| panic!("Missing pull cord: {e}"));
        cord.dragging = true;
        cord.stretch(&mut nodes, event.distance.y);
    }
}

fn click(event: On<PointerClick>, cords: Query<&PullCord>, mut commands: Commands) {
    // Bevy can send a click before the drag ends on the same hit target.
    if event.button == PointerButton::Primary
        && !cords
            .get(event.entity)
            .unwrap_or_else(|e| panic!("Missing pull cord: {e}"))
            .dragging
    {
        commands.trigger(Activate {
            entity: event.entity,
        });
    }
}

fn release(
    event: On<PointerDragEnd>,
    mut cords: Query<&mut PullCord>,
    mut nodes: Query<&mut Node>,
    mut commands: Commands,
) {
    if event.button != PointerButton::Primary {
        return;
    }
    let mut cord = cords
        .get_mut(event.entity)
        .unwrap_or_else(|e| panic!("Missing pull cord: {e}"));
    cord.dragging = false;
    cord.stretch(&mut nodes, 0.);
    if event.distance.y >= PULL_DISTANCE || event.distance.length() <= CLICK_SLOP {
        commands.trigger(Activate {
            entity: event.entity,
        });
    }
}

fn cancel(event: On<PointerCancel>, mut cords: Query<&mut PullCord>, mut nodes: Query<&mut Node>) {
    let mut cord = cords
        .get_mut(event.entity)
        .unwrap_or_else(|e| panic!("Missing pull cord: {e}"));
    cord.dragging = false;
    cord.stretch(&mut nodes, 0.);
}

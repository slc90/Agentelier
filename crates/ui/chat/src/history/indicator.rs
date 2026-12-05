use agentelier_bridge_connection::{ProjectId, SessionId};
use agentelier_ui_chat_activity::{ChatActivity, Unread};
use agentelier_ui_chat_session::History;
use agentelier_ui_shell::sprite_animation::{AnimationNodes, animation_visible};
use bevy::{prelude::*, window::RequestRedraw};

#[derive(Clone, Copy, Component)]
enum UnreadMarker {
    Project(ProjectId),
    Session(SessionId),
}

#[derive(Clone, Copy, Component)]
struct ActivityBubble(SessionId);

#[derive(Clone, Copy, Component)]
struct ActivityDot {
    session: SessionId,
    index: usize,
}

const BLUE: Color = Color::srgb_u8(89, 167, 255);
const BUBBLE: Color = Color::srgb_u8(69, 95, 105);
const DOT_SPACING_SECONDS: f32 = 0.20;
const DOT_CYCLE_SECONDS: f32 = 3.0 * DOT_SPACING_SECONDS;

pub(super) fn session(id: SessionId) -> impl SceneList {
    bsn_list! {
        @unread_marker(UnreadMarker::Session(id))--
        @activity_bubble(id)
    }
}

pub(crate) fn project(id: ProjectId) -> impl Scene {
    unread_marker(UnreadMarker::Project(id))
}

fn unread_marker(marker: UnreadMarker) -> impl Scene {
    bsn! {
        template(move |_| Ok(marker)) Pickable::IGNORE
        template(|_| Ok(AccessibleLabel::new("有未读回复")))
        Node { display: Display::None, width: px(7), height: px(7), margin: UiRect::horizontal(px(4)),
            flex_shrink: 0.0, border_radius: BorderRadius::MAX }
        BackgroundColor(BLUE)
    }
}

fn activity_bubble(session: SessionId) -> impl Scene {
    bsn! {
        template(move |_| Ok(ActivityBubble(session))) Pickable::IGNORE
        template(|_| Ok(AccessibleLabel::new("正在回复")))
        Node { display: Display::None, width: px(22), height: px(12), flex_shrink: 0.0,
            column_gap: px(2), align_items: AlignItems::Center, justify_content: JustifyContent::Center,
            border_radius: BorderRadius::all(px(4)), margin: UiRect::new(px(0), px(0), px(0), px(2)) }
        BackgroundColor(BUBBLE)
        Children [
            Pickable::IGNORE
            Node { position_type: PositionType::Absolute, left: px(4), bottom: px(-1),
                width: px(4), height: px(4), border_radius: BorderRadius::all(px(1)) }
            UiTransform { rotation: Rot2::degrees(45.0) }
            BackgroundColor(BUBBLE)--
            @activity_dot(session, 0)--
            @activity_dot(session, 1)--
            @activity_dot(session, 2)
        ]
    }
}

fn activity_dot(session: SessionId, index: usize) -> impl Scene {
    bsn! {
        template(move |_| Ok(ActivityDot { session, index })) Pickable::IGNORE
        Node { width: px(3), height: px(3), border_radius: BorderRadius::MAX }
        BackgroundColor(Color::WHITE)
    }
}

pub(super) fn install(app: &mut App) {
    app.add_systems(
        PostUpdate,
        (sync, animate).chain().before(bevy::ui::UiSystems::Layout),
    );
    #[cfg(feature = "brp")]
    {
        use agentelier_ui_runtime::brp::BrpEntity;
        app.add_observer(
            |event: On<Insert<UnreadMarker>>,
             markers: Query<&UnreadMarker>,
             mut commands: Commands| {
                let key = match markers
                    .get(event.entity)
                    .unwrap_or_else(|reason| panic!("Missing unread marker: {reason}"))
                {
                    UnreadMarker::Project(id) => format!("project/{id}/unread"),
                    UnreadMarker::Session(id) => format!("session/{id}/unread"),
                };
                commands
                    .entity(event.entity)
                    .insert(BrpEntity::new("chat", key));
            },
        );
        app.add_observer(
            |event: On<Insert<ActivityBubble>>,
             bubbles: Query<&ActivityBubble>,
             mut commands: Commands| {
                let bubble = bubbles
                    .get(event.entity)
                    .unwrap_or_else(|reason| panic!("Missing activity bubble: {reason}"));
                commands.entity(event.entity).insert(BrpEntity::new(
                    "chat",
                    format!("session/{}/waiting", bubble.0),
                ));
            },
        );
        app.add_observer(
            |event: On<Insert<ActivityDot>>, dots: Query<&ActivityDot>, mut commands: Commands| {
                let dot = dots
                    .get(event.entity)
                    .unwrap_or_else(|reason| panic!("Missing activity dot: {reason}"));
                commands.entity(event.entity).insert(BrpEntity::new(
                    "chat",
                    format!("session/{}/waiting/dot/{}", dot.session, dot.index),
                ));
            },
        );
    }
}

fn sync(
    history: Res<History>,
    unread: Res<Unread>,
    requests: Res<ChatActivity>,
    mut markers: Query<(Ref<UnreadMarker>, &mut Node), Without<ActivityBubble>>,
    mut bubbles: Query<(&ActivityBubble, &mut Node)>,
) {
    for (marker, mut node) in &mut markers {
        if marker.is_added() || unread.is_changed() || history.is_changed() {
            let visible = match *marker {
                UnreadMarker::Project(id) => history.project_unread(id, &unread),
                UnreadMarker::Session(id) => unread.contains(id),
            };
            set_display(&mut node, visible);
        }
    }
    for (bubble, mut node) in &mut bubbles {
        set_display(&mut node, requests.is_active(bubble.0));
    }
}

fn set_display(node: &mut Mut<Node>, visible: bool) {
    node.reborrow()
        .map_unchanged(|node| &mut node.display)
        .set_if_neq(if visible {
            Display::Flex
        } else {
            Display::None
        });
}

fn animate(
    time: Res<Time>,
    requests: Res<ChatActivity>,
    mut dots: Query<(&ActivityDot, &ChildOf, &mut BackgroundColor)>,
    nodes: AnimationNodes,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    let mut animating = false;
    for (dot, parent, mut background) in &mut dots {
        if !requests.is_active(dot.session) || !animation_visible(parent.parent(), &nodes) {
            continue;
        }
        let offset = dot.index as f32 * DOT_SPACING_SECONDS;
        let degrees = (time.elapsed_secs_wrapped() - offset) / DOT_CYCLE_SECONDS * 360.0;
        let brightness = 0.58 + 0.38 * degrees.to_radians().cos();
        background.set_if_neq(BackgroundColor(Color::srgba(0.90, 0.97, 1.0, brightness)));
        animating = true;
    }
    if animating {
        redraw.write(RequestRedraw);
    }
}

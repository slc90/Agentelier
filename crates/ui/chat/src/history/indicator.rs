use super::{History, Unread};
use crate::replies::Requests;
use agentelier_bridge_connection::{ProjectId, SessionId};
use bevy::{prelude::*, window::RequestRedraw};

#[derive(Clone, Copy, Component)]
enum Indicator {
    Project(ProjectId),
    Unread(SessionId),
    Waiting(SessionId),
}

const BLUE: Color = Color::srgb_u8(89, 167, 255);
const SPIN_PERIOD: f32 = 1.1;

pub(super) fn session(id: SessionId) -> impl SceneList {
    bsn_list! {
        @dot(Indicator::Unread(id))--
        template(move |_| Ok(Indicator::Waiting(id)))
        template(|_| Ok(Pickable::IGNORE))
        template(|_| Ok(AccessibleLabel::new("正在回复")))
        Node { display: Display::None, width: px(11), height: px(11), flex_shrink: 0.0,
            border: UiRect::all(px(2)), border_radius: BorderRadius::MAX }
        template(|_| Ok(BorderColor {top: BLUE, ..BorderColor::all(Color::srgb_u8(100, 100, 100))}))
    }
}

pub(crate) fn project(id: ProjectId) -> impl Scene {
    dot(Indicator::Project(id))
}

fn dot(indicator: Indicator) -> impl Scene {
    bsn! {
        template(move |_| Ok(indicator)) template(|_| Ok(Pickable::IGNORE))
        template(|_| Ok(AccessibleLabel::new("有未读回复")))
        Node { display: Display::None, width: px(7), height: px(7), margin: UiRect::horizontal(px(4)),
            flex_shrink: 0.0, border_radius: BorderRadius::MAX }
        BackgroundColor(BLUE)
    }
}

pub(super) fn install(app: &mut App) {
    app.add_systems(Update, sync);
    #[cfg(feature = "brp")]
    app.add_observer(
        |event: On<Insert<Indicator>>, indicators: Query<&Indicator>, mut commands: Commands| {
            let key = match *indicators
                .get(event.entity)
                .unwrap_or_else(|reason| panic!("Missing chat sidebar indicator: {reason}"))
            {
                Indicator::Project(id) => format!("project/{id}/unread"),
                Indicator::Unread(id) => format!("session/{id}/unread"),
                Indicator::Waiting(id) => format!("session/{id}/waiting"),
            };
            commands
                .entity(event.entity)
                .insert(agentelier_ui_runtime::brp::BrpEntity::new("chat", key));
        },
    );
}

fn sync(
    history: Res<History>,
    unread: Res<Unread>,
    requests: Res<Requests>,
    time: Res<Time>,
    mut rows: Query<(
        Ref<Indicator>,
        &InheritedVisibility,
        &mut Node,
        &mut UiTransform,
    )>,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    let mut spinning = false;
    for (indicator, visibility, mut node, mut transform) in &mut rows {
        if !indicator.is_added()
            && !unread.is_changed()
            && !history.is_changed()
            && !matches!(*indicator, Indicator::Waiting(_))
        {
            continue;
        }
        let visible = match *indicator {
            Indicator::Project(id) => history.project_unread(id, &unread),
            Indicator::Unread(id) => unread.contains(id),
            Indicator::Waiting(id) => {
                let waiting = requests.contains(id);
                if waiting && visibility.get() {
                    spinning = true;
                    transform.rotation = Rot2::radians(
                        std::f32::consts::TAU * time.elapsed_secs_wrapped() / SPIN_PERIOD,
                    );
                }
                waiting
            }
        };
        node.reborrow()
            .map_unchanged(|node| &mut node.display)
            .set_if_neq(if visible {
                Display::Flex
            } else {
                Display::None
            });
    }
    if spinning {
        redraw.write(RequestRedraw);
    }
}

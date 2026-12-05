use agentelier_bridge_connection::ProjectId;
use agentelier_ui_chat_activity::Unread;
use agentelier_ui_chat_session::History;
use agentelier_ui_navigation_sidebar::unread_dot;
use bevy::prelude::*;

#[derive(Component)]
struct ProjectUnread(ProjectId);

pub(crate) fn scene(id: ProjectId) -> impl Scene {
    bsn! {
        @unread_dot()
        template(move |_| Ok(ProjectUnread(id)))
    }
}

pub(crate) fn install(app: &mut App) {
    app.add_systems(PostUpdate, sync.before(bevy::ui::UiSystems::Layout));
    #[cfg(feature = "brp")]
    app.add_observer(
        |event: On<Insert<ProjectUnread>>,
         projects: Query<&ProjectUnread>,
         mut commands: Commands| {
            let project = projects
                .get(event.entity)
                .unwrap_or_else(|reason| panic!("Missing project unread marker: {reason}"));
            commands
                .entity(event.entity)
                .insert(agentelier_ui_runtime::brp::BrpEntity::new(
                    "chat",
                    format!("project/{}/unread", project.0),
                ));
        },
    );
}

fn sync(
    history: Res<History>,
    unread: Res<Unread>,
    mut markers: Query<(Ref<ProjectUnread>, &mut Node)>,
) {
    for (marker, mut node) in &mut markers {
        if marker.is_added() || history.is_changed() || unread.is_changed() {
            let display = if history.project_unread(marker.0, &unread) {
                Display::Flex
            } else {
                Display::None
            };
            node.reborrow()
                .map_unchanged(|node| &mut node.display)
                .set_if_neq(display);
        }
    }
}

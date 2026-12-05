use agentelier_bridge_connection::SessionId;
use agentelier_ui_chat_session::{Chat, History, open};
use agentelier_ui_navigation_sidebar::{
    Group, GroupContent, SIDEBAR_LEVEL_INDENT, row_colors, section_button, sidebar_row,
};
use agentelier_ui_shell::flat_button::label;
use bevy::{prelude::*, ui_widgets::Activate};
use bevy_widgetry::{button::WidgetryButtonColorOverrides, scene::WidgetrySceneCommandsExt};

use crate::indicator;

#[derive(Component)]
struct Entry(SessionId);

pub(super) fn install(app: &mut App) {
    #[cfg(feature = "brp")]
    {
        app.add_observer(register_entry);
        agentelier_ui_runtime::brp::track_named_entities(
            app,
            "chat",
            &[
                ("RecentChats", "recent.toggle"),
                ("RecentChatList", "recent.list"),
            ],
        );
    }
    indicator::install(app);
    app.add_systems(
        Update,
        (
            populate.after(agentelier_ui_navigation_sidebar::PopulateGroups),
            highlight,
        )
            .chain(),
    );
}

pub fn recent() -> impl SceneList {
    bsn_list! {
        Name("RecentChats") @section_button(Group::Recent, "最近")--
        Name("RecentChatList") template(|_| Ok(GroupContent(Group::Recent)))
        Node { width: percent(100), flex_direction: FlexDirection::Column, row_gap: px(3),
            flex_shrink: 0.0, padding: UiRect::left(px(2.0 * SIDEBAR_LEVEL_INDENT)) }
    }
}

fn populate(
    history: Res<History>,
    roots: Query<(Entity, Ref<GroupContent>)>,
    mut commands: Commands,
) {
    for (root, group) in &roots {
        if !history.is_changed() && !group.is_added() {
            continue;
        }
        let project_id = match group.0 {
            Group::Projects => continue,
            Group::Recent => None,
            Group::Project(id) => Some(id),
        };
        commands.entity(root).despawn_children();
        for entry in history.visible_in(project_id) {
            let id = entry.id;
            let indicators = indicator::session(id);
            commands
                .spawn_scene_with_error_handler(bsn! {
                    @sidebar_row(bsn_list! {
                        @label(&entry.title)
                        Node { min_width: px(0), flex_grow: 1.0, overflow: Overflow::clip() }--
                        {indicators}
                    })
                    template(move |_| Ok(Entry(id)))
                    on(open_clicked)
                    Children [
                        @agentelier_ui_navigation_sidebar::menu_button(agentelier_ui_navigation_sidebar::Target::Session(id), &entry.title)
                        template(|_| Ok(Visibility::Hidden))
                    ]
                })
                .insert(ChildOf(root));
        }
    }
}

#[cfg(feature = "brp")]
fn register_entry(event: On<Insert<Entry>>, entries: Query<&Entry>, mut commands: Commands) {
    let entry = entries
        .get(event.entity)
        .unwrap_or_else(|reason| panic!("Missing session row: {reason}"));
    commands
        .entity(event.entity)
        .insert(agentelier_ui_runtime::brp::BrpEntity::new(
            "chat",
            format!("session/{}", entry.0),
        ));
}

fn highlight(
    chat: Res<Chat>,
    rows: Query<(Entity, Ref<Entry>)>,
    mut previous: Local<Option<SessionId>>,
    mut commands: Commands,
) {
    let selected = chat.session().map(|session| session.id);
    for (entity, entry) in &rows {
        let active = selected == Some(entry.0);
        if (entry.is_added() && active) || active != (*previous == Some(entry.0)) {
            WidgetryButtonColorOverrides::set(&mut commands, entity, row_colors(active));
        }
    }
    *previous = selected;
}

fn open_clicked(event: On<Activate>, entries: Query<&Entry>, mut commands: Commands) {
    let id = entries
        .get(event.entity)
        .unwrap_or_else(|reason| panic!("Missing history entry: {reason}"))
        .0;
    commands.queue(move |world: &mut World| {
        open(world, id);
    });
}

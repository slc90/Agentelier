use crate::{Chat, Records, composer_entity, replies::Requests};
use agentelier_bridge_connection::{Session, SessionId, SessionSummary};
use agentelier_ui_runtime::AgentHost;
use bevy::{prelude::*, ui_widgets::Activate};
use bevy_widgetry::{
    button::{WidgetryButton, WidgetryButtonColorOverrides, WidgetryButtonStateColorOverrides},
    scene::WidgetrySceneCommandsExt,
    scroll_area::WidgetryScrollArea,
    text::WidgetryText,
    text_field::WidgetryTextFieldHeadless,
};
use std::collections::HashMap;

#[derive(Default, Resource)]
pub(super) struct History {
    pub(super) entries: Vec<SessionSummary>,
}

#[derive(Default, Resource)]
struct Drafts(HashMap<SessionId, String>);

#[derive(Component)]
struct Rows;

#[derive(Component)]
struct RecentArea;

#[derive(Component)]
struct Entry(SessionId);

#[derive(Component)]
struct Selected(SessionId);

impl History {
    pub(super) fn record(&mut self, session: &Session) {
        self.entries.retain(|entry| entry.id != session.id);
        self.entries.insert(0, SessionSummary::from(session));
    }
}

pub(super) fn install(app: &mut App) {
    app.init_resource::<History>()
        .init_resource::<Drafts>()
        .add_systems(Startup, load_history)
        .add_systems(Update, (populate, highlight).chain());
}

fn load_history(records: Res<Records>, mut history: ResMut<History>, mut chat: ResMut<Chat>) {
    match records.0.recent() {
        Ok(entries) => history.entries = entries,
        Err(error) => chat.feedback = format!("无法读取最近会话：{error}"),
    }
}

pub(super) fn sidebar() -> impl Scene {
    bsn! {
        Node { flex_direction: FlexDirection::Column, flex_grow: 1.0, min_height: px(0) }
        Children [
            Name("RecentChats")
            @navigation_button("最近")
            on(|_: On<Activate>, mut lists: Query<&mut Node, With<RecentArea>>| {
                for mut list in &mut lists {
                    list.display = if list.display == Display::None { Display::Flex } else { Display::None };
                }
            })--
            template(|_| Ok(RecentArea))
            @WidgetryScrollArea { @children: bsn_list! {
                Name("RecentChatList") template(|_| Ok(Rows))
                Node { width: percent(100), flex_direction: FlexDirection::Column, row_gap: px(3) }
            } }
            Node { width: percent(100), flex_grow: 1.0, min_height: px(0) }
        ]
    }
}

fn navigation_button(label: &str) -> impl Scene {
    let label = label.to_owned();
    let state = |background| WidgetryButtonStateColorOverrides {
        background: Some(background),
        border: Some(Color::NONE),
        foreground: Some(Color::srgb_u8(230, 230, 230)),
    };
    let colors = WidgetryButtonColorOverrides {
        normal: state(Color::NONE),
        hovered: state(Color::srgb_u8(48, 48, 48)),
        pressed: state(Color::srgb_u8(60, 60, 60)),
        ..default()
    };
    bsn! {
        @WidgetryButton { @colors: colors, @children: {Some(Box::new(bsn_list! {
            Text({label.clone()}) WidgetryText TextLayout { linebreak: bevy::text::LineBreak::NoWrap } template(|_| Ok(Pickable::IGNORE))
        }) as Box<dyn SceneList>)} }
        Node { width: percent(100), justify_content: JustifyContent::Start, overflow: Overflow::clip() }
    }
}

fn populate(history: Res<History>, roots: Query<(Entity, Ref<Rows>)>, mut commands: Commands) {
    for (root, marker) in &roots {
        if !history.is_changed() && !marker.is_added() {
            continue;
        }
        commands.entity(root).despawn_children();
        for entry in &history.entries {
            let id = entry.id;
            let mut button = commands.spawn_scene_with_error_handler(bsn! {
                @navigation_button(&entry.title)
                template(move |_| Ok(Entry(id)))
                on(open_clicked)
                Children [
                    template(move |_| Ok(Selected(id))) template(|_| Ok(Pickable::IGNORE))
                    Node { position_type: PositionType::Absolute, width: px(2), left: px(2), top: px(5), bottom: px(5) }
                    BackgroundColor
                ]
            });
            button.insert(ChildOf(root));
            #[cfg(feature = "brp")]
            button.insert(agentelier_ui_runtime::brp::BrpEntity::new(
                "chat",
                format!("session/{id}"),
            ));
        }
    }
}

fn highlight(chat: Res<Chat>, mut items: Query<(&Selected, &mut BackgroundColor)>) {
    for (entry, mut color) in &mut items {
        let active = chat
            .active
            .as_ref()
            .is_some_and(|session| session.id == entry.0);
        color.set_if_neq(BackgroundColor(if active {
            Color::WHITE
        } else {
            Color::NONE
        }));
    }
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

pub(super) fn remember_draft(world: &mut World, field: Entity) {
    if let Some(id) = world
        .resource::<Chat>()
        .active
        .as_ref()
        .map(|session| session.id)
    {
        let text = WidgetryTextFieldHeadless::text(world, field)
            .unwrap_or_else(|error| panic!("Cannot read session draft: {error}"));
        world.resource_mut::<Drafts>().0.insert(id, text);
    }
}

pub(super) fn open(world: &mut World, id: SessionId) -> bool {
    if world.resource::<AgentHost>().is_closing()
        || world
            .resource::<Chat>()
            .active
            .as_ref()
            .is_some_and(|session| session.id == id)
    {
        return false;
    }
    let Some(field) = composer_entity(world) else {
        return false;
    };
    let session = match world.resource::<Requests>().unsaved.get(&id) {
        Some(session) => session.clone(),
        None => match world.resource::<Records>().0.load(id) {
            Ok(session) => session,
            Err(error) => {
                world.resource_mut::<Chat>().feedback = format!("无法打开会话 {id}：{error}");
                return false;
            }
        },
    };
    remember_draft(world, field);
    let draft = world
        .resource_mut::<Drafts>()
        .0
        .remove(&id)
        .unwrap_or_default();
    WidgetryTextFieldHeadless::set_text_in_world(world, field, draft)
        .unwrap_or_else(|error| panic!("Cannot restore chat draft: {error}"));
    *world.resource_mut::<Chat>() = Chat {
        active: Some(session),
        ..default()
    };
    true
}

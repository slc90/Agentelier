use crate::{
    Chat, Records, navigation_composer,
    replies::{self, Requests},
};
use agentelier_bridge_connection::{ProjectId, Session, SessionId, SessionSummary};
use bevy::{asset::AssetPath, prelude::*, ui_widgets::Activate};
use bevy_widgetry::{
    button::{WidgetryButton, WidgetryButtonColorOverrides, WidgetryButtonStateColorOverrides},
    icon::WidgetryIcon,
    scene::WidgetrySceneCommandsExt,
    scroll_area::WidgetryScrollArea,
    text::WidgetryText,
    text_field::WidgetryTextFieldHeadless,
};
use bevy_widgetry_asset::BuiltinIcon;
use std::{
    collections::{HashMap, HashSet},
    io,
    sync::Arc,
};

mod archive_list;
pub(super) mod indicator;

pub(super) const SIDEBAR_LEVEL_INDENT: f32 = 12.0;
pub(super) const ACTION_HOVER: Color = Color::srgba(1.0, 1.0, 1.0, 0.16);
const ACTION_PRESSED: Color = Color::srgba(1.0, 1.0, 1.0, 0.25);
const ROW_HOVER: Color = Color::srgb_u8(48, 48, 48);
const ROW_PRESSED: Color = Color::srgb_u8(60, 60, 60);

#[derive(Default, Resource)]
pub(super) struct Unread(HashSet<SessionId>);

impl Unread {
    pub(super) fn mark(&mut self, id: SessionId) {
        self.0.insert(id);
    }

    pub(super) fn contains(&self, id: SessionId) -> bool {
        self.0.contains(&id)
    }
}

#[derive(Default, Resource)]
pub(super) struct History {
    pub(super) entries: Vec<SessionSummary>,
}

#[derive(Default, Resource)]
struct SessionViews(HashMap<SessionId, SessionView>);

#[derive(Default)]
struct SessionView {
    draft: String,
    position: crate::reading::ReadingPosition,
}

#[derive(Component, Clone, Copy, Eq, Hash, PartialEq)]
pub(super) enum Group {
    Projects,
    Project(ProjectId),
    Recent,
}

#[derive(Default, Resource)]
pub(super) struct CollapsedGroups(HashSet<Group>);

impl CollapsedGroups {
    pub(super) fn forget_project(&mut self, id: ProjectId) {
        self.0.remove(&Group::Project(id));
    }

    pub(super) fn expanded(&self, group: Group) -> bool {
        !self.0.contains(&group)
    }
}

#[derive(Component)]
pub(super) struct GroupContent(pub(super) Group);

#[derive(Component)]
struct Chevron(Group);

#[derive(Component)]
struct Entry(SessionId);

impl History {
    fn visible_in(&self, project_id: Option<ProjectId>) -> impl Iterator<Item = &SessionSummary> {
        self.entries
            .iter()
            .filter(move |entry| !entry.archived && entry.project_id == project_id)
    }

    pub(super) fn project_unread(&self, id: ProjectId, unread: &Unread) -> bool {
        self.visible_in(Some(id))
            .any(|entry| unread.contains(entry.id))
    }

    pub(super) fn record(&mut self, entry: SessionSummary) {
        self.entries.retain(|other| other.id != entry.id);
        let position = self
            .entries
            .partition_point(|other| other.newest_first() < entry.newest_first());
        self.entries.insert(position, entry);
    }
}

pub(super) fn install(app: &mut App) {
    #[cfg(feature = "brp")]
    app.add_observer(register_entry);
    indicator::install(app);
    archive_list::install(app);
    app.init_resource::<Unread>()
        .init_resource::<History>()
        .init_resource::<SessionViews>()
        .init_resource::<CollapsedGroups>()
        .add_systems(Startup, load_history)
        .add_systems(Update, (populate, highlight).chain())
        .add_systems(PostUpdate, sync_groups.before(bevy::ui::UiSystems::Layout));
}

fn load_history(records: Res<Records>, mut history: ResMut<History>, mut chat: ResMut<Chat>) {
    match records.sessions.summaries() {
        Ok(listing) => {
            history.entries = listing.entries;
            if !listing.errors.is_empty() {
                chat.feedback = format!("部分会话无法恢复：{}", listing.errors.join("\n"));
            }
        }
        Err(error) => chat.feedback = format!("无法读取会话摘要：{error}"),
    }
}

pub(super) fn sidebar(projects: impl SceneList) -> impl Scene {
    bsn! {
        Name("ChatNavigation")
        @WidgetryScrollArea { @children: bsn_list! {
            Node { width: percent(100), flex_direction: FlexDirection::Column, flex_shrink: 0.0 }
            Children [
                {projects}--
                Name("RecentChats") @section_button(Group::Recent, "最近")--
                Name("RecentChatList") template(|_| Ok(GroupContent(Group::Recent)))
                Node { width: percent(100), flex_direction: FlexDirection::Column, row_gap: px(3),
                    flex_shrink: 0.0, padding: UiRect::left(px(2.0 * SIDEBAR_LEVEL_INDENT)) }
            ]
        } }
        Node { width: percent(100), flex_grow: 1.0, min_height: px(0) }
    }
}

pub(super) fn section_button(group: Group, title: &str) -> impl Scene + use<> {
    group_button(
        group,
        title,
        bsn_list! {
            @sidebar_icon(BuiltinIcon::TreeExpand.path(), 12) template(move |_| Ok(Chevron(group)))
        },
    )
}

pub(super) fn group_button<Icon: SceneList + 'static>(
    group: Group,
    title: &str,
    icon: Icon,
) -> impl Scene + use<Icon> {
    let title = title.to_owned();
    bsn! {
        @sidebar_row(bsn_list! {
            {icon}--
            @label(&title)
        })
        template(move |_| Ok(AccessibleLabel::new(title.clone())))
        template(move |_| Ok(group))
        on(toggle_group)
    }
}

fn toggle_group(
    event: On<Activate>,
    groups: Query<&Group>,
    mut collapsed: ResMut<CollapsedGroups>,
) {
    let group = *groups
        .get(event.entity)
        .unwrap_or_else(|reason| panic!("Missing sidebar group: {reason}"));
    if !collapsed.0.remove(&group) {
        collapsed.0.insert(group);
    }
}

pub(super) fn sidebar_icon(path: AssetPath<'static>, size: u32) -> impl Scene {
    bsn! {
        @WidgetryIcon { @path: path, @max_size: {Some(UVec2::splat(size))} }
        Node { width: px(size as f32), height: px(size as f32), flex_shrink: 0.0 }
        template(|_| Ok(Pickable::IGNORE))
    }
}

fn sync_groups(
    collapsed: Res<CollapsedGroups>,
    mut contents: Query<(Ref<GroupContent>, &mut Node, &mut Visibility)>,
    mut arrows: Query<(Ref<Chevron>, &mut UiTransform)>,
) {
    for (group, mut node, mut visibility) in &mut contents {
        if collapsed.is_changed() || group.is_added() {
            let expanded = collapsed.expanded(group.0);
            node.display = if expanded {
                Display::Flex
            } else {
                Display::None
            };
            *visibility = if expanded {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            };
        }
    }
    for (group, mut transform) in &mut arrows {
        if collapsed.is_changed() || group.is_added() {
            transform.rotation = if collapsed.expanded(group.0) {
                Rot2::FRAC_PI_2
            } else {
                Rot2::IDENTITY
            };
        }
    }
}

pub(super) fn label(text: &str) -> impl Scene + use<> {
    let label = text.to_owned();
    bsn! {
        Text({label.clone()}) WidgetryText TextLayout { linebreak: bevy::text::LineBreak::NoWrap }
        template(|_| Ok(Pickable::IGNORE))
    }
}

pub(super) fn flat_button(
    alignment: JustifyContent,
    children: impl SceneList + 'static,
) -> impl Scene {
    flat_button_scene(alignment, children, row_colors(false))
}

pub(super) fn sidebar_action(path: AssetPath<'static>) -> impl Scene {
    let colors = flat_colors(Color::NONE, ACTION_HOVER, ACTION_PRESSED);
    bsn! {
        @flat_button_scene(JustifyContent::Center, bsn_list! { @sidebar_icon(path, 16) }, colors)
        Node { width: px(32), height: px(32), padding: UiRect::ZERO }
    }
}

fn flat_button_scene(
    alignment: JustifyContent,
    children: impl SceneList + 'static,
    colors: WidgetryButtonColorOverrides,
) -> impl Scene {
    bsn! {
        @WidgetryButton {
            @colors: colors,
            @content: {Some(Box::new(bsn! {
                Node { justify_content: alignment, column_gap: px(6), overflow: Overflow::clip() }
            }) as Box<dyn Scene>)},
            @children: {Some(Box::new(children) as Box<dyn SceneList>)},
        }
        Node { width: percent(100), min_width: px(0), flex_shrink: 0.0, overflow: Overflow::clip() }
    }
}

fn row_colors(selected: bool) -> WidgetryButtonColorOverrides {
    if selected {
        flat_colors(
            Color::srgb_u8(0x4e, 0x65, 0x54),
            Color::srgb_u8(0x59, 0x70, 0x5e),
            Color::srgb_u8(0x65, 0x7c, 0x6a),
        )
    } else {
        flat_colors(Color::NONE, ROW_HOVER, ROW_PRESSED)
    }
}

fn flat_colors(normal: Color, hovered: Color, pressed: Color) -> WidgetryButtonColorOverrides {
    let state = |background| WidgetryButtonStateColorOverrides {
        background: Some(background),
        border: Some(Color::NONE),
        foreground: Some(Color::srgb_u8(230, 230, 230)),
    };
    WidgetryButtonColorOverrides {
        normal: state(normal),
        hovered: state(hovered),
        pressed: state(pressed),
        ..default()
    }
}

fn sidebar_row(content: impl SceneList + 'static) -> impl Scene {
    bsn! {
        @flat_button(JustifyContent::Start, content)
        Node {
            min_height: px(36), align_items: AlignItems::Center, column_gap: px(4),
            padding: UiRect { left: px(12), right: px(6), top: px(1), bottom: px(1) },
        }
    }
}

pub(super) fn populate(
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
                        @crate::row_menu::button(crate::row_menu::Target::Session(id), &entry.title)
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

pub(super) fn remember_view(world: &mut World, field: Entity) {
    if let Some(id) = world.resource::<Chat>().session().map(|session| session.id) {
        let text = WidgetryTextFieldHeadless::text(world, field)
            .unwrap_or_else(|error| panic!("Cannot read session draft: {error}"));
        let position = crate::reading::capture(world);
        world.resource_mut::<SessionViews>().0.insert(
            id,
            SessionView {
                draft: text,
                position,
            },
        );
    }
}

pub(super) fn open(world: &mut World, id: SessionId) -> bool {
    if world
        .resource::<Chat>()
        .session()
        .is_some_and(|session| session.id == id)
    {
        return false;
    }
    let Some(field) = navigation_composer(world) else {
        return false;
    };
    let mut session = match world.resource::<Chat>().cache.get(id) {
        Some(session) => Arc::clone(session),
        None => match world.resource::<Records>().sessions.load(id) {
            Ok(session) => Arc::new(session),
            Err(error) => {
                world.resource_mut::<Chat>().feedback = format!("无法打开会话 {id}：{error}");
                return false;
            }
        },
    };
    if session.archived {
        return false;
    }
    let feedback = restore_results(world, &mut session)
        .err()
        .map(|reason| format!("无法保存会话 {id} 的回复状态：{reason}"))
        .unwrap_or_default();
    remember_view(world, field);
    let view = world
        .resource_mut::<SessionViews>()
        .0
        .remove(&id)
        .unwrap_or_default();
    world
        .resource_mut::<crate::reading::Reading>()
        .restore(view.position);
    WidgetryTextFieldHeadless::set_text_in_world(world, field, view.draft)
        .unwrap_or_else(|error| panic!("Cannot restore chat draft: {error}"));
    let mut chat = world.resource_mut::<Chat>();
    chat.open(session);
    chat.feedback = feedback;
    world.resource_mut::<Unread>().0.remove(&id);
    true
}

fn restore_results(world: &mut World, session: &mut Arc<Session>) -> io::Result<()> {
    let id = session.id;
    if let Some(result) = world.resource::<Requests>().unsaved.get(&id) {
        result.save(
            &world.resource::<Records>().sessions,
            Arc::make_mut(session),
        )?;
        world.resource_mut::<Requests>().unsaved.remove(&id);
    }
    let active = world.resource::<Requests>().active_turn(id);
    if session.turns.iter().enumerate().any(|(index, turn)| {
        turn.status == agentelier_bridge_connection::ReplyStatus::Pending && active != Some(index)
    }) {
        world
            .resource::<Records>()
            .sessions
            .interrupt_pending(Arc::make_mut(session), active)?;
    }
    Ok(())
}

pub(super) fn forget(world: &mut World, id: SessionId) {
    world.resource_mut::<Chat>().cache.remove(id);
    world
        .resource_mut::<History>()
        .entries
        .retain(|entry| entry.id != id);
    world.resource_mut::<SessionViews>().0.remove(&id);
    world.resource_mut::<Unread>().0.remove(&id);
}

pub(super) fn rename(world: &mut World, id: SessionId, name: &str) -> std::io::Result<()> {
    let session = match world.resource::<Records>().sessions.rename(id, name) {
        Ok(session) => session,
        Err(reason) => {
            world.resource_mut::<Chat>().feedback = format!("无法保存会话名称：{reason}");
            return Err(reason);
        }
    };
    tracing::info!(session = %id, "已保存会话名称");
    world.resource_mut::<Chat>().feedback.clear();
    record_saved(world, session);
    Ok(())
}

pub(super) fn record_saved(world: &mut World, session: Session) {
    world.resource_mut::<History>().record((&session).into());
    refresh_cached(world.resource_mut::<Chat>(), session);
}

fn refresh_cached(mut chat: Mut<Chat>, session: Session) {
    let selected = matches!(chat.state, crate::ChatState::Open(id) if id == session.id);
    if let Some(cached) = chat.bypass_change_detection().cache.get_mut(session.id) {
        *cached = Arc::new(session);
        if selected {
            chat.set_changed();
        }
    }
}

pub(super) fn archive(world: &mut World, id: SessionId) -> bool {
    let Some(field) = navigation_composer(world) else {
        return false;
    };
    if crate::projects::directory::editor_open(world)
        || !world
            .resource::<History>()
            .entries
            .iter()
            .any(|entry| entry.id == id && !entry.archived)
    {
        return false;
    }
    if world.resource::<Requests>().contains(id) {
        tracing::info!(session = %id, "会话仍在回复，暂不能归档");
        world.resource_mut::<Chat>().feedback = "请先停止该会话的回复，再归档。".into();
        return false;
    }
    let result = replies::retry_save(world, id)
        .and_then(|()| world.resource::<Records>().sessions.set_archived(id, true));
    match result {
        Ok(session) => {
            record_saved(world, session);
            if world
                .resource::<Chat>()
                .session()
                .is_some_and(|session| session.id == id)
            {
                crate::show_draft(world, field, None, None);
            } else if !world.resource::<Chat>().feedback.is_empty() {
                world.resource_mut::<Chat>().feedback.clear();
            }
            tracing::info!(session = %id, "已归档会话");
            true
        }
        Err(reason) => {
            tracing::error!(session = %id, error = %reason, "归档会话失败");
            world.resource_mut::<Chat>().feedback = format!("无法归档会话 {id}：{reason}");
            false
        }
    }
}

use agentelier_bridge_connection::ProjectId;
use agentelier_ui_shell::flat_button::{
    flat_button, flat_button_colors, flat_button_scene, flat_colors, label,
};
use agentelier_ui_theme as theme;
use bevy::{asset::AssetPath, prelude::*, ui_widgets::Activate};
use bevy_widgetry::{
    button::WidgetryButtonColorOverrides, icon::WidgetryIcon, scroll_area::WidgetryScrollArea,
};
use bevy_widgetry_asset::BuiltinIcon;
use std::collections::HashSet;

pub const SIDEBAR_LEVEL_INDENT: f32 = 12.0;
pub const ACTION_HOVER: Color = Color::srgba(1.0, 1.0, 1.0, 0.16);
const ACTION_PRESSED: Color = Color::srgba(1.0, 1.0, 1.0, 0.25);

#[derive(Component, Clone, Copy, Eq, Hash, PartialEq)]
pub enum Group {
    Projects,
    Project(ProjectId),
    Recent,
}

#[derive(Default, Resource)]
pub struct CollapsedGroups(HashSet<Group>);

impl CollapsedGroups {
    pub fn expanded(&self, group: Group) -> bool {
        !self.0.contains(&group)
    }
}

#[derive(Component)]
pub struct GroupContent(pub Group);

#[derive(Component)]
struct Chevron(Group);

pub fn scene(projects: impl SceneList, recent: impl SceneList) -> impl Scene {
    bsn! {
        Name("ChatNavigation")
        @WidgetryScrollArea { @children: bsn_list! {
            Node { width: percent(100), flex_direction: FlexDirection::Column, flex_shrink: 0.0, row_gap: px(4) }
            Children [
                {projects}--
                {recent}
            ]
        } }
        Node { width: percent(100), flex_grow: 1.0, min_height: px(0) }
    }
}

pub fn section_button(group: Group, title: &str) -> impl Scene + use<> {
    group_button(
        group,
        title,
        bsn_list! {
            @sidebar_icon(BuiltinIcon::TreeExpand.path(), 12) template(move |_| Ok(Chevron(group)))
        },
    )
}

pub fn group_button<Icon: SceneList + 'static>(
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

pub fn sidebar_icon(path: AssetPath<'static>, size: u32) -> impl Scene {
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

pub fn sidebar_action(path: AssetPath<'static>) -> impl Scene {
    let colors = flat_colors(Color::NONE, ACTION_HOVER, ACTION_PRESSED);
    bsn! {
        @flat_button_scene(JustifyContent::Center, bsn_list! { @sidebar_icon(path, 16) }, colors)
        Node { width: px(32), height: px(32), padding: UiRect::ZERO }
    }
}

pub fn row_colors(selected: bool) -> WidgetryButtonColorOverrides {
    if selected {
        flat_colors(theme::SELECTED, Color::srgb_u8(111, 94, 143), theme::HOVER)
    } else {
        flat_button_colors()
    }
}

pub fn sidebar_row(content: impl SceneList + 'static) -> impl Scene {
    bsn! {
        @flat_button(JustifyContent::Start, content)
        Node {
            min_height: px(36), border_radius: BorderRadius::all(px(10)), align_items: AlignItems::Center, column_gap: px(4),
            padding: UiRect { left: px(12), right: px(6), top: px(1), bottom: px(1) },
        }
    }
}

pub(crate) fn install(app: &mut App) {
    app.init_resource::<CollapsedGroups>()
        .add_systems(Update, forget_removed_project)
        .add_systems(PostUpdate, sync_groups.before(bevy::ui::UiSystems::Layout));
}

fn forget_removed_project(
    mut removed: MessageReader<agentelier_ui_chat_session::ProjectRemoved>,
    mut collapsed: ResMut<CollapsedGroups>,
) {
    for &agentelier_ui_chat_session::ProjectRemoved(id) in removed.read() {
        if collapsed.0.contains(&Group::Project(id)) {
            collapsed.0.remove(&Group::Project(id));
        }
    }
}

pub fn unread_dot() -> impl Scene {
    bsn! {
        Pickable::IGNORE
        template(|_| Ok(AccessibleLabel::new("有未读回复")))
        Node { display: Display::None, width: px(7), height: px(7), margin: UiRect::horizontal(px(4)),
            flex_shrink: 0.0, border_radius: BorderRadius::MAX }
        BackgroundColor(Color::srgb_u8(136, 210, 255))
    }
}

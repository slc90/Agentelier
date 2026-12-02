use super::{create, directory};
use crate::history::label;
use agentelier_bridge_connection::ProjectId;
use bevy::{
    input_focus::{
        FocusCause, InputFocus,
        tab_navigation::{NavAction, TabIndex},
    },
    picking::hover::Hovered,
    prelude::*,
    ui::OverrideClip,
    ui_widgets::{
        Activate, ButtonPlugin, MenuAction, MenuButton, MenuEvent, MenuFocusState, MenuItem,
        MenuPlugin, MenuPopup,
        popover::{Popover, PopoverAlign, PopoverPlacement, PopoverPlugin, PopoverSide},
    },
};
use bevy_widgetry::scene::WidgetrySceneCommandsExt;

#[derive(Clone, Copy, Component)]
enum Control {
    Button(ProjectId),
    Rename(ProjectId),
    Directory(ProjectId),
}

pub(super) fn install(app: &mut App) {
    if !app.is_plugin_added::<ButtonPlugin>() {
        app.add_plugins(ButtonPlugin);
    }
    if !app.is_plugin_added::<MenuPlugin>() {
        app.add_plugins(MenuPlugin);
    }
    if !app.is_plugin_added::<PopoverPlugin>() {
        app.add_plugins(PopoverPlugin);
    }
    app.add_systems(Update, highlight);
    #[cfg(feature = "brp")]
    app.add_observer(register_control);
}

pub(super) fn button(id: ProjectId, name: &str) -> impl Scene + use<> {
    let accessible = format!("「{name}」的项目操作");
    bsn! {
        MenuButton TabIndex(0) Hovered BackgroundColor
        template(move |_| Ok(AccessibleLabel::new(accessible.clone())))
        template(move |_| Ok(Control::Button(id)))
        Node { width: px(32), height: px(32), flex_shrink: 0.0,
            align_items: AlignItems::Center, justify_content: JustifyContent::Center }
        Children [ @label("…") ]
        on(menu_event)
    }
}

fn menu_event(
    mut event: On<MenuEvent>,
    controls: Query<(&Control, &Children)>,
    popups: Query<(), With<MenuPopup>>,
    mut focus: ResMut<InputFocus>,
    mut commands: Commands,
) {
    let anchor = event.source;
    let (Control::Button(id), children) = controls
        .get(anchor)
        .unwrap_or_else(|error| panic!("Missing project menu button: {error}"))
    else {
        unreachable!("Project menu event reached a menu item");
    };
    let popup = children.iter().find(|entity| popups.contains(*entity));
    event.propagate(false);
    let nav = match (event.action, popup) {
        (MenuAction::FocusRoot, _) => {
            focus.set(anchor, FocusCause::Navigated);
            return;
        }
        (MenuAction::CloseAll | MenuAction::Toggle, Some(entity)) => {
            commands.entity(entity).despawn();
            return;
        }
        (MenuAction::Open(nav), None) => nav,
        (MenuAction::Toggle, None) => NavAction::First,
        _ => return,
    };
    commands
        .spawn_scene_with_error_handler(popup_menu(*id, nav))
        .insert(ChildOf(anchor));
}

fn popup_menu(id: ProjectId, nav: NavAction) -> impl Scene {
    bsn! {
        MenuPopup template(move |_| Ok(MenuFocusState::Opening(nav)))
        GlobalZIndex(1) OverrideClip
        Popover { positions: vec![
            PopoverPlacement { side: PopoverSide::Bottom, align: PopoverAlign::End, gap: 2.0 },
            PopoverPlacement { side: PopoverSide::Top, align: PopoverAlign::End, gap: 2.0 },
        ] }
        Node { position_type: PositionType::Absolute, width: px(144), flex_direction: FlexDirection::Column,
            padding: UiRect::all(px(4)), border: UiRect::all(px(1)), border_radius: BorderRadius::all(px(5)) }
        BackgroundColor(Color::srgb_u8(37, 37, 37))
        template(|_| Ok(BorderColor::all(Color::srgb_u8(65, 65, 65))))
        Children [
            @item(Control::Rename(id), "重命名项目")--
            @item(Control::Directory(id), "设置工作目录")
        ]
    }
}

fn item(control: Control, title: &'static str) -> impl Scene {
    bsn! {
        MenuItem TabIndex(0) Hovered BackgroundColor
        template(move |_| Ok(control)) template(move |_| Ok(AccessibleLabel::new(title)))
        Node { min_height: px(32), align_items: AlignItems::Center, padding: UiRect::horizontal(px(8)) }
        Children [ @label(title) ]
        on(activate)
    }
}

fn activate(event: On<Activate>, controls: Query<&Control>, mut commands: Commands) {
    let control = *controls
        .get(event.entity)
        .unwrap_or_else(|error| panic!("Missing project menu action: {error}"));
    commands.queue(move |world: &mut World| match control {
        Control::Rename(id) => {
            create::open_rename(world, id);
        }
        Control::Directory(id) => {
            directory::open(world, id);
        }
        Control::Button(_) => unreachable!("Menu action expected"),
    });
}

fn highlight(
    focus: Res<InputFocus>,
    mut controls: Query<(Entity, &Hovered, &mut BackgroundColor), With<Control>>,
) {
    for (entity, hovered, mut color) in &mut controls {
        color.set_if_neq(BackgroundColor(
            if hovered.0 || focus.get() == Some(entity) {
                Color::srgb_u8(48, 48, 48)
            } else {
                Color::NONE
            },
        ));
    }
}

#[cfg(feature = "brp")]
fn register_control(event: On<Insert<Control>>, controls: Query<&Control>, mut commands: Commands) {
    let control = controls
        .get(event.entity)
        .unwrap_or_else(|error| panic!("Missing project menu control: {error}"));
    let key = match control {
        Control::Button(id) => format!("project/{id}/menu"),
        Control::Rename(id) => format!("project/{id}/rename"),
        Control::Directory(id) => format!("project/{id}/directory"),
    };
    commands
        .entity(event.entity)
        .insert(agentelier_ui_runtime::brp::BrpEntity::new("chat", key));
}

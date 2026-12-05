use crate::groups::ACTION_HOVER;
use agentelier_bridge_connection::{ProjectId, SessionId};
use agentelier_ui_shell::flat_button::label;
use agentelier_ui_theme::delete_text_colors;
use bevy::{
    input_focus::{
        FocusCause, InputFocus, IsFocused, IsFocusedHelper,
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
use bevy_widgetry::{scene::WidgetrySceneCommandsExt, text::WidgetryText};

pub use agentelier_ui_chat_session::RecordTarget as Target;

#[derive(Clone, Copy, Component)]
enum Control {
    Button(Target),
    Rename(Target),
    Archive(SessionId),
    Delete(Target),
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
    app.add_systems(Update, (highlight, reveal_session_buttons));
    #[cfg(feature = "brp")]
    app.add_observer(register_control);
}

pub fn button(target: Target, name: &str) -> impl Scene + use<> {
    let accessible = match target {
        Target::Project(_) => format!("「{name}」的项目操作"),
        Target::Session(_) => format!("「{name}」的会话操作"),
    };
    bsn! {
        MenuButton TabIndex(0) Hovered BackgroundColor
        template(move |_| Ok(AccessibleLabel::new(accessible.clone())))
        template(move |_| Ok(Control::Button(target)))
        Node { width: px(32), height: px(32), flex_shrink: 0.0,
            align_items: AlignItems::Center, justify_content: JustifyContent::Center,
            border_radius: BorderRadius::all(px(4)) }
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
    let (Control::Button(target), children) = controls
        .get(anchor)
        .unwrap_or_else(|error| panic!("Missing row menu button: {error}"))
    else {
        unreachable!("Row menu event reached a menu item");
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
        .spawn_scene_with_error_handler(popup_menu(*target, nav))
        .insert(ChildOf(anchor));
}

fn popup_menu(target: Target, nav: NavAction) -> impl Scene {
    let items = match target {
        Target::Project(id) => vec![
            item(Control::Rename(target), "重命名项目"),
            item(Control::Directory(id), "设置工作目录"),
            item(Control::Delete(target), "删除项目"),
        ],
        Target::Session(id) => vec![
            item(Control::Rename(target), "重命名"),
            item(Control::Archive(id), "归档"),
            item(Control::Delete(target), "永久删除"),
        ],
    };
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
        Children [ {items} ]
    }
}

fn item(control: Control, title: &'static str) -> impl Scene {
    let text_colors = if matches!(control, Control::Delete(_)) {
        delete_text_colors()
    } else {
        Default::default()
    };
    bsn! {
        MenuItem TabIndex(0) Hovered BackgroundColor
        template(move |_| Ok(control)) template(move |_| Ok(AccessibleLabel::new(title)))
        Node { min_height: px(32), align_items: AlignItems::Center, padding: UiRect::horizontal(px(8)) }
        Children [
            Text(title) @WidgetryText { @colors: text_colors }
            TextLayout { linebreak: bevy::text::LineBreak::NoWrap } Pickable::IGNORE
        ]
        on(activate)
    }
}

fn activate(event: On<Activate>, controls: Query<&Control>, mut commands: Commands) {
    let control = *controls
        .get(event.entity)
        .unwrap_or_else(|error| panic!("Missing row menu action: {error}"));
    commands.queue(move |world: &mut World| match control {
        Control::Rename(Target::Project(id)) => {
            world.write_message(agentelier_ui_chat_session::NameRequest::RenameProject(id));
        }
        Control::Rename(Target::Session(id)) => {
            world.write_message(agentelier_ui_chat_session::NameRequest::RenameSession(id));
        }
        Control::Archive(id) => {
            agentelier_ui_chat_session::archive_session(world, id);
        }
        Control::Delete(target) => {
            world.write_message(agentelier_ui_chat_session::DeleteRequest(target));
        }
        Control::Directory(id) => {
            world.write_message(agentelier_ui_chat_session::ProjectDirectoryRequest(id));
        }
        Control::Button(_) => unreachable!("Menu action expected"),
    });
}

fn reveal_session_buttons(
    focus: IsFocusedHelper,
    rows: Query<&Hovered>,
    popups: Query<(), With<MenuPopup>>,
    mut buttons: Query<(&Control, &ChildOf, &Children, &mut Visibility), With<MenuButton>>,
) {
    for (control, parent, children, mut visibility) in &mut buttons {
        if !matches!(control, Control::Button(Target::Session(_))) {
            continue;
        }
        let row = parent.parent();
        let hovered = rows
            .get(row)
            .unwrap_or_else(|reason| panic!("Missing session row hover: {reason}"));
        let shown = hovered.get()
            || focus.is_focus_within_visible(row)
            || children.iter().any(|child| popups.contains(child));
        visibility.set_if_neq(if shown {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
    }
}

fn highlight(
    focus: Res<InputFocus>,
    mut controls: Query<(Entity, &Control, &Hovered, &mut BackgroundColor)>,
) {
    for (entity, control, hovered, mut color) in &mut controls {
        let background = if hovered.get() || focus.get() == Some(entity) {
            match control {
                Control::Button(_) => ACTION_HOVER,
                _ => Color::srgb_u8(48, 48, 48),
            }
        } else {
            Color::NONE
        };
        color.set_if_neq(BackgroundColor(background));
    }
}

#[cfg(feature = "brp")]
fn register_control(event: On<Insert<Control>>, controls: Query<&Control>, mut commands: Commands) {
    let control = controls
        .get(event.entity)
        .unwrap_or_else(|error| panic!("Missing row menu control: {error}"));
    let key = match control {
        Control::Button(Target::Project(id)) => format!("project/{id}/menu"),
        Control::Button(Target::Session(id)) => format!("session/{id}/menu"),
        Control::Rename(Target::Project(id)) => format!("project/{id}/rename"),
        Control::Rename(Target::Session(id)) => format!("session/{id}/rename"),
        Control::Archive(id) => format!("session/{id}/archive"),
        Control::Delete(Target::Session(id)) => format!("session/{id}/delete"),
        Control::Delete(Target::Project(id)) => format!("project/{id}/delete"),
        Control::Directory(id) => format!("project/{id}/directory"),
    };
    commands
        .entity(event.entity)
        .insert(agentelier_ui_runtime::brp::BrpEntity::new("chat", key));
}

use crate::groups::ACTION_HOVER;
use agentelier_bridge_connection::{ProjectId, SessionId};
use agentelier_ui_shell::{flat_button::label, menu};
use agentelier_ui_theme::danger_text_colors;
use bevy::{
    input_focus::{
        FocusCause, InputFocus, IsFocused, IsFocusedHelper,
        tab_navigation::{NavAction, TabIndex},
    },
    picking::hover::Hovered,
    prelude::*,
    ui::{OverrideClip, Pressed, UiSystems},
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
    app.add_systems(
        PostUpdate,
        (highlight, reveal_session_buttons).before(UiSystems::Prepare),
    );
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
        template(|_| Ok(Outline::new(px(1), px(0), Color::NONE)))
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
        @menu::panel(items)
    }
}

fn item(control: Control, title: &'static str) -> impl Scene {
    let text_colors = if matches!(control, Control::Delete(_)) {
        danger_text_colors()
    } else {
        Default::default()
    };
    bsn! {
        MenuItem TabIndex(0) Hovered BackgroundColor
        template(|_| Ok(Outline::new(px(1), px(0), Color::NONE)))
        template(move |_| Ok(control)) template(move |_| Ok(AccessibleLabel::new(title)))
        Node { border_radius: BorderRadius::all(px(6)), min_height: px(menu::ITEM_HEIGHT), align_items: AlignItems::Center, padding: UiRect::horizontal(px(menu::ITEM_INSET)) }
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
    focus: IsFocusedHelper,
    visible: Res<bevy::input_focus::InputFocusVisible>,
    mut controls: Query<(
        Entity,
        &Control,
        &Hovered,
        Has<Pressed>,
        &mut BackgroundColor,
        &mut Outline,
    )>,
) {
    const DELETE_HOVER: Color = Color::srgb_u8(0x70, 0x36, 0x50);
    const DELETE_PRESSED: Color = Color::srgb_u8(0x57, 0x29, 0x41);
    for (entity, control, hovered, pressed, mut color, mut outline) in &mut controls {
        let background = match control {
            Control::Delete(_) if pressed => DELETE_PRESSED,
            _ if pressed => agentelier_ui_theme::PRESSED,
            _ if !hovered.get() || visible.0 => Color::NONE,
            Control::Button(_) => ACTION_HOVER,
            Control::Delete(_) => DELETE_HOVER,
            _ => agentelier_ui_theme::HOVER,
        };
        color.set_if_neq(BackgroundColor(background));
        outline
            .reborrow()
            .map_unchanged(|outline| &mut outline.color)
            .set_if_neq(if focus.is_focus_visible(entity) {
                agentelier_ui_theme::FOCUS
            } else {
                Color::NONE
            });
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

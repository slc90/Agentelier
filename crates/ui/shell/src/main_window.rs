use crate::workspace::{window_resize_constraints, workspace};
use agentelier_ui_theme as theme;
use bevy::{
    input_focus::tab_navigation::TabGroup,
    prelude::*,
    scene::Ready,
    window::{EnabledButtons, MonitorSelection, WindowPosition, WindowResolution},
};
use bevy_widgetry::window::{
    WidgetryWindowBackground, WidgetryWindowBehavior, prepare_native_window,
    widgetry_window_with_controls,
};

const CONTROLS: WidgetryWindowBehavior = WidgetryWindowBehavior {
    resizable: true,
    double_click_maximize: false,
};

pub fn primary_window() -> Window {
    prepare_native_window(Window {
        title: "agentelier".into(),
        resolution: WindowResolution::new(1920, 1080),
        position: WindowPosition::Centered(MonitorSelection::Primary),
        resize_constraints: window_resize_constraints(),
        resizable: CONTROLS.resizable,
        enabled_buttons: EnabledButtons {
            minimize: false,
            maximize: false,
            close: true,
        },
        focused: false,
        visible: false,
        ..default()
    })
}

pub fn main_window(
    target: Entity,
    camera: Entity,
    portrait: Handle<Image>,
    title_bar: Box<dyn SceneList>,
    sidebar: Box<dyn SceneList>,
    content: Box<dyn SceneList>,
) -> impl Scene {
    bsn! {
        @widgetry_window_with_controls(
            target,
            camera,
            CONTROLS,
            WidgetryWindowBackground::Theme,
            theme::main_window_colors(),
            bsn_list! {
                {title_bar}--
                on(name_title_bar)
            },
            bsn_list! { @crate::hide_button::scene(portrait) },
            bsn_list! {
                @workspace(sidebar, content)
            }
        )
        template(|_| Ok(TabGroup::new(0)))
    }
}

fn name_title_bar(ready: On<Ready>, parents: Query<&ChildOf>, mut commands: Commands) {
    // The title bar is two levels above the content inside Widgetry's slot.
    let title_bar = parents
        .get(ready.entity)
        .and_then(|slot| parents.get(slot.parent()))
        .unwrap_or_else(|error| panic!("Main window title bar is missing: {error}"))
        .parent();
    commands.entity(title_bar).insert(Name::new("MainTitleBar"));
}

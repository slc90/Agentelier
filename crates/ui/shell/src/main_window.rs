use crate::{
    background::WindowBackground,
    workspace::{window_resize_constraints, workspace},
};
use agentelier_ui_theme as theme;
use bevy::{
    input_focus::tab_navigation::TabGroup,
    prelude::*,
    scene::Ready,
    shader::Shader,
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
    background: (Handle<Image>, Handle<Shader>),
    portrait: Handle<Image>,
    title_bar: Box<dyn SceneList>,
    sidebar: Box<dyn SceneList>,
    content: Box<dyn SceneList>,
) -> impl Scene {
    let (image, shader) = background;
    bsn! {
        @widgetry_window_with_controls(
            target,
            camera,
            CONTROLS,
            WidgetryWindowBackground::Theme,
            theme::main_window_colors(),
            bsn_list! {
                {title_bar}--
                on(apply_title_bar_gradient)
            },
            bsn_list! { @crate::hide_button::scene(portrait) },
            bsn_list! {
                @workspace(sidebar, content)
            }
        )
        template(|_| Ok(TabGroup::new(0)))
        template(move |context| {
            let material = context.entity.world_scope(|world| {
                world.resource_mut::<Assets<WindowBackground>>()
                    .add(WindowBackground::new(image.clone(), shader.clone()))
            });
            Ok(MaterialNode(material))
        })
    }
}

fn apply_title_bar_gradient(ready: On<Ready>, parents: Query<&ChildOf>, mut commands: Commands) {
    // The content slot is nested inside the bar, so apply the gradients to the bar itself.
    let title_bar = parents
        .get(ready.entity)
        .and_then(|slot| parents.get(slot.parent()))
        .unwrap_or_else(|error| panic!("Main window title bar is missing: {error}"))
        .parent();
    commands.entity(title_bar).insert((
        Name::new("MainTitleBar"),
        theme::main_window_title_bar_gradients(),
    ));
}

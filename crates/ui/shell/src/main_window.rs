use crate::{background::WindowBackground, workspace::workspace};
use agentelier_ui_runtime::window::FIXED_WINDOW_CONTROLS;
use agentelier_ui_theme as theme;
use bevy::{input_focus::tab_navigation::TabGroup, prelude::*, scene::Ready, shader::Shader};
use bevy_widgetry::window::{WidgetryWindowBackground, widgetry_window};

pub fn main_window(
    target: Entity,
    camera: Entity,
    background: (Handle<Image>, Handle<Shader>),
    title_bar: Box<dyn SceneList>,
    sidebar: Box<dyn SceneList>,
    content: Box<dyn SceneList>,
) -> impl Scene {
    let (image, shader) = background;
    bsn! {
        @widgetry_window(
            target,
            camera,
            FIXED_WINDOW_CONTROLS,
            WidgetryWindowBackground::Theme,
            theme::main_window_colors(),
            bsn_list! {
                {title_bar}--
                on(apply_title_bar_gradient)
            },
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

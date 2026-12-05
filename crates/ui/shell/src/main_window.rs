use crate::{background::WindowBackground, workspace::workspace};
use agentelier_ui_runtime::window::FIXED_WINDOW_CONTROLS;
use agentelier_ui_theme as theme;
use bevy::{input_focus::tab_navigation::TabGroup, prelude::*, shader::Shader};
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
            title_bar,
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

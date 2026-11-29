use crate::{assets, theme};
use bevy::{prelude::*, render::render_resource::AsBindGroup, shader::ShaderRef};

#[derive(AsBindGroup, Asset, TypePath, Clone)]
pub(super) struct WindowBackground {
    #[texture(0)]
    #[sampler(1)]
    image: Handle<Image>,
    #[uniform(2)]
    base_srgb: Vec4,
}

impl UiMaterial for WindowBackground {
    fn fragment_shader() -> ShaderRef {
        assets::window_background_shader().into()
    }
}

impl WindowBackground {
    pub(super) fn new(server: &AssetServer) -> Self {
        Self {
            image: assets::main_window_background(server),
            base_srgb: Vec4::from_array(theme::WORKSPACE.to_srgba().to_f32_array()),
        }
    }
}

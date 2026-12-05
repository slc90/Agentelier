use agentelier_ui_theme as theme;
use bevy::{
    prelude::*,
    render::render_resource::{AsBindGroup, RenderPipelineDescriptor},
    shader::Shader,
    ui_render::ui_material::UiMaterialKey,
};

#[derive(AsBindGroup, Asset, TypePath, Clone)]
#[bind_group_data(BackgroundShader)]
pub(super) struct WindowBackground {
    #[texture(0)]
    #[sampler(1)]
    image: Handle<Image>,
    #[uniform(2)]
    base_srgb: Vec4,
    shader: Handle<Shader>,
}

#[derive(Clone, Eq, Hash, PartialEq)]
pub(super) struct BackgroundShader(Handle<Shader>);

impl From<&WindowBackground> for BackgroundShader {
    fn from(background: &WindowBackground) -> Self {
        Self(background.shader.clone())
    }
}

impl UiMaterial for WindowBackground {
    fn specialize(descriptor: &mut RenderPipelineDescriptor, key: UiMaterialKey<Self>) {
        let fragment = descriptor
            .fragment
            .as_mut()
            .unwrap_or_else(|| panic!("Window background pipeline needs a fragment stage"));
        fragment.shader = key.bind_group_data.0;
    }
}

impl WindowBackground {
    pub(super) fn new(image: Handle<Image>, shader: Handle<Shader>) -> Self {
        Self {
            image,
            base_srgb: Vec4::from_array(theme::WORKSPACE.to_srgba().to_f32_array()),
            shader,
        }
    }
}

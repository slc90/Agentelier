use agentelier_ui_theme as theme;
use bevy::{
    prelude::*,
    render::render_resource::{AsBindGroup, RenderPipelineDescriptor},
    shader::Shader,
    ui_render::ui_material::UiMaterialKey,
};

pub const SPLASH_MINT: Color = Color::srgb_u8(219, 235, 223);

#[derive(AsBindGroup, Asset, TypePath, Clone)]
#[bind_group_data(BackgroundShader)]
pub struct WindowBackground {
    #[texture(0)]
    #[sampler(1)]
    image: Handle<Image>,
    #[uniform(2)]
    base_srgb: Vec4,
    #[uniform(3)]
    splash_mint: Vec4,
    #[uniform(4)]
    portrait_progress: f32,
    #[uniform(5)]
    workspace_reveal: Vec2,
    #[uniform(6)]
    sidebar_srgb: Vec4,
    shader: Handle<Shader>,
}

#[derive(Clone, Eq, Hash, PartialEq)]
pub struct BackgroundShader(Handle<Shader>);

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
    pub fn new(image: Handle<Image>, shader: Handle<Shader>) -> Self {
        Self {
            image,
            base_srgb: Vec4::from_array(theme::WORKSPACE.to_srgba().to_f32_array()),
            splash_mint: Vec4::ZERO,
            portrait_progress: 0.0,
            workspace_reveal: Vec2::ZERO,
            sidebar_srgb: Vec4::from_array(theme::SIDEBAR.to_srgba().to_f32_array()),
            shader,
        }
    }

    pub fn splash(image: Handle<Image>, shader: Handle<Shader>) -> Self {
        let mut background = Self::new(image, shader);
        background.splash_mint = Vec4::from_array(SPLASH_MINT.to_srgba().to_f32_array());
        background
    }

    pub fn set_portrait_progress(&mut self, progress: f32) {
        self.portrait_progress = progress;
    }

    pub fn reveal_workspace(&mut self, progress: f32, sidebar_right: f32) {
        self.workspace_reveal = Vec2::new(progress, sidebar_right);
    }
}

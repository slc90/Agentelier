use crate::{PortraitPose, PortraitTarget};
use agentelier_ui_theme as theme;
use bevy::{
    prelude::*,
    render::render_resource::{AsBindGroup, RenderPipelineDescriptor},
    shader::Shader,
    ui_render::ui_material::UiMaterialKey,
};

#[derive(Clone)]
pub struct WorkspaceArt {
    pub image: Handle<Image>,
    pub shader: Handle<Shader>,
}

#[derive(AsBindGroup, Asset, TypePath, Clone)]
#[bind_group_data(BackgroundShader)]
pub(super) struct WindowBackground {
    #[texture(0)]
    #[sampler(1)]
    image: Handle<Image>,
    #[uniform(2)]
    base_srgb: Vec4,
    #[uniform(3)]
    pub(super) light: Vec4,
    #[texture(4)]
    portrait: Handle<Image>,
    #[uniform(5)]
    pub(super) glow: f32,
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
    pub(super) fn new(art: WorkspaceArt, portrait: Handle<Image>, light: Vec4) -> Self {
        Self {
            image: art.image,
            glow: 0.,
            base_srgb: Vec4::from_array(theme::WORKSPACE.to_srgba().to_f32_array()),
            light,
            portrait,
            shader: art.shader,
        }
    }
}

pub fn surface(art: WorkspaceArt) -> impl Scene {
    bsn! {
        template(move |context| {
            let material = context.entity.world_scope(|world| {
                let portrait = world.resource::<PortraitTarget>().image.clone();
                let light = world.resource::<PortraitPose>().light;
                world.resource_mut::<Assets<WindowBackground>>()
                    .add(WindowBackground::new(art.clone(), portrait, light))
            });
            Ok(MaterialNode(material))
        })
    }
}

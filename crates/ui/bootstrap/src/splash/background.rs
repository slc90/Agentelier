use agentelier_ui_assets as assets;
use bevy::{prelude::*, render::render_resource::AsBindGroup, shader::ShaderRef};

pub(super) const NIGHT: Color = Color::srgb_u8(23, 21, 62);

pub(super) struct Composition {
    pub(super) viewport: Vec2,
    pub(super) crop: Vec4,
}

impl Composition {
    pub(super) fn new(viewport: Vec2) -> Self {
        const ARTBOARD: Vec2 = Vec2::new(1920.0, 1080.0);
        const FOCUS: Vec2 = Vec2::new(0.68, 0.58);
        let scale = viewport / ARTBOARD;
        let span = scale / scale.max_element();
        let origin = (Vec2::ONE - span) * FOCUS;
        Self {
            viewport,
            crop: Vec4::new(origin.x, origin.y, span.x, span.y),
        }
    }
}

#[derive(AsBindGroup, Asset, TypePath, Clone)]
pub(super) struct SplashBackground {
    #[texture(0)]
    #[sampler(1)]
    image: Handle<Image>,
    #[uniform(2)]
    crop: Vec4,
    #[uniform(3)]
    night: Vec4,
    #[uniform(4)]
    pub(super) portrait: f32,
    #[uniform(5)]
    pub(super) reveal: f32,
}

impl SplashBackground {
    pub(super) fn new(image: Handle<Image>, composition: &Composition) -> Self {
        Self {
            image,
            crop: composition.crop,
            night: Vec4::from_array(NIGHT.to_linear().to_f32_array()),
            portrait: 0.0,
            reveal: 0.0,
        }
    }
}

impl UiMaterial for SplashBackground {
    fn fragment_shader() -> ShaderRef {
        assets::splash_background_shader().into()
    }
}

use agentelier_ui_assets as assets;
use bevy::{
    camera::{
        CameraOutputMode, RenderTarget,
        visibility::{NoFrustumCulling, RenderLayers},
    },
    mesh::MeshTag,
    prelude::*,
    render::render_resource::AsBindGroup,
    shader::ShaderRef,
    sprite_render::{AlphaMode2d, Material2d, MeshMaterial2d},
    window::WindowRef,
};

const ROWS: u32 = 3;
const GLYPHS_PER_ROW: u32 = 16;
const GLYPH_LAYER: usize = 31;

pub(super) struct Glyphs {
    pub(super) camera: Entity,
    material: Handle<GlyphMaterial>,
}

impl Glyphs {
    pub(super) fn attach(world: &mut World, window: Entity, size: UVec2) -> Self {
        let layers = RenderLayers::layer(GLYPH_LAYER);
        let camera = world
            .spawn((
                Name::new("StartupGlyphCamera"),
                Camera2d,
                // Share the single-sample target written by the portrait UI pass.
                Msaa::Off,
                Camera {
                    order: 1,
                    clear_color: ClearColorConfig::None,
                    output_mode: CameraOutputMode::Write {
                        blend_state: None,
                        clear_color: ClearColorConfig::None,
                    },
                    ..default()
                },
                RenderTarget::Window(WindowRef::Entity(window)),
                layers.clone(),
            ))
            .id();
        let material = world
            .resource_mut::<Assets<GlyphMaterial>>()
            .add(GlyphMaterial {
                viewport: size.as_vec2(),
                image_size: size.as_vec2(),
                progress: 0.0,
                columns: GLYPHS_PER_ROW,
            });
        let mesh = world
            .resource_mut::<Assets<Mesh>>()
            .add(Rectangle::new(1.0, 1.0));
        for index in 0..ROWS * GLYPHS_PER_ROW {
            world.spawn((
                Mesh2d(mesh.clone()),
                MeshMaterial2d(material.clone()),
                MeshTag::new(index),
                NoFrustumCulling,
                layers.clone(),
                ChildOf(camera),
            ));
        }
        Self { camera, material }
    }

    pub(super) fn animate(
        &self,
        materials: &mut Assets<GlyphMaterial>,
        image_size: Vec2,
        progress: f32,
    ) {
        let mut material = materials
            .get_mut(&self.material)
            .unwrap_or_else(|| panic!("Missing startup glyph material"));
        material.image_size = image_size;
        material.progress = progress;
    }
}

#[derive(Asset, TypePath, AsBindGroup, Clone)]
pub(super) struct GlyphMaterial {
    #[uniform(0)]
    viewport: Vec2,
    #[uniform(0)]
    image_size: Vec2,
    #[uniform(0)]
    progress: f32,
    #[uniform(0)]
    columns: u32,
}

impl Material2d for GlyphMaterial {
    fn vertex_shader() -> ShaderRef {
        assets::splash_glyph_shader().into()
    }

    fn fragment_shader() -> ShaderRef {
        assets::splash_glyph_shader().into()
    }

    fn alpha_mode(&self) -> AlphaMode2d {
        AlphaMode2d::Blend
    }
}

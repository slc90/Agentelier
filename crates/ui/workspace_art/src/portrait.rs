mod model;

use crate::PortraitPose;
use bevy::{
    asset::{
        AssetPath, LoadState, RecursiveDependencyLoadState, RenderAssetUsages, UntypedAssetId,
    },
    camera::{RenderTarget, visibility::RenderLayers},
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat, TextureUsages},
};
use model::{PortraitLoader, PortraitModel};

const CANVAS_SIZE: UVec2 = UVec2::new(1920, 1080);
const PORTRAIT_LAYER: usize = 1;

#[derive(Resource)]
pub struct PortraitTarget {
    pub(super) image: Handle<Image>,
    model: Handle<PortraitModel>,
    assistant: Entity,
}

impl PortraitTarget {
    pub fn model_id(&self) -> UntypedAssetId {
        self.model.id().untyped()
    }
}

#[derive(Component)]
struct PortraitCamera;

pub(super) fn install(app: &mut App, path: AssetPath<'static>) {
    app.init_asset::<PortraitModel>()
        .init_asset_loader::<PortraitLoader>()
        .add_systems(
            PreStartup,
            (move |server: Res<AssetServer>| server.load(path.clone())).pipe(prepare),
        )
        .add_systems(Update, load_mesh);
}

fn prepare(
    In(model): In<Handle<PortraitModel>>,
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
) {
    // The portrait camera clears this attachment before drawing every frame.
    let mut target = Image::new_uninit(
        Extent3d {
            width: CANVAS_SIZE.x,
            height: CANVAS_SIZE.y,
            ..default()
        },
        TextureDimension::D2,
        TextureFormat::Bgra8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    target.texture_descriptor.usage =
        TextureUsages::TEXTURE_BINDING | TextureUsages::RENDER_ATTACHMENT;
    let image = images.add(target);
    let layers = RenderLayers::layer(PORTRAIT_LAYER);
    commands.spawn((
        Name::new("WatercolorCamera"),
        PortraitCamera,
        Camera2d,
        Camera {
            order: -1,
            is_active: true,
            clear_color: ClearColorConfig::Custom(Color::NONE),
            ..default()
        },
        RenderTarget::Image(image.clone().into()),
        Msaa::Off,
        layers.clone(),
    ));
    let assistant = commands
        .spawn((Name::new("WatercolorAssistant"), layers))
        .id();
    commands.insert_resource(PortraitTarget {
        image,
        model,
        assistant,
    });
}

fn load_mesh(
    mut events: MessageReader<AssetEvent<PortraitModel>>,
    server: Res<AssetServer>,
    mut target: ResMut<PortraitTarget>,
    mut models: ResMut<Assets<PortraitModel>>,
    mut materials: ResMut<Assets<ColorMaterial>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut commands: Commands,
    pose: Res<PortraitPose>,
) {
    let id = target.model.id();
    if let Some(
        (LoadState::Failed(error), _, _) | (_, _, RecursiveDependencyLoadState::Failed(error)),
    ) = server.get_load_states(id)
    {
        panic!("Could not load the watercolor portrait: {error}");
    }
    if !events
        .read()
        .any(|event| event.is_loaded_with_dependencies(id))
    {
        return;
    }
    let model = models
        .get_mut_untracked(id)
        .unwrap_or_else(|| panic!("Loaded watercolor portrait is missing"));
    let mut geometry = model.mesh();
    model.deform(&mut geometry, &pose);
    let mesh = meshes.add(geometry);
    commands.entity(target.assistant).insert((
        Mesh2d(mesh.clone()),
        MeshMaterial2d(materials.add(model.texture.clone())),
        model.transform(),
    ));
    model.mesh_handle = Some(mesh);
    target.set_changed();
}

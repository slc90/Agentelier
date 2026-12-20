mod model;

use crate::{PortraitPose, background::WindowBackground};
use bevy::{
    asset::{
        AssetEventSystems, AssetPath, LoadState, RecursiveDependencyLoadState, RenderAssetUsages,
        UntypedAssetId,
    },
    camera::{RenderTarget, visibility::RenderLayers},
    prelude::*,
    render::{
        Extract, ExtractSchedule, RenderApp,
        mesh::allocator::MeshAllocator,
        render_resource::{BufferSize, Extent3d, TextureDimension, TextureFormat, TextureUsages},
        renderer::RenderQueue,
    },
    window::{PrimaryWindow, WindowOccluded},
    winit::{UpdateMode, WinitSettings},
};
use model::{PortraitLoader, PortraitModel};
use std::time::Duration;

const CANVAS_SIZE: UVec2 = UVec2::new(1920, 1080);
const PORTRAIT_LAYER: usize = 1;
const PORTRAIT_TICK: Duration = Duration::from_nanos(1_000_000_000 / 60);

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
        .add_systems(Update, load_mesh)
        .add_systems(PostUpdate, animate.before(AssetEventSystems))
        .add_systems(Last, refresh);
    app.sub_app_mut(RenderApp)
        .add_systems(ExtractSchedule, upload_pose);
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
            is_active: false,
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
    let mesh = meshes.add(model.mesh());
    commands.entity(target.assistant).insert((
        Mesh2d(mesh.clone()),
        MeshMaterial2d(materials.add(model.texture.clone())),
        model.transform(),
    ));
    model.mesh_handle = Some(mesh);
    target.set_changed();
}

fn animate(
    primary: Single<(Entity, &Window), With<PrimaryWindow>>,
    mut events: MessageReader<WindowOccluded>,
    mut occluded: Local<bool>,
    mut camera: Single<&mut Camera, With<PortraitCamera>>,
    mut target: ResMut<PortraitTarget>,
    pose: Res<PortraitPose>,
    mut models: ResMut<Assets<PortraitModel>>,
    mut meshes: ResMut<Assets<Mesh>>,
    background: Single<&MaterialNode<WindowBackground>>,
    mut materials: ResMut<Assets<WindowBackground>>,
) {
    for event in events.read() {
        if event.window == primary.0 {
            *occluded = event.occluded;
        }
    }
    let visible = primary.1.visible && !*occluded;
    let resumed = !camera.is_active && visible;
    if camera.is_active != visible {
        camera.is_active = visible;
    }
    if !visible || !(resumed || pose.is_changed() || target.is_changed()) {
        return;
    }
    let Some(model) = models.get_mut_untracked(&target.model) else {
        return;
    };
    let Some(handle) = &model.mesh_handle else {
        return;
    };
    // Only positions and colors change. A tracked edit would cause Bevy to free
    // and rebuild the vertex and index allocations for every pose.
    let mesh = meshes
        .get_mut_untracked(handle)
        .unwrap_or_else(|| panic!("Watercolor portrait lost its geometry"));
    model.deform(mesh, &pose);
    target.set_changed();
    let mut background = materials
        .get_mut(&background.0)
        .unwrap_or_else(|| panic!("Watercolor portrait lost its background material"));
    background.light = pose.light;
    background.glow = pose.glow;
}

fn upload_pose(
    target: Extract<Res<PortraitTarget>>,
    models: Extract<Res<Assets<PortraitModel>>>,
    meshes: Extract<Res<Assets<Mesh>>>,
    allocator: Res<MeshAllocator>,
    queue: Res<RenderQueue>,
) {
    if !target.is_changed() {
        return;
    }
    let Some(handle) = models
        .get(&target.model)
        .and_then(|m| m.mesh_handle.as_ref())
    else {
        return;
    };
    // On first load and hot reload Bevy uploads the full new mesh after extraction.
    let Some(slice) = allocator.mesh_vertex_slice(&handle.id()) else {
        return;
    };
    let mesh = meshes
        .get(handle)
        .unwrap_or_else(|| panic!("Watercolor portrait lost its geometry"));
    let offset = u64::from(slice.range.start) * mesh.get_vertex_size();
    let size = BufferSize::new(mesh.get_vertex_buffer_size() as u64)
        .unwrap_or_else(|| panic!("Empty watercolor portrait mesh"));
    let mut buffer = queue
        .write_buffer_with(slice.buffer, offset, size)
        .unwrap_or_else(|| panic!("Unable to upload the watercolor portrait pose"));
    mesh.write_packed_vertex_buffer_data(buffer.slice(..));
}

fn refresh(
    camera: Single<&Camera, With<PortraitCamera>>,
    mut settings: ResMut<WinitSettings>,
    mut previous: Local<Option<WinitSettings>>,
) {
    // Direct startup temporarily owns the event loop until the first visible frame.
    if camera.is_active && previous.is_none() && settings.focused_mode != UpdateMode::Continuous {
        let animated = WinitSettings {
            focused_mode: UpdateMode::reactive(PORTRAIT_TICK),
            unfocused_mode: UpdateMode::reactive_low_power(PORTRAIT_TICK),
        };
        *previous = Some(std::mem::replace(&mut *settings, animated));
    } else if !camera.is_active
        && let Some(original) = previous.take()
        // Do not undo the shutdown cadence when hiding and quitting in the same frame.
        && settings.focused_mode == UpdateMode::reactive(PORTRAIT_TICK)
        && settings.unfocused_mode == UpdateMode::reactive_low_power(PORTRAIT_TICK)
    {
        *settings = original;
    }
}

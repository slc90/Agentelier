use crate::{action::LocalActions, canvas::CanvasRedraw, canvas3d};
use agentelier_ui_agent_host::{MountedReplyArtifact, MountedSlider};
use agentelier_ui_runtime::brp::{BrpError, Request, register_method};
use bevy::{camera::RenderTarget, prelude::*, render::renderer::RenderDevice, text::FontAtlasSet};
use schemars::JsonSchema;
use serde::Serialize;
use std::collections::BTreeMap;

pub(super) fn install(app: &mut App) {
    register_method(
        app,
        "chat_reply_resources",
        "Read mounted replies, canvas materials, global main-world assets and optional device allocator totals in bytes. CPU payloads exclude data moved to the render world.",
        snapshot,
    );
}

#[derive(Serialize, JsonSchema)]
struct DeviceMemory {
    allocations: usize,
    blocks: usize,
    allocated_bytes: u64,
    reserved_bytes: u64,
    by_label: BTreeMap<String, AllocationTotals>,
}

#[derive(Default, Serialize, JsonSchema)]
struct AllocationTotals {
    count: usize,
    bytes: u64,
}

#[derive(Serialize, JsonSchema)]
struct Resources {
    entities: usize,
    cameras: usize,
    image_targets: usize,
    artifacts: usize,
    sliders: usize,
    action_scripts: usize,
    canvases: usize,
    canvas_materials: usize,
    mesh3d_instances: usize,
    meshes: usize,
    mesh_data_bytes: usize,
    images: usize,
    image_data_bytes: usize,
    font_atlas_keys: usize,
    font_atlas_images: usize,
    font_atlas_bytes: u64,
    device: Option<DeviceMemory>,
}

fn snapshot(In(params): Request, world: &World) -> Result<Resources, BrpError> {
    params?;
    let meshes = world.resource::<Assets<Mesh>>();
    let images = world.resource::<Assets<Image>>();
    let atlases = world.resource::<FontAtlasSet>();
    let mut mesh_data_bytes = 0;
    for (_, mesh) in meshes.iter() {
        // Render-only assets retain an ID after extraction, but no longer own these bytes.
        if let Ok(attributes) = mesh.try_attributes() {
            mesh_data_bytes += attributes
                .map(|(_, data)| data.get_bytes().len())
                .sum::<usize>();
        }
        if let Ok(Some(indices)) = mesh.try_indices_option() {
            mesh_data_bytes += match indices {
                bevy::mesh::Indices::U16(values) => size_of_val(values.as_slice()),
                bevy::mesh::Indices::U32(values) => size_of_val(values.as_slice()),
            };
        }
    }
    let device = world
        .resource::<RenderDevice>()
        .wgpu_device()
        .generate_allocator_report();
    let mut counts = Resources {
        entities: 0,
        cameras: 0,
        image_targets: 0,
        artifacts: 0,
        sliders: 0,
        action_scripts: 0,
        canvases: 0,
        canvas_materials: canvas3d::material_count(world),
        mesh3d_instances: 0,
        meshes: meshes.len(),
        mesh_data_bytes,
        images: images.len(),
        image_data_bytes: images
            .iter()
            .filter_map(|(_, image)| image.data.as_ref())
            .map(Vec::len)
            .sum(),
        font_atlas_keys: atlases.len(),
        font_atlas_images: atlases.values().map(Vec::len).sum(),
        font_atlas_bytes: atlases.total_bytes(images),
        device: device.map(|report| {
            let allocations = report.allocations.len();
            let mut by_label = BTreeMap::<String, AllocationTotals>::new();
            for allocation in report.allocations {
                let totals = by_label.entry(allocation.name).or_default();
                totals.count += 1;
                totals.bytes += allocation.size;
            }
            DeviceMemory {
                allocations,
                blocks: report.blocks.len(),
                allocated_bytes: report.total_allocated_bytes,
                reserved_bytes: report.total_reserved_bytes,
                by_label,
            }
        }),
    };
    for entity in world.iter_entities() {
        counts.entities += 1;
        if entity.contains::<Camera>() {
            counts.cameras += 1;
            if entity
                .get::<RenderTarget>()
                .and_then(RenderTarget::as_image)
                .is_some()
            {
                counts.image_targets += 1;
            }
        }
        counts.artifacts += usize::from(entity.contains::<MountedReplyArtifact>());
        counts.sliders += usize::from(entity.contains::<MountedSlider>());
        counts.action_scripts += usize::from(entity.contains::<LocalActions>());
        counts.canvases += usize::from(entity.contains::<CanvasRedraw>());
        counts.mesh3d_instances += usize::from(entity.contains::<Mesh3d>());
    }
    Ok(counts)
}

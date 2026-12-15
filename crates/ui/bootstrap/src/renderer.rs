pub(super) mod font_atlases;
pub(super) mod fonts;
pub(super) mod on_demand;

use agentelier_ui_runtime::diagnostics;
use bevy::{
    asset::RenderAssetUsages,
    image::ImageLoaderSettings,
    prelude::*,
    render::{
        renderer::{RenderAdapter, RenderAdapterInfo, RenderDevice, RenderInstance, RenderQueue},
        settings::{RenderCreation, WgpuSettings},
    },
};
use wgpu::{
    Backends, DeviceDescriptor, DeviceType, Dx12SwapchainKind, Features, Instance,
    InstanceDescriptor, MemoryHints, RequestAdapterOptions,
};

// DX12 reserves the entire shader-visible heap at device creation, including
// validation metadata for unused slots. Leave headroom for concurrent UI windows.
const DESCRIPTOR_CAPACITY: u32 = 65_536;
const MIB: u64 = 1024 * 1024;

pub(super) fn background_settings(settings: &mut ImageLoaderSettings) {
    settings.asset_usage = RenderAssetUsages::RENDER_WORLD;
}

pub(super) async fn create() -> Result<RenderCreation> {
    let settings = WgpuSettings::default();
    let mut descriptor = InstanceDescriptor::new_without_display_handle();
    descriptor.backends = Backends::DX12;
    descriptor.flags = settings.instance_flags;
    descriptor.memory_budget_thresholds = settings.instance_memory_budget_thresholds;
    descriptor.backend_options.dx12.shader_compiler = settings.dx12_shader_compiler;
    // Transparent Widgetry windows need DirectComposition even when launched directly.
    descriptor.backend_options.dx12.presentation_system = Dx12SwapchainKind::DxgiFromVisual;
    let instance = Instance::new(descriptor);
    let adapter = instance
        .request_adapter(&RequestAdapterOptions {
            power_preference: settings.power_preference,
            ..default()
        })
        .await
        .map_err(diagnostics::operation)?;
    let info = adapter.get_info();
    let mut features = adapter.features() - Features::all_experimental_mask();
    if info.device_type == DeviceType::DiscreteGpu {
        features.remove(Features::MAPPABLE_PRIMARY_BUFFERS);
    }
    let mut limits = adapter.limits();
    limits.max_non_sampler_bindings = limits.max_non_sampler_bindings.min(DESCRIPTOR_CAPACITY);
    let (device, queue) = adapter
        .request_device(&DeviceDescriptor {
            label: Some("Lumi"),
            required_features: features,
            required_limits: limits,
            // Keep small UI resources pooled. Large artwork and render targets can
            // use dedicated blocks instead of growing the long-lived upload pools.
            memory_hints: MemoryHints::Manual {
                suballocated_device_memory_block_size: 8 * MIB..16 * MIB,
            },
            ..default()
        })
        .await
        .map_err(diagnostics::operation)?;
    Ok(RenderCreation::manual(
        RenderDevice::from(device),
        RenderQueue::new(queue),
        RenderAdapterInfo::new(info),
        RenderAdapter::new(adapter),
        RenderInstance::new(instance),
    ))
}

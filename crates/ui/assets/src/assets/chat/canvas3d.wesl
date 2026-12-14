import bevy_pbr::render::forward_io::VertexOutput;

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> pigment: vec4<f32>;

@fragment
fn fragment(mesh: VertexOutput) -> @location(0) vec4<f32> {
    @if(VERTEX_COLORS)
    return vec4(pigment.rgb * mesh.color.rgb, 1.0);
    @else
    return vec4(pigment.rgb, 1.0);
}

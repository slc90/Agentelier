import bevy_sprite_render::mesh2d::{functions::get_tag, vertex_input::{Vertex, decompress_vertex}};

struct Motion {
    viewport: vec2<f32>,
    image_size: vec2<f32>,
    progress: f32,
    columns: u32,
}

@group(2) @binding(0) var<uniform> motion: Motion;

const GLYPH_ROWS = array<array<u32, 7>, 10>(
    array<u32, 7>(14u, 17u, 19u, 21u, 25u, 17u, 14u),
    array<u32, 7>(4u, 12u, 4u, 4u, 4u, 4u, 14u),
    array<u32, 7>(17u, 17u, 10u, 4u, 10u, 17u, 17u),
    array<u32, 7>(2u, 4u, 8u, 16u, 8u, 4u, 2u),
    array<u32, 7>(8u, 4u, 2u, 1u, 2u, 4u, 8u),
    array<u32, 7>(1u, 1u, 2u, 4u, 8u, 16u, 16u),
    array<u32, 7>(0u, 31u, 0u, 0u, 0u, 31u, 0u),
    array<u32, 7>(0u, 4u, 4u, 31u, 4u, 4u, 0u),
    array<u32, 7>(6u, 8u, 8u, 16u, 8u, 8u, 6u),
    array<u32, 7>(12u, 2u, 2u, 1u, 2u, 2u, 12u),
);

struct GlyphVertex {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) glyph: u32,
    @location(2) @interpolate(flat) opacity: f32,
}

@vertex
fn vertex(vertex_in: Vertex) -> GlyphVertex {
    let index = get_tag(vertex_in.instance_index);
    let cell = decompress_vertex(vertex_in, vertex_in.instance_index).uv;
    let column = f32(index % motion.columns);
    let row = f32(index / motion.columns);
    let delay = column * 0.012 + row * 0.038;
    let age = saturate((motion.progress - delay) / 0.72);
    let travel = 1.0 - pow(1.0 - age, 1.65);
    let spread = vec2(0.48 + row * 0.035, 0.34 + row * 0.058);
    // Work in the background image's coordinates to share the same cover crop as the portrait.
    let palm = vec2(0.582, 0.755);
    let point = palm + vec2(-spread.x * travel, -spread.y * travel * travel + 0.10 * sin(travel * 3.14159));
    let cover = motion.viewport / motion.image_size;
    let uv = vec2(0.5) + (point - vec2(0.5)) * max(cover.x, cover.y) / cover;
    let height = clamp(motion.viewport.y * 0.009, 8.0, 18.0);
    let size = vec2(height * (5.0 / 7.0), height) / motion.viewport;
    let pixel = uv + (cell - vec2(0.5)) * size;

    var out: GlyphVertex;
    out.position = vec4(pixel * vec2(2.0, -2.0) + vec2(-1.0, 1.0), 0.5, 1.0);
    out.uv = cell;
    out.glyph = (index * 7u + index / 3u) % 10u;
    out.opacity = smoothstep(0.0, 0.16, age) * (1.0 - smoothstep(0.52, 1.0, age));
    return out;
}

@fragment
fn fragment(in: GlyphVertex) -> @location(0) vec4<f32> {
    let cell = vec2<u32>(min(in.uv * vec2(5.0, 7.0), vec2(4.999, 6.999)));
    let bit = (GLYPH_ROWS[in.glyph][cell.y] >> (4u - cell.x)) & 1u;
    return vec4(0.09, 0.34, 0.23, f32(bit) * in.opacity * 0.84);
}

import bevy_sprite_render::mesh2d::{functions::get_tag, vertex_input::{Vertex, decompress_vertex}};

struct Motion {
    crop: vec4<f32>,
    viewport: vec2<f32>,
    progress: f32,
}

@group(2) @binding(0) var<uniform> motion: Motion;

struct GlyphVertex {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) opacity: f32,
    @location(2) @interpolate(flat) tilt: f32,
}

fn curve(a: vec2<f32>, b: vec2<f32>, c: vec2<f32>, t: f32) -> vec2<f32> {
    return mix(mix(a, b, t), mix(b, c, t), t);
}

fn drift(age: f32, seed: f32) -> vec2<f32> {
    let rise = saturate(age * 2.0);
    let page = vec2(0.532, 0.872);
    let star = vec2(0.442, 0.492);
    let arc = vec2(0.364, 0.663);
    let light = curve(page, arc, star, rise);
    let source = (light - motion.crop.xy) / motion.crop.zw;
    // Reflect the control point across the star to join the curves without a kink.
    let bend = source + (star - arc) / motion.crop.zw;
    let t = saturate(age * 2.0 - 1.0);
    let travel = t + t * t * (1.0 - t);
    let destination = vec2(max(0.18, source.x) * (0.11 + seed * 0.61), 0.12 + 0.44 * fract(seed * 7.3));
    let spread = sin(age * 3.141593) * (seed - 0.5);
    return curve(source, bend, destination, travel) + vec2(spread * 0.05, spread * 0.07);
}

@vertex
fn vertex(vertex_in: Vertex) -> GlyphVertex {
    let index = get_tag(vertex_in.instance_index);
    let cell = decompress_vertex(vertex_in, vertex_in.instance_index).uv;
    let seed = fract(f32(index) * 0.618034);
    let delay = fract(f32(index) * 0.3473) * 0.31;
    let age = saturate((motion.progress - delay) / 0.69);
    let pulse = smoothstep(0.0, 0.19, age) * (1.0 - smoothstep(0.68, 1.0, age));
    let diameter = clamp(motion.viewport.y * 0.032, 18.0, 64.0);
    let size = diameter * (0.17 + 0.90 * seed * seed) * (0.62 + 0.38 * pulse);
    let uv = drift(age, seed) + (cell - vec2(0.5)) * size / motion.viewport;

    var out: GlyphVertex;
    out.position = vec4(uv * vec2(2.0, -2.0) + vec2(-1.0, 1.0), 0.5, 1.0);
    out.uv = cell;
    out.opacity = pulse * (0.60 + 0.40 * seed);
    out.tilt = (age - 0.5) * 1.3 + (seed - 0.5);
    return out;
}

@fragment
fn fragment(in: GlyphVertex) -> @location(0) vec4<f32> {
    let p = 2.0 * in.uv - vec2(1.0);
    let axis = vec2(cos(in.tilt), sin(in.tilt));
    let ray = abs(vec2(dot(p, axis), dot(p, vec2(-axis.y, axis.x))));
    let points = sqrt(ray.x) + sqrt(ray.y);
    let star = 1.0 - smoothstep(0.84, 1.04, points);
    let halo = 1.0 - smoothstep(0.0, 1.0, length(p));
    let color = mix(vec3(1.0, 0.38, 0.06), vec3(1.0, 0.91, 0.59), star);
    return vec4(color, in.opacity * max(star, 0.46 * halo));
}

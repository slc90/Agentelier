import bevy_ui_render::ui_vertex_output::UiVertexOutput;

@group(1) @binding(0) var image: texture_2d<f32>;
@group(1) @binding(1) var image_sampler: sampler;
@group(1) @binding(2) var<uniform> crop: vec4<f32>;
@group(1) @binding(3) var<uniform> night: vec4<f32>;
@group(1) @binding(4) var<uniform> portrait: f32;
@group(1) @binding(5) var<uniform> reveal: f32;

const PAGE = vec2(0.532, 0.872);
const STAR = vec2(0.442, 0.492);
const EYE = vec2(0.777, 0.431);
const GOLD = vec3(1.0, 0.54, 0.13);

fn wash(delta: vec2<f32>, size: vec2<f32>, delay: f32) -> f32 {
    let t = smoothstep(delay, delay + 0.49, portrait);
    let d = length(delta / size);
    return t * (1.0 - smoothstep(0.15 * t, 0.28 + t, d));
}

@fragment
fn fragment(in: UiVertexOutput) -> @location(0) vec4<f32> {
    let uv = crop.xy + in.uv * crop.zw;
    let paint = textureSample(image, image_sampler, uv).rgb;
    let book = wash(uv - PAGE, vec2(0.42, 0.29), 0.0);
    let star = wash(uv - STAR, vec2(0.14, 0.30), 0.12);
    let face = wash(uv - EYE, vec2(0.31, 0.45), 0.24);
    let room = smoothstep(0.32, 1.0, portrait);
    let light = max(max(book, star), max(face, room));
    let glow = GOLD * (0.16 * book + 0.10 * star) * (1.0 - room);
    let watercolor = mix(night.rgb, paint, light) + glow;

    // The light spreads from the binding and exposes the live window underneath.
    let origin = (PAGE - crop.xy) / crop.zw;
    let limit = length(max(origin, 1.0 - origin) * in.size);
    let radius = length((in.uv - origin) * in.size) / limit;
    let edge = mix(-0.14, 1.14, smoothstep(0.0, 1.0, reveal));
    let opacity = smoothstep(edge - 0.13, edge + 0.13, radius);
    let rim = 1.0 - smoothstep(0.0, 0.12, abs(radius - edge));
    return vec4(watercolor + GOLD * (0.12 * rim), opacity);
}

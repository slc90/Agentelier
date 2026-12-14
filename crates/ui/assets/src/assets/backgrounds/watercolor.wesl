import bevy_ui_render::ui::sd_inset_rounded_box;
import bevy_ui_render::ui_vertex_output::UiVertexOutput;

@group(1) @binding(0) var<uniform> cool: vec4<f32>;
@group(1) @binding(1) var<uniform> warm: vec4<f32>;
@group(1) @binding(2) var<uniform> corner: f32;

fn grain(p: vec2<f32>) -> f32 {
    let v = fract(vec3(p.xyx) * vec3(0.1031, 0.1030, 0.0973));
    let d = v + dot(v, v.yzx + 33.33);
    return fract((d.x + d.y) * d.z);
}

fn blot(p: vec2<f32>) -> f32 {
    let cell = floor(p);
    let f = smoothstep(vec2(0.0), vec2(1.0), fract(p));
    return mix(
        mix(grain(cell), grain(cell + vec2(1.0, 0.0)), f.x),
        mix(grain(cell + vec2(0.0, 1.0)), grain(cell + vec2(1.0)), f.x),
        f.y);
}

@fragment
fn fragment(in: UiVertexOutput) -> @location(0) vec4<f32> {
    let p = in.uv * in.size;
    let tooth = grain(floor(p));
    let bloom = blot(p * 0.011) + 0.38 * blot(p * 0.043) + 0.16 * blot(p * 0.165);
    let pigment = mix(cool, warm, smoothstep(0.22, 1.1, in.uv.x - 0.32 * in.uv.y + 0.54 * bloom));
    let d = sd_inset_rounded_box(p - 0.5 * in.size, in.size, in.border_radius_x, in.border_radius_y, in.border_widths);
    let rim = 1.0 - smoothstep(0.0, 5.0, abs(d + 2.0 * bloom));
    let pools = smoothstep(0.58, 1.35, bloom) + 0.16 * (1.0 - smoothstep(0.0, 0.08, abs(bloom - 0.94)));
    if corner != 0.0 {
        // Keep the middle clear. Follow the waterline with a broken second edge.
        let side = select(p.x, in.size.x - p.x, corner > 0.0);
        let reach = 1.0 - smoothstep(0.0, 95.0, length(vec2(side, p.y)));
        let tide = abs(d + 3.0 + 5.0 * bloom);
        let hairline = (1.0 - smoothstep(0.0, 1.6, tide)) * pools;
        let edge = 1.0 - smoothstep(0.0, 16.0 + 14.0 * bloom, -d);
        let wash = mix(pigment, select(cool, warm, corner > 0.0), reach);
        let density = 0.04 + 0.09 * tooth + 0.10 * pools + 0.26 * hairline
            + 0.47 * rim + edge * (0.24 * pools + 0.48 * reach);
        let opacity = wash.a * density * (1.0 - smoothstep(-0.5, 0.5, d));
        return vec4(wash.rgb, opacity);
    }
    let density = 0.16 + 0.22 * tooth + 0.56 * pools + 0.45 * rim;
    return vec4(pigment.rgb, pigment.a * density * (1.0 - smoothstep(-0.5, 0.5, d)));
}

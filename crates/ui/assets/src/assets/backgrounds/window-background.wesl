import bevy_ui_render::ui::sd_inset_rounded_box;
import bevy_ui_render::ui_vertex_output::UiVertexOutput;

@group(1) @binding(0) var image: texture_2d<f32>;
@group(1) @binding(1) var image_sampler: sampler;
@group(1) @binding(2) var<uniform> base_srgb: vec4<f32>;
@group(1) @binding(3) var<uniform> splash_mint: vec4<f32>;
@group(1) @binding(4) var<uniform> portrait_progress: f32;
@group(1) @binding(5) var<uniform> workspace_reveal: vec2<f32>;
@group(1) @binding(6) var<uniform> sidebar_srgb: vec4<f32>;

fn image_opacity(x: f32) -> f32 {
    let fade_begin = 0.28;
    let fade_middle = 0.42;
    let fade_peak = 0.74;
    let middle_opacity = 0.08;
    let peak_opacity = 0.33;
    let edge_opacity = 0.22;
    if x < fade_middle {
        return middle_opacity * saturate((x - fade_begin) / (fade_middle - fade_begin));
    }
    if x < fade_peak {
        return mix(middle_opacity, peak_opacity, (x - fade_middle) / (fade_peak - fade_middle));
    }
    return mix(peak_opacity, edge_opacity, (x - fade_peak) / (1.0 - fade_peak));
}

fn linear_to_srgb(color: vec3<f32>) -> vec3<f32> {
    return select(1.055 * pow(color, vec3(1.0 / 2.4)) - 0.055, color * 12.92, color <= vec3(0.0031308));
}

fn srgb_to_linear(color: vec3<f32>) -> vec3<f32> {
    return select(pow((color + 0.055) / 1.055, vec3(2.4)), color / 12.92, color <= vec3(0.04045));
}

fn detail(uv: vec2<f32>, center: vec2<f32>, size: vec2<f32>, delay: f32) -> f32 {
    let radius = 1.35 * smoothstep(delay, delay + 0.37, portrait_progress);
    let distance = length((uv - center) / size);
    return (1.0 - smoothstep(radius * 0.45, radius + 0.08, distance)) * smoothstep(delay, delay + 0.1, portrait_progress);
}

fn portrait_mask(uv: vec2<f32>) -> f32 {
    let eyes = detail(uv, vec2(0.70, 0.26), vec2(0.14, 0.23), 0.03);
    let ornament = detail(uv, vec2(0.79, 0.13), vec2(0.11, 0.20), 0.13);
    let hand = detail(uv, vec2(0.60, 0.76), vec2(0.16, 0.19), 0.28);
    let scene = smoothstep(0.40, 1.0, portrait_progress);
    return max(scene, max(eyes, max(ornament, hand)));
}

@fragment
fn fragment(in: UiVertexOutput) -> @location(0) vec4<f32> {
    let image_size = vec2<f32>(textureDimensions(image));
    let dimensions = in.size / image_size;
    let cover = max(dimensions.x, dimensions.y);
    let offset = in.uv - vec2(0.5);
    let image_uv = vec2(0.5) + offset * dimensions / cover;
    let pixel = textureSample(image, image_sampler, image_uv);
    // Match the preview's sRGB blend before returning linear color to the render target.
    let srgb = linear_to_srgb(pixel.rgb);
    let workspace_color = mix(base_srgb.rgb, srgb, image_opacity(in.uv.x) * pixel.a);
    let portrait_color = mix(splash_mint.rgb, srgb, portrait_mask(image_uv) * pixel.a);
    var color = mix(workspace_color, portrait_color, splash_mint.a);
    var opacity = 1.0;
    if workspace_reveal.x > 0.0 {
        let sidebar = in.uv.x <= workspace_reveal.y;
        let panel_position = select(
            (in.uv.x - workspace_reveal.y) / (1.0 - workspace_reveal.y),
            in.uv.x / workspace_reveal.y,
            sidebar,
        );
        let reveal = select((workspace_reveal.x - 0.32) / 0.68, workspace_reveal.x / 0.68, sidebar);
        let edge = 0.38 * (1.0 - panel_position) + 0.10 * (1.0 - in.uv.y);
        let panel = smoothstep(edge, edge + 0.22, reveal);
        let content = smoothstep(edge + 0.18, edge + 0.52, reveal);
        color = mix(color, select(workspace_color, sidebar_srgb.rgb, sidebar), panel);
        opacity = 1.0 - content;
    }
    // The default UI material pipeline supplies pixel insets in left, top, right, bottom order.
    let distance = sd_inset_rounded_box(offset * in.size, in.size, in.border_radius_x, in.border_radius_y, in.border_widths);
    let coverage = 1.0 - smoothstep(-0.5, 0.5, distance);
    return vec4(srgb_to_linear(color), coverage * opacity);
}

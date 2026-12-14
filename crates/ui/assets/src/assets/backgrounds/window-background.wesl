import bevy_ui_render::ui::sd_inset_rounded_box;
import bevy_ui_render::ui_vertex_output::UiVertexOutput;

@group(1) @binding(0) var image: texture_2d<f32>;
@group(1) @binding(1) var image_sampler: sampler;
@group(1) @binding(2) var<uniform> base_srgb: vec4<f32>;
@group(1) @binding(3) var<uniform> light: vec4<f32>;
@group(1) @binding(4) var portrait: texture_2d<f32>;
@group(1) @binding(5) var<uniform> lamplight: f32;

const GOLD = vec3(1.0, 0.68, 0.27);
const LAMP = vec2(1763.0, 194.0);
const CUP = vec2(1837.0, 788.0);

fn linear_to_srgb(color: vec3<f32>) -> vec3<f32> {
    return select(1.055 * pow(color, vec3(1.0 / 2.4)) - 0.055, color * 12.92, color <= vec3(0.0031308));
}

fn srgb_to_linear(color: vec3<f32>) -> vec3<f32> {
    return select(pow((color + 0.055) / 1.055, vec3(2.4)), color / 12.92, color <= vec3(0.04045));
}

fn glow(delta: vec2<f32>, radius: f32) -> f32 {
    return exp(-dot(delta, delta) / (radius * radius));
}

fn steam(p: vec2<f32>, time: f32) -> f32 {
    let height = CUP.y - p.y;
    let fade = smoothstep(0.0, 21.0, height) * (1.0 - smoothstep(74.0, 172.0, height));
    // Follow the two bends of the painted wisp, leaving the cup rim untouched.
    let bend = 0.32 * height + 13.0 * sin((height - 8.0) * 0.066);
    let phase = 0.055 * height - 1.74 * time;
    let drift = (2.5 + 0.036 * height) * sin(phase);
    let offset = p.x - CUP.x - bend - drift;
    let width = 4.8 + 0.078 * height;
    let core = offset / width;
    let fringe = (offset + 10.0 * sin(phase * 1.43 + 1.2)) / (1.7 * width);
    let pulse = 0.55 + 0.45 * cos(phase + 0.86 * sin(phase * 0.6));
    return fade * (0.21 * pulse * exp(-core * core) + 0.065 * exp(-fringe * fringe));
}

fn spark(delta: vec2<f32>, age: f32, spread: f32) -> f32 {
    let angle = age * 3.141593;
    let arc = vec2(-73.0 * sin(angle) - 13.0 * age, 44.0 * (1.0 - cos(angle)) + 12.0 * sin(angle));
    let d = delta - arc - spread * vec2(sin(2.0 * angle), cos(angle));
    let pulse = sin(angle);
    return pulse * pulse * (0.57 * glow(d, 1.55) + 0.14 * glow(d, 5.8));
}

fn pencil_light(p: vec2<f32>, time: f32) -> f32 {
    let d = p - light.zw;
    if max(abs(d.x), abs(d.y)) > 136.0 {
        return 0.0;
    }
    let trail = spark(d, fract(time * 0.21), 3.0)
        + spark(d, fract(time * 0.17 + 0.32), -5.0)
        + spark(d, fract(time * 0.19 + 0.58), 7.0)
        + spark(d, fract(time * 0.23 + 0.87), -2.0);
    let halo = (0.115 + 0.025 * sin(time * 2.34)) * glow(d, 40.0);
    return light.y * (halo + trail);
}

fn atmosphere(p: vec2<f32>, paint: vec3<f32>) -> vec3<f32> {
    let time = light.x;
    var warmth = pencil_light(p, time);
    var mist = 0.0;
    var sky = 0.0;
    if p.x > 1760.0 && p.y > 610.0 && p.y < CUP.y {
        mist = steam(p, time);
    }
    if lamplight > 0.0 {
        warmth += lamplight * (0.35 * glow(p - LAMP, 231.0) + 0.13 * glow(p - LAMP, 622.0));
    }
    if p.x > 1360.0 && p.y < 600.0 {
        let flame = 0.022 * sin(1.37 * time) + 0.012 * sin(2.16 * time + 1.4);
        warmth += flame * glow(p - LAMP, 154.0);
    }
    if p.x > 710.0 && p.x < 1020.0 && p.y < 425.0 {
        sky = 0.065 * sin(1.24 * time + 0.7) * glow(p - vec2(781.0, 195.0), 7.5)
            + 0.046 * sin(1.67 * time) * glow(p - vec2(779.0, 369.0), 5.5)
            + 0.084 * sin(0.91 * time + 2.0) * glow(p - vec2(974.0, 209.0), 9.5);
    }
    let tint = warmth * GOLD + sky * vec3(0.88, 0.91, 1.0);
    return saturate(mix(paint, vec3(1.0, 0.89, 0.82), mist) + tint);
}

@fragment
fn fragment(in: UiVertexOutput) -> @location(0) vec4<f32> {
    let image_size = vec2<f32>(textureDimensions(image));
    let dimensions = in.size / image_size;
    let cover = max(dimensions.x, dimensions.y);
    // Keep the pencil tip to the right of the sidebar as the window narrows.
    let focus = vec2(0.66, 0.385);
    let image_uv = focus + (in.uv - focus) * dimensions / cover;
    // Use the original painting until the opaque portrait replaces the cleared target.
    let moving = textureSample(portrait, image_sampler, image_uv);
    let pixel = select(textureSample(image, image_sampler, image_uv), moving, moving.a > 0.0);
    // One continuous wash spans the navigation and transcript, even with the sidebar folded.
    let desk = mix(0.54, 1.0, smoothstep(0.12, 0.49, in.uv.x));
    let lamp = 1.0 - 0.32 * smoothstep(0.79, 0.98, image_uv.x);
    let footer = 1.0 - 0.76 * smoothstep(0.85, 0.995, in.uv.y);
    let opacity = 0.74 * desk * lamp * footer;
    let paint = linear_to_srgb(pixel.rgb);
    let effects = smoothstep(0.28, 0.44, in.uv.x);
    let srgb = mix(paint, atmosphere(image_uv * image_size, paint), effects);
    let color = mix(base_srgb.rgb, srgb, opacity * pixel.a);
    // The default UI material pipeline supplies pixel insets in left, top, right, bottom order.
    let offset = in.uv - vec2(0.5);
    let distance = sd_inset_rounded_box(offset * in.size, in.size, in.border_radius_x, in.border_radius_y, in.border_widths);
    let coverage = 1.0 - smoothstep(-0.5, 0.5, distance);
    return vec4(srgb_to_linear(color), coverage);
}

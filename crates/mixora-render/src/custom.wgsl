
// Follows the code of a custom transition, so its line numbers stay right.
struct MixoraLayer {
    values: array<vec4<f32>, 10>,
}

@group(0) @binding(0) var<uniform> mixora_layer: MixoraLayer;
@group(1) @binding(0) var mixora_from: texture_2d<f32>;
@group(1) @binding(1) var mixora_from_sampler: sampler;
@group(2) @binding(0) var mixora_to: texture_2d<f32>;
@group(2) @binding(1) var mixora_to_sampler: sampler;

fn from_color(uv: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(mixora_from, mixora_from_sampler, uv, 0.0);
}

fn to_color(uv: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(mixora_to, mixora_to_sampler, uv, 0.0);
}

// Width and height in pixels.
fn output_size() -> vec2<f32> {
    return mixora_layer.values[4].xy;
}

@fragment
fn mixora_main(@builtin(position) position: vec4<f32>, @location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    let color: vec4<f32> = transition(uv, mixora_layer.values[5].x);
    return vec4<f32>(clamp(color.rgb, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}

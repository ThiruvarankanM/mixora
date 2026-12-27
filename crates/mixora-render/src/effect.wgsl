
// Follows the code of a custom effect, so its line numbers stay right.
struct MixoraLayer {
    values: array<vec4<f32>, 10>,
}

@group(0) @binding(0) var<uniform> mixora_layer: MixoraLayer;
@group(1) @binding(0) var mixora_input: texture_2d<f32>;
@group(1) @binding(1) var mixora_sampler: sampler;

fn input_color(uv: vec2<f32>) -> vec4<f32> {
    let color = textureSampleLevel(mixora_input, mixora_sampler, uv, 0.0);
    return vec4<f32>(color.rgb / max(color.a, 0.0001), color.a);
}

// Width and height in pixels.
fn output_size() -> vec2<f32> {
    return mixora_layer.values[4].xy;
}

// Keeps counting, for pictures that move by themselves.
fn seconds() -> f32 {
    return mixora_layer.values[6].x;
}

@fragment
fn mixora_main(@builtin(position) position: vec4<f32>, @location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    let made: vec4<f32> = effect(uv, mixora_layer.values[5].x);
    let color = clamp(made, vec4<f32>(0.0), vec4<f32>(1.0));
    return vec4<f32>(color.rgb * color.a, color.a);
}

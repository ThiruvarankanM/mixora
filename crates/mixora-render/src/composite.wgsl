struct Layer {
    color: vec4<f32>,
    opacity: f32,
    pattern: u32,
}

@group(0) @binding(0) var<uniform> layer: Layer;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

// One triangle that covers the whole target.
@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOut {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    var out: VertexOut;
    out.position = vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0);
    out.uv = uv;
    return out;
}

const PATTERN_NONE: u32 = 0u;
const BAR_LEVEL: f32 = 0.75;

fn color_bars(uv: vec2<f32>) -> vec4<f32> {
    let bar = min(u32(uv.x * 7.0), 6u);
    var bars = array<vec3<f32>, 7>(
        vec3<f32>(1.0, 1.0, 1.0),
        vec3<f32>(1.0, 1.0, 0.0),
        vec3<f32>(0.0, 1.0, 1.0),
        vec3<f32>(0.0, 1.0, 0.0),
        vec3<f32>(1.0, 0.0, 1.0),
        vec3<f32>(1.0, 0.0, 0.0),
        vec3<f32>(0.0, 0.0, 1.0),
    );
    return vec4<f32>(bars[bar] * BAR_LEVEL, 1.0);
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    var color = layer.color;
    if layer.pattern != PATTERN_NONE {
        color = color_bars(in.uv);
    }
    return vec4<f32>(color.rgb, color.a * layer.opacity);
}

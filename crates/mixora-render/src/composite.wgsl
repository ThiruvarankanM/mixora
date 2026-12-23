struct Layer {
    color: vec4<f32>,
    // Source region kept after crop, as UV edges (left, top, right, bottom).
    crop: vec4<f32>,
    // Visible output region in pixels (left, top, right, bottom).
    clip: vec4<f32>,
    // Uncropped source size in pixels when fitted to the output at scale 1.
    size: vec2<f32>,
    // Center offset in pixels.
    offset: vec2<f32>,
    output: vec2<f32>,
    scale: f32,
    // Clockwise, in radians.
    rotation: f32,
    opacity: f32,
    source: u32,
    key: u32,
    corrected: u32,
    // Brightness, contrast, saturation, gamma.
    correction: vec4<f32>,
    gain: vec4<f32>,
    key_color: vec4<f32>,
    // Chroma: similarity, smoothness, spill. Luma: low, high, smoothness.
    key_range: vec4<f32>,
}

@group(0) @binding(0) var<uniform> layer: Layer;
@group(1) @binding(0) var frame: texture_2d<f32>;
@group(1) @binding(1) var frame_sampler: sampler;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

// Draws one quad as a 4-vertex triangle strip.
@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOut {
    let corner = vec2<f32>(f32(index & 1u), f32(index >> 1u));
    let uv = mix(layer.crop.xy, layer.crop.zw, corner);
    let local = (uv - 0.5) * layer.size * layer.scale;
    let c = cos(layer.rotation);
    let s = sin(layer.rotation);
    let rotated = vec2<f32>(local.x * c - local.y * s, local.x * s + local.y * c);
    let pixel = layer.output * 0.5 + layer.offset + rotated;
    let ndc = pixel / layer.output * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0);
    var out: VertexOut;
    out.position = vec4<f32>(ndc, 0.0, 1.0);
    out.uv = uv;
    return out;
}

const SOURCE_COLOR: u32 = 0u;
const SOURCE_COLOR_BARS: u32 = 1u;
const SOURCE_GROUP: u32 = 3u;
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

const KEY_CHROMA: u32 = 1u;
const KEY_LUMA: u32 = 2u;

fn luma(rgb: vec3<f32>) -> f32 {
    return dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
}

fn chroma_key(color: vec4<f32>) -> vec4<f32> {
    let wanted = layer.key_color.rgb - luma(layer.key_color.rgb);
    let chroma = color.rgb - luma(color.rgb);
    let near = layer.key_range.x;
    let keep = smoothstep(near, near + max(layer.key_range.y, 0.0001), distance(chroma, wanted));
    let hue = wanted / max(length(wanted), 0.0001);
    let spill = hue * max(dot(chroma, hue), 0.0) * layer.key_range.z;
    return vec4<f32>(color.rgb - spill, color.a * keep);
}

fn luma_key(color: vec4<f32>) -> vec4<f32> {
    let y = luma(color.rgb);
    let soft = max(layer.key_range.z, 0.0001);
    let above = smoothstep(layer.key_range.x - soft, layer.key_range.x, y);
    let below = 1.0 - smoothstep(layer.key_range.y, layer.key_range.y + soft, y);
    return vec4<f32>(color.rgb, color.a * above * below);
}

fn corrected(color: vec3<f32>) -> vec3<f32> {
    let lit = color * layer.gain.rgb + layer.correction.x;
    let spread = (lit - 0.5) * layer.correction.y + 0.5;
    let tinted = mix(vec3<f32>(luma(spread)), spread, layer.correction.z);
    return pow(clamp(tinted, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(1.0 / layer.correction.w));
}

fn source_color(in: VertexOut) -> vec4<f32> {
    let p = in.position.xy;
    if p.x < layer.clip.x || p.y < layer.clip.y || p.x >= layer.clip.z || p.y >= layer.clip.w {
        discard;
    }
    // Sample unconditionally: texture sampling must stay in uniform control flow.
    let texel = textureSample(frame, frame_sampler, in.uv);
    var color = texel;
    if layer.source == SOURCE_COLOR {
        color = layer.color;
    } else if layer.source == SOURCE_COLOR_BARS {
        color = color_bars(in.uv);
    } else if layer.source == SOURCE_GROUP {
        // Drawn over nothing, so its colours are already multiplied by their opacity.
        color = vec4<f32>(texel.rgb / max(texel.a, 0.001), texel.a);
    }
    return color;
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    let color = source_color(in);
    return vec4<f32>(color.rgb, color.a * layer.opacity);
}

// Separate, so layers without a key or correction do not pay for them.
@fragment
fn fs_look(in: VertexOut) -> @location(0) vec4<f32> {
    var color = source_color(in);
    if layer.key == KEY_CHROMA {
        color = chroma_key(color);
    } else if layer.key == KEY_LUMA {
        color = luma_key(color);
    }
    if layer.corrected != 0u {
        color = vec4<f32>(corrected(color.rgb), color.a);
    }
    return vec4<f32>(color.rgb, color.a * layer.opacity);
}

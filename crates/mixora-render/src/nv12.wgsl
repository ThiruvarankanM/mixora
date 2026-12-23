// One invocation writes four luma samples on each of two rows, plus two
// interleaved UV pairs. BT.709 limited range, centered 2x2 chroma samples.
@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var<storage, read_write> packed: array<u32>;

fn luma(rgb: vec3f) -> f32 {
    return dot(rgb, vec3f(0.2126, 0.7152, 0.0722));
}

fn uv(rgb: vec3f) -> vec2f {
    return (vec2f(128.0) + 224.0 * (rgb.br - vec2f(luma(rgb))) / vec2f(1.8556, 1.5748)) / 255.0;
}

@compute @workgroup_size(8, 8)
fn convert(@builtin(global_invocation_id) id: vec3u) {
    let size = textureDimensions(picture);
    let p = id.xy * vec2u(4, 2);
    if (any(p >= size)) { return; }
    let pitch = size.x / 4u;
    var sum = array<vec3f, 2>(vec3f(0), vec3f(0));
    for (var row = 0u; row < 2u; row++) {
        var y = vec4f(0);
        for (var col = 0u; col < 4u; col++) {
            let rgb = textureLoad(picture, p + vec2u(col, row), 0).rgb;
            y[col] = (16.0 + 219.0 * luma(rgb)) / 255.0;
            sum[col / 2u] += rgb;
        }
        packed[(p.y + row) * pitch + id.x] = pack4x8unorm(y);
    }
    packed[(size.y + id.y) * pitch + id.x] = pack4x8unorm(vec4f(uv(sum[0] * 0.25), uv(sum[1] * 0.25)));
}

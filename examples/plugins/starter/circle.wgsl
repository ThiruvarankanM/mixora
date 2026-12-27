fn transition(uv: vec2f, progress: f32) -> vec4f {
    let size = output_size();
    let distance = length((uv - 0.5) * size) / length(size * 0.5);
    if distance < progress {
        return to_color(uv);
    }
    return from_color(uv);
}

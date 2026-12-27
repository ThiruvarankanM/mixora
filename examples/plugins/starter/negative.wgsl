fn effect(uv: vec2f, amount: f32) -> vec4f {
    let color = input_color(uv);
    let negative = 1.0 - color.rgb;
    return vec4f(mix(color.rgb, negative, amount), color.a);
}

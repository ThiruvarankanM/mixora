use mixora_core::{ColorCorrection, InputId, Key, Layer, Rgba, Transform, VirtualSet};

/// Size of `Layer` in composite.wgsl, rounded up to its 16-byte alignment.
pub const LAYER_SIZE: usize = 160;

/// What fills a layer's quad.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Fill {
    Color(Rgba),
    ColorBars,
    /// An uploaded frame of this size in pixels.
    Texture {
        width: u32,
        height: u32,
    },
    /// A piece of a picture, drawn at its own size.
    Part {
        width: u32,
        height: u32,
    },
    /// An input already drawn with its layers, the size of the output.
    Group,
}

impl Fill {
    fn code(self) -> u32 {
        match self {
            Self::Color(_) => 0,
            Self::ColorBars => 1,
            Self::Texture { .. } | Self::Part { .. } | Self::Group => 2,
        }
    }
}

/// Largest size with the source's aspect ratio that fits the output.
/// Generated sources have no own size and fill the output.
#[allow(clippy::cast_precision_loss)]
pub fn fitted_size(fill: Fill, output: (u32, u32)) -> [f32; 2] {
    let (ow, oh) = (output.0 as f32, output.1 as f32);
    match fill {
        Fill::Texture { width, height } if width > 0 && height > 0 => {
            let (w, h) = (width as f32, height as f32);
            if ow * h <= oh * w {
                [ow, ow * h / w]
            } else {
                [oh * w / h, oh]
            }
        }
        Fill::Part { width, height } => [width as f32, height as f32],
        _ => [ow, oh],
    }
}

/// Packs what `fs_room` and `fs_desk` in room.wgsl read: a picture of `output` seen by `camera`.
#[allow(clippy::cast_precision_loss)]
pub fn pack_room(set: VirtualSet, camera: Transform, output: (u32, u32)) -> [u8; LAYER_SIZE] {
    let whole = Layer::new(InputId(0));
    // The eye goes where a colour correction would, and the room follows it.
    let eye = ColorCorrection {
        brightness: -camera.x / camera.scale,
        contrast: -camera.y / camera.scale,
        saturation: 1.0 - 1.0 / camera.scale,
        gamma: f32::from(set.room as u8),
        ..ColorCorrection::NEUTRAL
    };
    pack(&whole, eye, Key::None, Fill::Color(set.color), output)
}

/// Packs a layer to match `Layer` in composite.wgsl.
#[allow(clippy::cast_precision_loss)]
pub fn pack(
    layer: &Layer,
    correction: ColorCorrection,
    key: Key,
    fill: Fill,
    output: (u32, u32),
) -> [u8; LAYER_SIZE] {
    let (ow, oh) = (output.0 as f32, output.1 as f32);
    let t = layer.transform;
    let color = match fill {
        Fill::Color(c) => c.0.map(|v| f32::from(v) / 255.0),
        _ => [0.0; 4],
    };
    let size = fitted_size(fill, output);
    let floats = [
        color[0],
        color[1],
        color[2],
        color[3],
        t.crop.left,
        t.crop.top,
        t.crop.right,
        t.crop.bottom,
        layer.clip.left * ow,
        layer.clip.top * oh,
        layer.clip.right * ow,
        layer.clip.bottom * oh,
        size[0],
        size[1],
        t.x * ow,
        t.y * oh,
        ow,
        oh,
        t.scale,
        t.rotation.to_radians(),
        layer.opacity.clamp(0.0, 1.0),
    ];
    let unit = |c: Rgba| c.0.map(|v| f32::from(v) / 255.0);
    let (key_code, key_color, key_range) = match key {
        Key::None => (0u32, [0.0; 4], [0.0; 4]),
        Key::Chroma {
            color,
            similarity,
            smoothness,
            spill,
        } => (1, unit(color), [similarity, smoothness, spill, 0.0]),
        Key::Luma {
            low,
            high,
            smoothness,
        } => (2, [0.0; 4], [low, high, smoothness, 0.0]),
    };
    let [red, green, blue] = correction.gain;
    let look = [
        [
            correction.brightness,
            correction.contrast,
            correction.saturation,
            correction.gamma,
        ],
        [red, green, blue, 1.0],
        key_color,
        key_range,
    ];
    let mut bytes = [0u8; LAYER_SIZE];
    let (words, _) = bytes.as_chunks_mut::<4>();
    let codes = [
        fill.code(),
        key_code,
        u32::from(correction != ColorCorrection::NEUTRAL),
    ];
    let values = floats
        .map(f32::to_le_bytes)
        .into_iter()
        .chain(codes.map(u32::to_le_bytes))
        .chain(look.into_iter().flatten().map(f32::to_le_bytes));
    for (slot, value) in words.iter_mut().zip(values) {
        *slot = value;
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn textures_keep_aspect_ratio() {
        let wide = Fill::Texture {
            width: 400,
            height: 100,
        };
        assert_eq!(fitted_size(wide, (1920, 1080)), [1920.0, 480.0]);
        let tall = Fill::Texture {
            width: 100,
            height: 200,
        };
        assert_eq!(fitted_size(tall, (1920, 1080)), [540.0, 1080.0]);
        assert_eq!(fitted_size(Fill::ColorBars, (64, 36)), [64.0, 36.0]);
    }

    #[test]
    fn codes_and_look_match_the_shader_offsets() {
        let bytes = pack(
            &Layer::new(mixora_core::InputId(1)),
            ColorCorrection {
                brightness: 0.25,
                ..Default::default()
            },
            Key::BLACK,
            Fill::ColorBars,
            (10, 10),
        );
        assert_eq!(bytes[84..88], 1u32.to_le_bytes());
        assert_eq!(bytes[88..92], 2u32.to_le_bytes());
        assert_eq!(bytes[92..96], 1u32.to_le_bytes());
        assert_eq!(bytes[96..100], 0.25f32.to_le_bytes());
        assert_eq!(bytes[144..148], 0.1f32.to_le_bytes());
    }
}

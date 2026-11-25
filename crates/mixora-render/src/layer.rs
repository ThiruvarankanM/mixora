use mixora_core::{Layer, Rgba};

/// Size of `Layer` in composite.wgsl, rounded up to its 16-byte alignment.
pub const LAYER_SIZE: usize = 96;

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
}

impl Fill {
    fn code(self) -> u32 {
        match self {
            Self::Color(_) => 0,
            Self::ColorBars => 1,
            Self::Texture { .. } => 2,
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
        _ => [ow, oh],
    }
}

/// Packs a layer to match `Layer` in composite.wgsl.
#[allow(clippy::cast_precision_loss)]
pub fn pack(layer: &Layer, fill: Fill, output: (u32, u32)) -> [u8; LAYER_SIZE] {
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
    let mut bytes = [0u8; LAYER_SIZE];
    let (words, _) = bytes.as_chunks_mut::<4>();
    for (slot, value) in words.iter_mut().zip(floats) {
        *slot = value.to_le_bytes();
    }
    words[floats.len()] = fill.code().to_le_bytes();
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
    fn source_code_is_last_field() {
        let bytes = pack(
            &Layer::new(mixora_core::InputId(1)),
            Fill::ColorBars,
            (10, 10),
        );
        assert_eq!(bytes[84..88], 1u32.to_le_bytes());
    }
}

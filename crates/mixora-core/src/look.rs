use serde::{Deserialize, Serialize};

use crate::Rgba;

/// Colour adjustments applied to an input everywhere it is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColorCorrection {
    /// Added to every channel, -1 to 1.
    pub brightness: f32,
    /// Spread around mid grey, 0 to 4.
    pub contrast: f32,
    /// 0 is monochrome, 1 is unchanged, up to 4.
    pub saturation: f32,
    /// Above 1 lifts the midtones, 0.1 to 4.
    pub gamma: f32,
    /// Red, green and blue multipliers for white balance, 0 to 4.
    pub gain: [f32; 3],
}

impl ColorCorrection {
    pub const NEUTRAL: Self = Self {
        brightness: 0.0,
        contrast: 1.0,
        saturation: 1.0,
        gamma: 1.0,
        gain: [1.0; 3],
    };
    pub const MAX_FACTOR: f32 = 4.0;
    pub const MIN_GAMMA: f32 = 0.1;

    pub fn is_valid(&self) -> bool {
        let factor = 0.0..=Self::MAX_FACTOR;
        (-1.0..=1.0).contains(&self.brightness)
            && factor.contains(&self.contrast)
            && factor.contains(&self.saturation)
            && (Self::MIN_GAMMA..=Self::MAX_FACTOR).contains(&self.gamma)
            && self.gain.iter().all(|g| factor.contains(g))
    }
}

impl Default for ColorCorrection {
    fn default() -> Self {
        Self::NEUTRAL
    }
}

/// Which pixels of an input become transparent. Every amount is 0 to 1.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Key {
    #[default]
    None,
    /// Removes a colour, such as a green screen, whatever its brightness.
    Chroma {
        color: Rgba,
        #[serde(default = "default_similarity")]
        similarity: f32,
        #[serde(default = "default_smoothness")]
        smoothness: f32,
        /// How much of the colour's tint is removed from what stays.
        #[serde(default = "default_spill")]
        spill: f32,
    },
    /// Keeps only pixels whose brightness lies between `low` and `high`.
    Luma {
        low: f32,
        high: f32,
        #[serde(default = "default_smoothness")]
        smoothness: f32,
    },
}

fn default_similarity() -> f32 {
    0.4
}

fn default_smoothness() -> f32 {
    0.1
}

fn default_spill() -> f32 {
    0.5
}

impl Key {
    pub const GREEN_SCREEN: Self = Self::Chroma {
        color: Rgba([0, 255, 0, 255]),
        similarity: 0.4,
        smoothness: 0.1,
        spill: 0.5,
    };
    pub const BLACK: Self = Self::Luma {
        low: 0.1,
        high: 1.0,
        smoothness: 0.1,
    };

    pub fn is_valid(&self) -> bool {
        let unit = |values: [f32; 3]| values.iter().all(|v| (0.0..=1.0).contains(v));
        match *self {
            Self::None => true,
            Self::Chroma {
                similarity,
                smoothness,
                spill,
                ..
            } => unit([similarity, smoothness, spill]),
            Self::Luma {
                low,
                high,
                smoothness,
            } => unit([low, high, smoothness]) && low <= high,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn correction_range_is_checked() {
        assert!(ColorCorrection::NEUTRAL.is_valid());
        for bad in [
            ColorCorrection {
                brightness: 1.5,
                ..Default::default()
            },
            ColorCorrection {
                gamma: 0.0,
                ..Default::default()
            },
            ColorCorrection {
                gain: [1.0, f32::NAN, 1.0],
                ..Default::default()
            },
        ] {
            assert!(!bad.is_valid(), "{bad:?}");
        }
    }

    #[test]
    fn short_key_uses_defaults_and_range_is_checked() {
        let key: Key = serde_json::from_str(r#"{"type":"chroma","color":[0,255,0,255]}"#).unwrap();
        assert_eq!(key, Key::GREEN_SCREEN);
        assert!(key.is_valid() && Key::BLACK.is_valid() && Key::None.is_valid());
        let crossed = Key::Luma {
            low: 0.8,
            high: 0.2,
            smoothness: 0.0,
        };
        assert!(!crossed.is_valid());
    }
}

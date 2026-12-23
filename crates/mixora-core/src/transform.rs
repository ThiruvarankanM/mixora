use serde::{Deserialize, Serialize};

/// Edges of a rectangle as fractions (0.0..=1.0) of the full width or height.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Rect {
    pub const FULL: Self = Self {
        left: 0.0,
        top: 0.0,
        right: 1.0,
        bottom: 1.0,
    };

    fn is_valid(&self) -> bool {
        let edges = [self.left, self.top, self.right, self.bottom];
        edges
            .iter()
            .all(|e| e.is_finite() && (0.0..=1.0).contains(e))
            && self.left < self.right
            && self.top < self.bottom
    }
}

impl Default for Rect {
    fn default() -> Self {
        Self::FULL
    }
}

/// Where and how an input is drawn on the output.
///
/// At identity the input is fitted to the output, centered, keeping its aspect ratio.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Transform {
    /// Center offset as a fraction of output width; positive moves right.
    pub x: f32,
    /// Center offset as a fraction of output height; positive moves down.
    pub y: f32,
    /// Size relative to fitting the output; 0.5 is half size.
    pub scale: f32,
    /// Clockwise rotation in degrees.
    pub rotation: f32,
    /// Part of the source kept; the rest is cut away without moving the kept part.
    pub crop: Rect,
}

impl Transform {
    pub const IDENTITY: Self = Self {
        x: 0.0,
        y: 0.0,
        scale: 1.0,
        rotation: 0.0,
        crop: Rect::FULL,
    };
    pub const MAX_SCALE: f32 = 16.0;

    pub fn is_valid(&self) -> bool {
        [self.x, self.y, self.rotation]
            .iter()
            .all(|v| v.is_finite())
            && self.scale > 0.0
            && self.scale <= Self::MAX_SCALE
            && self.crop.is_valid()
    }

    /// Scales about the output center, then shifts. Used by transitions.
    #[must_use]
    pub(crate) fn moved(self, dx: f32, dy: f32, scale: f32) -> Self {
        Self {
            x: self.x * scale + dx,
            y: self.y * scale + dy,
            scale: self.scale * scale,
            ..self
        }
    }

    /// The same placement inside `area` instead of the whole output. The area must have the output's shape.
    #[must_use]
    pub fn within(self, area: Rect) -> Self {
        let (width, height) = (area.right - area.left, area.bottom - area.top);
        Self {
            x: self.x * width + area.left + width / 2.0 - 0.5,
            y: self.y * height + area.top + height / 2.0 - 0.5,
            scale: self.scale * width,
            ..self
        }
    }

    /// Blends toward `to`; `t` is 0.0 for `self` and 1.0 for `to`.
    #[must_use]
    pub(crate) fn lerp(self, to: Self, t: f32) -> Self {
        let mix = |a: f32, b: f32| a + (b - a) * t;
        Self {
            x: mix(self.x, to.x),
            y: mix(self.y, to.y),
            scale: mix(self.scale, to.scale),
            rotation: mix(self.rotation, to.rotation),
            crop: Rect {
                left: mix(self.crop.left, to.crop.left),
                top: mix(self.crop.top, to.crop.top),
                right: mix(self.crop.right, to.crop.right),
                bottom: mix(self.crop.bottom, to.crop.bottom),
            },
        }
    }
}

impl Default for Transform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_ranges() {
        assert!(Transform::IDENTITY.is_valid());
        let bad = [
            Transform {
                scale: 0.0,
                ..Transform::IDENTITY
            },
            Transform {
                x: f32::NAN,
                ..Transform::IDENTITY
            },
            Transform {
                crop: Rect {
                    left: 0.6,
                    right: 0.4,
                    ..Rect::FULL
                },
                ..Transform::IDENTITY
            },
        ];
        for t in bad {
            assert!(!t.is_valid(), "{t:?}");
        }
    }

    #[test]
    fn moved_scales_about_center() {
        let t = Transform {
            x: 0.2,
            ..Transform::IDENTITY
        }
        .moved(0.1, 0.0, 0.5);
        assert!((t.x - 0.2).abs() < 1e-6);
        assert!((t.scale - 0.5).abs() < 1e-6);
    }

    #[test]
    fn missing_fields_use_identity() {
        let t: Transform = serde_json::from_str(r#"{"scale":0.5}"#).unwrap();
        assert_eq!(
            t,
            Transform {
                scale: 0.5,
                ..Transform::IDENTITY
            }
        );
    }
}

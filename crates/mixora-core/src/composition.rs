use crate::{InputId, Rect, Transform};

/// One input drawn with a given opacity and placement. Layers are drawn bottom to top.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layer {
    pub input: InputId,
    pub opacity: f32,
    pub transform: Transform,
    /// Visible part of the output; anything outside is not drawn.
    pub clip: Rect,
}

impl Layer {
    /// Fully opaque, untransformed and unclipped.
    pub fn new(input: InputId) -> Self {
        Self {
            input,
            opacity: 1.0,
            transform: Transform::IDENTITY,
            clip: Rect::FULL,
        }
    }
}

/// What the renderer must draw for one output frame.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Composition {
    pub layers: Vec<Layer>,
}

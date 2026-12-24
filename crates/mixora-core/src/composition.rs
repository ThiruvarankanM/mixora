use crate::{InputId, Rect, Transform};

/// One input drawn with a given opacity and placement. Layers are drawn bottom to top.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layer {
    pub input: InputId,
    pub opacity: f32,
    pub transform: Transform,
    /// Visible part of the output; anything outside is not drawn.
    pub clip: Rect,
    /// Adds its light to what is below instead of covering it.
    pub add: bool,
}

impl Layer {
    /// Fully opaque, untransformed and unclipped.
    pub fn new(input: InputId) -> Self {
        Self {
            input,
            opacity: 1.0,
            transform: Transform::IDENTITY,
            clip: Rect::FULL,
            add: false,
        }
    }
}

/// What the renderer must draw for one output frame.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Composition {
    pub layers: Vec<Layer>,
    /// Titles whose items are still coming on or going off, and the milliseconds they are in.
    pub moving: Vec<(InputId, f32)>,
    /// How many milliseconds the tickers of each title have been running.
    pub running: Vec<(InputId, f64)>,
}

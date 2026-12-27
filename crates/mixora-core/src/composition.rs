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

/// Two shots that the shader in `slot` makes one picture of.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Blend {
    pub slot: u8,
    /// From 0.0 (all `from`) to 1.0 (all `to`).
    pub progress: f32,
    pub from: Option<Layer>,
    pub to: Layer,
}

/// What the renderer must draw for one output frame.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Composition {
    /// A custom transition, drawn below the layers.
    pub blend: Option<Blend>,
    pub layers: Vec<Layer>,
    /// Titles whose items are still coming on or going off, and the milliseconds they are in.
    pub moving: Vec<(InputId, f32)>,
    /// How many milliseconds the tickers of each title have been running.
    pub running: Vec<(InputId, f64)>,
}

impl Composition {
    pub fn inputs(&self) -> impl Iterator<Item = InputId> {
        let blended = self
            .blend
            .iter()
            .flat_map(|b| b.from.into_iter().chain([b.to]));
        blended.chain(self.layers.iter().copied()).map(|l| l.input)
    }
}

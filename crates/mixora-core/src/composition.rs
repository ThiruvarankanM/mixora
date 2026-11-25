use crate::InputId;

/// One input drawn with a given opacity. Layers are drawn bottom to top.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layer {
    pub input: InputId,
    pub opacity: f32,
}

/// What the renderer must draw for one output frame.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Composition {
    pub layers: Vec<Layer>,
}

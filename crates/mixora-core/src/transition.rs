use serde::{Deserialize, Serialize};

use crate::InputId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransitionKind {
    Fade,
}

/// A transition in progress from `from` (current program) to `to` (current preview).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ActiveTransition {
    pub kind: TransitionKind,
    pub from: Option<InputId>,
    pub to: InputId,
    pub control: TransitionControl,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum TransitionControl {
    /// Advances one step per rendered frame.
    Auto {
        total_frames: u32,
        elapsed_frames: u32,
    },
    /// Position set by an operator (T-bar), in `0.0..=1.0`.
    Manual { position: f32 },
}

impl ActiveTransition {
    /// Progress from 0.0 (all `from`) to 1.0 (all `to`).
    pub fn progress(&self) -> f32 {
        match self.control {
            TransitionControl::Auto {
                total_frames,
                elapsed_frames,
            } => {
                #[allow(clippy::cast_precision_loss)]
                let p = elapsed_frames as f32 / total_frames as f32;
                p.clamp(0.0, 1.0)
            }
            TransitionControl::Manual { position } => position.clamp(0.0, 1.0),
        }
    }

    pub fn is_complete(&self) -> bool {
        self.progress() >= 1.0
    }
}

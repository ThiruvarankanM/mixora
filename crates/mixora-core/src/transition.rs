use serde::{Deserialize, Serialize};

use crate::{Cover, InputId, Layer, Rect};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransitionKind {
    /// Cross-dissolve.
    Fade,
    /// Cross-dissolve that also fades what shows through see-through parts of the incoming input.
    AlphaFade,
    /// The incoming input is revealed left to right.
    Wipe,
    /// The incoming input pushes the outgoing one off to the left.
    Slide,
    /// The incoming input grows from the center.
    Zoom,
    /// The incoming input flies in from the top-left corner.
    Fly,
    /// The incoming input moves from the outgoing input's placement to its own while fading in.
    Merge,
    /// The clip in this slot plays in front while the inputs change behind it.
    Stinger(u8),
    /// The shader in this slot makes the picture. A fade until it is ready.
    Custom(u8),
}

/// A saved effect and duration, offered to operators as one button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransitionButton {
    pub kind: TransitionKind,
    pub duration_ms: u32,
}

impl TransitionButton {
    pub const MAX_COUNT: usize = 32;
    pub const MAX_DURATION_MS: u32 = 60_000;

    pub(crate) fn all_valid(buttons: &[Self]) -> bool {
        buttons.len() <= Self::MAX_COUNT
            && buttons
                .iter()
                .all(|b| b.duration_ms <= Self::MAX_DURATION_MS)
    }
}

impl TransitionKind {
    /// Whether it works only between Program and Preview, not in mixes or on overlays.
    pub(crate) fn is_for_program(self) -> bool {
        matches!(self, Self::Stinger(_) | Self::Custom(_))
    }

    /// Layers for a transition at `progress` (0.0..=1.0) between two placed inputs.
    pub fn layers(self, from: Option<Layer>, to: Layer, progress: f32) -> Vec<Layer> {
        let p = progress.clamp(0.0, 1.0);
        let e = p * p * (3.0 - 2.0 * p);
        let (from, to) = match self {
            Self::Stinger(_) => (None, to),
            Self::Fade | Self::Custom(_) => (from, Layer { opacity: p, ..to }),
            Self::AlphaFade => (
                from.map(|l| Layer {
                    opacity: l.opacity * (1.0 - p),
                    ..l
                }),
                Layer {
                    opacity: to.opacity * p,
                    add: from.is_some() && p < 1.0,
                    ..to
                },
            ),
            Self::Wipe => (
                from,
                Layer {
                    clip: Rect {
                        right: e,
                        ..Rect::FULL
                    },
                    ..to
                },
            ),
            Self::Slide => (
                from.map(|l| Layer {
                    transform: l.transform.moved(-e, 0.0, 1.0),
                    ..l
                }),
                Layer {
                    transform: to.transform.moved(1.0 - e, 0.0, 1.0),
                    ..to
                },
            ),
            Self::Zoom => (
                from,
                Layer {
                    opacity: e,
                    transform: to.transform.moved(0.0, 0.0, e),
                    ..to
                },
            ),
            Self::Fly => (
                from,
                Layer {
                    transform: to.transform.moved(e - 1.0, e - 1.0, e),
                    ..to
                },
            ),
            Self::Merge => (
                from.map(|l| Layer {
                    opacity: l.opacity * (1.0 - e),
                    ..l
                }),
                Layer {
                    opacity: to.opacity * e,
                    transform: from.map_or(to.transform, |l| l.transform.lerp(to.transform, e)),
                    ..to
                },
            ),
        };
        // A zero-width clip or zero scale is invisible, so skip it instead of drawing it.
        let visible = |l: &Layer| l.clip.right > l.clip.left && l.transform.scale > 0.0;
        from.into_iter().chain(Some(to)).filter(visible).collect()
    }
}

/// A transition in progress from `from` (current program) to `to` (current preview).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ActiveTransition {
    pub kind: TransitionKind,
    pub from: Option<InputId>,
    pub to: InputId,
    pub control: TransitionControl,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover: Option<Cover>,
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

    /// How much of `to` is on air, from 0.0 to 1.0.
    pub(crate) fn changed(&self) -> f32 {
        match (self.cover, self.control) {
            (Some(cover), TransitionControl::Auto { elapsed_frames, .. }) => {
                f32::from(u8::from(elapsed_frames >= cover.cut_frame))
            }
            _ => self.progress(),
        }
    }

    pub fn is_complete(&self) -> bool {
        self.progress() >= 1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(kind: TransitionKind, p: f32) -> Vec<Layer> {
        kind.layers(Some(Layer::new(InputId(1))), Layer::new(InputId(2)), p)
    }

    #[test]
    fn every_kind_starts_on_from_and_ends_on_to() {
        for kind in [
            TransitionKind::Fade,
            TransitionKind::AlphaFade,
            TransitionKind::Wipe,
            TransitionKind::Slide,
            TransitionKind::Zoom,
            TransitionKind::Fly,
            TransitionKind::Merge,
        ] {
            let end = pair(kind, 1.0);
            let last = end.last().unwrap();
            assert_eq!(*last, Layer::new(InputId(2)), "{kind:?} end");
            let start = pair(kind, 0.0);
            assert_eq!(start[0], Layer::new(InputId(1)), "{kind:?} start");
            assert!(
                start.len() == 1 || start[1].opacity == 0.0 || start[1].transform.x >= 1.0,
                "{kind:?} shows the incoming input at 0: {start:?}"
            );
        }
    }

    #[test]
    fn wipe_clips_incoming_input() {
        let layers = pair(TransitionKind::Wipe, 0.5);
        assert!((layers[1].clip.right - 0.5).abs() < 1e-6);
    }

    #[test]
    fn merge_starts_from_the_outgoing_placement() {
        let mut from = Layer::new(InputId(1));
        from.transform.x = 0.4;
        from.transform.scale = 0.5;
        let to = Layer::new(InputId(2));
        let layers = TransitionKind::Merge.layers(Some(from), to, 0.5);
        assert!((layers[0].opacity - 0.5).abs() < 1e-6);
        assert!((layers[1].transform.x - 0.2).abs() < 1e-6);
        assert!((layers[1].transform.scale - 0.75).abs() < 1e-6);
    }

    #[test]
    fn slide_moves_both_inputs_together() {
        let layers = pair(TransitionKind::Slide, 0.5);
        assert!((layers[0].transform.x + 0.5).abs() < 1e-6);
        assert!((layers[1].transform.x - 0.5).abs() < 1e-6);
    }
}

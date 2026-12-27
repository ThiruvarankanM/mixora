use serde::{Deserialize, Serialize};

use crate::{ActionError, Event, Show, TransitionKind};

/// A transition whose picture a small shader makes out of both shots.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CustomTransition {
    pub name: String,
    /// WGSL with a function `transition(uv: vec2f, progress: f32) -> vec4f`.
    pub code: String,
}

pub type CustomTransitions = [Option<CustomTransition>; CustomTransition::COUNT];

impl CustomTransition {
    pub const COUNT: usize = 8;
    pub const MAX_CODE: usize = 64 * 1024;

    pub(crate) fn is_valid(&self) -> bool {
        !self.name.trim().is_empty() && self.code.len() <= Self::MAX_CODE
    }
}

impl Show {
    pub fn custom_transitions(&self) -> &CustomTransitions {
        &self.custom_transitions
    }

    pub(crate) fn set_custom_transition(
        &mut self,
        slot: usize,
        transition: Option<CustomTransition>,
    ) -> Result<Vec<Event>, ActionError> {
        if transition.as_ref().is_some_and(|t| !t.is_valid()) {
            return Err(ActionError::InvalidCustomTransition);
        }
        let current = slot
            .checked_sub(1)
            .and_then(|index| self.custom_transitions.get_mut(index))
            .ok_or(ActionError::InvalidCustomTransition)?;
        if *current == transition {
            return Ok(Vec::new());
        }
        let name = transition.as_ref().map(|t| t.name.clone());
        *current = transition;
        Ok(vec![Event::CustomTransitionChanged { slot, name }])
    }

    pub(crate) fn check_custom(&self, kind: TransitionKind) -> Result<(), ActionError> {
        let TransitionKind::Custom(slot) = kind else {
            return Ok(());
        };
        usize::from(slot)
            .checked_sub(1)
            .and_then(|index| self.custom_transitions.get(index)?.as_ref())
            .map(|_| ())
            .ok_or(ActionError::NoCustomTransition(slot))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Action, Blend, InputId, InputSource, Layer, OverlayEffect, Rgba, VideoFormat};

    const A: InputId = InputId(1);
    const B: InputId = InputId(2);
    const KIND: TransitionKind = TransitionKind::Custom(2);

    fn set(slot: usize, name: &str, code: &str) -> Action {
        let (name, code) = (name.into(), code.into());
        let transition = Some(CustomTransition { name, code });
        Action::SetCustomTransition { slot, transition }
    }

    fn show() -> Show {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        for name in ["A", "B", "Logo"] {
            let source = InputSource::Color { color: Rgba::BLACK };
            let name = name.into();
            show.apply(Action::AddInput { name, source }).unwrap();
        }
        show.apply(Action::SetProgram { input: A }).unwrap();
        show.apply(Action::SetPreview { input: B }).unwrap();
        show.apply(set(2, "Circle", "code")).unwrap();
        show
    }

    #[test]
    fn it_blends_both_shots_under_the_overlays() {
        let mut show = show();
        let logo = Some(InputId(3));
        show.apply(Action::SetOverlay {
            channel: 1,
            input: logo,
        })
        .unwrap();
        let position = |position| Action::SetTransitionPosition {
            kind: KIND,
            position,
        };
        show.apply(position(0.25)).unwrap();
        let program = show.program_composition();
        let blend = Blend {
            slot: 2,
            progress: 0.25,
            from: Some(Layer::new(A)),
            to: Layer::new(B),
        };
        assert_eq!(program.blend, Some(blend));
        assert_eq!(program.layers, [Layer::new(InputId(3))]);
        assert_eq!(program.inputs().collect::<Vec<_>>(), [A, B, InputId(3)]);
        show.apply(position(1.0)).unwrap();
        assert_eq!(show.program(), Some(B));
        assert_eq!(show.program_composition().blend, None);
    }

    #[test]
    fn bad_ones_change_nothing() {
        let mut show = show();
        let before = show.clone();
        let long = "x".repeat(CustomTransition::MAX_CODE + 1);
        let kind = TransitionKind::Custom(1);
        let effect = OverlayEffect {
            enter: KIND,
            ..OverlayEffect::default()
        };
        let duration_ms = 100;
        for (action, error) in [
            (set(0, "a", ""), ActionError::InvalidCustomTransition),
            (set(9, "a", ""), ActionError::InvalidCustomTransition),
            (set(1, " ", ""), ActionError::InvalidCustomTransition),
            (set(1, "a", &long), ActionError::InvalidCustomTransition),
            (
                Action::Transition { kind, duration_ms },
                ActionError::NoCustomTransition(1),
            ),
            (
                Action::QuickPlay {
                    input: B,
                    kind,
                    duration_ms,
                },
                ActionError::NoCustomTransition(1),
            ),
            (
                Action::SetTransitionPosition {
                    kind,
                    position: 0.5,
                },
                ActionError::NoCustomTransition(1),
            ),
            (
                Action::SetOverlayEffect { channel: 1, effect },
                ActionError::InvalidOverlayEffect,
            ),
        ] {
            assert_eq!(show.apply(action.clone()), Err(error), "{action:?}");
            assert_eq!(show, before, "{action:?}");
        }
    }

    #[test]
    fn they_are_saved_with_the_show() {
        let show = show();
        let saved = show.to_show_file();
        assert_eq!(Show::from_show_file(&saved).unwrap(), show);
        assert!(Show::from_show_file(&saved.replace("Circle", " ")).is_err());
    }
}

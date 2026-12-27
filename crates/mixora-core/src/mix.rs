use serde::{Deserialize, Serialize};

use crate::layers::check_layers;
use crate::transition::TransitionControl;
use crate::{
    ActionError, ActiveTransition, Event, Input, InputId, InputSource, Layer, Show, Transform,
    TransitionKind,
};

/// A switcher inside an input, with a preview and program of its own.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mix {
    pub preview: Option<InputId>,
    /// The picture of the input.
    pub program: Option<InputId>,
    /// Only a running show has one, so it is never read from a file or an action.
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub transition: Option<ActiveTransition>,
}

impl Mix {
    /// What it shows, with each input at its own placement.
    pub fn layers(&self, inputs: &[Input]) -> Vec<Layer> {
        let layer = |id| Layer {
            transform: inputs
                .iter()
                .find(|i| i.id == id)
                .map_or(Transform::IDENTITY, |i| i.transform),
            ..Layer::new(id)
        };
        match &self.transition {
            Some(t) => t.kind.layers(t.from.map(layer), layer(t.to), t.progress()),
            None => self.program.map(layer).into_iter().collect(),
        }
    }

    /// The inputs in its picture and how much of each there is.
    pub(crate) fn shares(&self) -> Vec<(InputId, f32)> {
        match &self.transition {
            Some(t) if t.from != Some(t.to) => {
                let from = t.from.map(|id| (id, 1.0 - t.changed()));
                from.into_iter().chain([(t.to, t.changed())]).collect()
            }
            _ => self.program.map(|id| (id, 1.0)).into_iter().collect(),
        }
    }

    pub(crate) fn inputs(&self) -> impl Iterator<Item = InputId> {
        [self.preview, self.program].into_iter().flatten()
    }

    pub(crate) fn settled(&self) -> Self {
        Self {
            transition: None,
            ..self.clone()
        }
    }

    fn swap(&mut self, mix: InputId, to: InputId) -> [Event; 2] {
        let old = self.program.replace(to);
        self.preview = old;
        [
            Event::MixProgramChanged {
                mix,
                from: old,
                to: Some(to),
            },
            Event::MixPreviewChanged {
                mix,
                from: Some(to),
                to: old,
            },
        ]
    }

    fn start(
        &mut self,
        mix: InputId,
        kind: TransitionKind,
        control: TransitionControl,
    ) -> Result<Event, ActionError> {
        let to = self.preview.ok_or(ActionError::NothingInPreview)?;
        let from = self.program;
        self.transition = Some(ActiveTransition {
            kind,
            from,
            to,
            control,
            cover: None,
        });
        Ok(Event::MixTransitionStarted {
            mix,
            kind,
            from,
            to,
        })
    }

    fn finish(&mut self, mix: InputId) -> Vec<Event> {
        let Some(t) = self.transition.take_if(|t| t.is_complete()) else {
            return Vec::new();
        };
        let mut events = vec![Event::MixTransitionCompleted { mix, kind: t.kind }];
        events.extend(self.swap(mix, t.to));
        events
    }
}

impl InputSource {
    pub fn mix(&self) -> Option<&Mix> {
        match self {
            Self::Mix { mix } => Some(mix),
            _ => None,
        }
    }

    pub(crate) fn mix_mut(&mut self) -> Option<&mut Mix> {
        match self {
            Self::Mix { mix } => Some(mix),
            _ => None,
        }
    }
}

impl Show {
    fn mix_mut(&mut self, id: InputId) -> Result<&mut Mix, ActionError> {
        let source = &mut self.input_mut(id)?.source;
        source.mix_mut().ok_or(ActionError::NotAMix(id))
    }

    fn idle_mix(&mut self, id: InputId) -> Result<&mut Mix, ActionError> {
        let mix = self.mix_mut(id)?;
        if mix.transition.is_some() {
            return Err(ActionError::TransitionInProgress);
        }
        Ok(mix)
    }

    fn check_inside(&self, mix: InputId, input: InputId) -> Result<(), ActionError> {
        self.ensure_exists(input)?;
        if self.has_inside(input, mix) {
            return Err(ActionError::InvalidLayers);
        }
        Ok(())
    }

    pub(crate) fn set_mix_preview(
        &mut self,
        id: InputId,
        input: InputId,
    ) -> Result<Vec<Event>, ActionError> {
        self.idle_mix(id)?;
        self.check_inside(id, input)?;
        let mix = self.mix_mut(id)?;
        if mix.preview == Some(input) {
            return Ok(Vec::new());
        }
        let from = mix.preview.replace(input);
        Ok(vec![Event::MixPreviewChanged {
            mix: id,
            from,
            to: Some(input),
        }])
    }

    pub(crate) fn set_mix_program(
        &mut self,
        id: InputId,
        input: InputId,
    ) -> Result<Vec<Event>, ActionError> {
        self.idle_mix(id)?;
        self.check_inside(id, input)?;
        let mix = self.mix_mut(id)?;
        if mix.program == Some(input) {
            return Ok(Vec::new());
        }
        let from = mix.program.replace(input);
        Ok(vec![Event::MixProgramChanged {
            mix: id,
            from,
            to: Some(input),
        }])
    }

    pub(crate) fn cut_mix(&mut self, id: InputId) -> Result<Vec<Event>, ActionError> {
        let mix = self.idle_mix(id)?;
        let to = mix.preview.ok_or(ActionError::NothingInPreview)?;
        Ok(mix.swap(id, to).into())
    }

    pub(crate) fn start_mix_transition(
        &mut self,
        id: InputId,
        kind: TransitionKind,
        duration_ms: u32,
    ) -> Result<Vec<Event>, ActionError> {
        if kind.is_for_program() {
            return Err(ActionError::NotInMix);
        }
        let control = TransitionControl::Auto {
            total_frames: self.format.frame_rate.frames_for_millis(duration_ms),
            elapsed_frames: 0,
        };
        Ok(vec![self.idle_mix(id)?.start(id, kind, control)?])
    }

    pub(crate) fn set_mix_position(
        &mut self,
        id: InputId,
        kind: TransitionKind,
        position: f32,
    ) -> Result<Vec<Event>, ActionError> {
        if !position.is_finite() {
            return Err(ActionError::InvalidPosition);
        }
        if kind.is_for_program() {
            return Err(ActionError::NotInMix);
        }
        let position = position.clamp(0.0, 1.0);
        let control = TransitionControl::Manual { position };
        let mix = self.mix_mut(id)?;
        let mut events = Vec::new();
        match &mut mix.transition {
            Some(t) if matches!(t.control, TransitionControl::Auto { .. }) => {
                return Err(ActionError::TransitionInProgress);
            }
            Some(t) if position == 0.0 => {
                let kind = t.kind;
                mix.transition = None;
                return Ok(vec![Event::MixTransitionCancelled { mix: id, kind }]);
            }
            Some(t) if t.control == control => return Ok(events),
            Some(t) => {
                t.control = control;
                if position < 1.0 {
                    events.push(Event::MixTransitionPositionChanged { mix: id, position });
                }
            }
            None if position == 0.0 => return Ok(events),
            None => events.push(mix.start(id, kind, control)?),
        }
        events.extend(mix.finish(id));
        Ok(events)
    }

    pub(crate) fn advance_mixes(&mut self) -> Vec<Event> {
        let mut events = Vec::new();
        for input in &mut self.inputs {
            let Some(mix) = input.source.mix_mut() else {
                continue;
            };
            if let Some(ActiveTransition {
                control:
                    TransitionControl::Auto {
                        total_frames,
                        elapsed_frames,
                    },
                ..
            }) = &mut mix.transition
            {
                *elapsed_frames = (*elapsed_frames + 1).min(*total_frames);
                events.extend(mix.finish(input.id));
            }
        }
        events
    }

    /// Mixes that are changing from or to this input.
    pub(crate) fn is_moving_in_a_mix(&self, id: InputId) -> bool {
        let mut mixes = self.inputs.iter().filter_map(|i| i.source.mix());
        mixes.any(|mix| {
            let running = mix.transition.as_ref();
            running.is_some_and(|t| t.from == Some(id) || t.to == id)
        })
    }

    pub(crate) fn clear_mixes_of(&mut self, removed: InputId) -> Vec<Event> {
        let mut events = Vec::new();
        for input in &mut self.inputs {
            let Some(mix) = input.source.mix_mut() else {
                continue;
            };
            let from = Some(removed);
            if mix.program.take_if(|i| *i == removed).is_some() {
                events.push(Event::MixProgramChanged {
                    mix: input.id,
                    from,
                    to: None,
                });
            }
            if mix.preview.take_if(|i| *i == removed).is_some() {
                events.push(Event::MixPreviewChanged {
                    mix: input.id,
                    from,
                    to: None,
                });
            }
        }
        events
    }

    /// Puts saved mixes back. The caller checks that no input ends up inside itself.
    pub(crate) fn restore_mixes(&mut self, saved: Vec<(InputId, Mix)>) -> Vec<Event> {
        let mut events = Vec::new();
        for (id, saved) in saved {
            let Ok(mix) = self.mix_mut(id) else {
                continue;
            };
            let old = std::mem::replace(mix, saved.settled());
            if let Some(t) = old.transition {
                events.push(Event::MixTransitionCancelled {
                    mix: id,
                    kind: t.kind,
                });
            }
            if old.program != saved.program {
                events.push(Event::MixProgramChanged {
                    mix: id,
                    from: old.program,
                    to: saved.program,
                });
            }
            if old.preview != saved.preview {
                events.push(Event::MixPreviewChanged {
                    mix: id,
                    from: old.preview,
                    to: saved.preview,
                });
            }
        }
        events
    }

    /// Checks a source that was just put into the show, as a mix can name other inputs.
    pub(crate) fn check_mix(&self, id: InputId) -> Result<(), ActionError> {
        match self.input(id).and_then(|i| i.source.mix()) {
            Some(_) => check_layers(&self.inputs),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Action, AudioChannel, InputLayer, Rgba, Tally, VideoFormat};

    const A: InputId = InputId(1);
    const B: InputId = InputId(2);
    const MIX: InputId = InputId(3);
    const OUTER: InputId = InputId(4);

    fn mix(preview: Option<InputId>, program: Option<InputId>) -> InputSource {
        InputSource::Mix {
            mix: Mix {
                preview,
                program,
                transition: None,
            },
        }
    }

    fn add(show: &mut Show, source: InputSource) -> Result<Vec<Event>, ActionError> {
        let name = "Input".into();
        show.apply(Action::AddInput { name, source })
    }

    /// Two pictures, a mix of them and a mix that shows that mix.
    fn show() -> Show {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        for source in [
            InputSource::Color { color: Rgba::BLACK },
            InputSource::Color { color: Rgba::BLACK },
            mix(Some(B), Some(A)),
            mix(None, Some(MIX)),
        ] {
            add(&mut show, source).unwrap();
        }
        show
    }

    fn state(show: &Show, id: InputId) -> &Mix {
        show.input(id).unwrap().source.mix().unwrap()
    }

    fn fade(duration_ms: u32) -> Action {
        Action::MixTransition {
            mix: MIX,
            kind: TransitionKind::Fade,
            duration_ms,
        }
    }

    fn position(position: f32) -> Action {
        Action::SetMixPosition {
            mix: MIX,
            kind: TransitionKind::Fade,
            position,
        }
    }

    #[test]
    fn a_mix_cuts_without_touching_the_main_switcher() {
        let mut show = show();
        show.apply(Action::SetProgram { input: OUTER }).unwrap();
        let events = show.apply(Action::CutMix { mix: MIX }).unwrap();
        let expected = [
            Event::MixProgramChanged {
                mix: MIX,
                from: Some(A),
                to: Some(B),
            },
            Event::MixPreviewChanged {
                mix: MIX,
                from: Some(B),
                to: Some(A),
            },
        ];
        assert_eq!(events, expected);
        assert_eq!((show.program(), show.preview()), (Some(OUTER), None));
        for (mix, error) in [
            (A, ActionError::NotAMix(A)),
            (OUTER, ActionError::NothingInPreview),
        ] {
            assert_eq!(show.apply(Action::CutMix { mix }), Err(error));
        }
    }

    #[test]
    fn a_mix_fades_by_itself_while_the_main_switcher_works() {
        let mut show = show();
        let started = show.apply(fade(100)).unwrap();
        assert!(matches!(started[..], [Event::MixTransitionStarted { .. }]));
        let refused = show.apply(Action::CutMix { mix: MIX });
        assert_eq!(refused, Err(ActionError::TransitionInProgress));
        let refused = show.apply(Action::RemoveInput { input: A });
        assert_eq!(refused, Err(ActionError::InputInUse(A)));
        show.apply(Action::SetProgram { input: A }).unwrap();
        for _ in 0..3 {
            assert_eq!(show.advance_frame(), []);
        }
        let layers = state(&show, MIX).layers(show.inputs());
        assert_eq!((layers[0].input, layers[1].input), (A, B));
        assert!((layers[1].opacity - 0.5).abs() < 1e-6);
        let events: Vec<_> = (0..3).flat_map(|_| show.advance_frame()).collect();
        assert_eq!(events.len(), 3);
        let kind = TransitionKind::Fade;
        assert_eq!(events[0], Event::MixTransitionCompleted { mix: MIX, kind });
        assert_eq!(*state(&show, MIX), *mix(Some(A), Some(B)).mix().unwrap());
    }

    #[test]
    fn a_mix_follows_its_own_t_bar() {
        let mut show = show();
        show.apply(position(0.25)).unwrap();
        let moved = show.apply(position(0.5)).unwrap();
        let position_changed = Event::MixTransitionPositionChanged {
            mix: MIX,
            position: 0.5,
        };
        assert_eq!(moved, [position_changed]);
        let cancelled = show.apply(position(0.0)).unwrap();
        let kind = TransitionKind::Fade;
        assert_eq!(
            cancelled,
            [Event::MixTransitionCancelled { mix: MIX, kind }]
        );
        assert_eq!(state(&show, MIX).program, Some(A));
        assert_eq!(show.apply(position(1.0)).unwrap().len(), 4);
        assert_eq!(state(&show, MIX).program, Some(B));
        let bad = show.apply(position(f32::NAN));
        assert_eq!(bad, Err(ActionError::InvalidPosition));
        let custom = Action::SetMixPosition {
            mix: MIX,
            kind: TransitionKind::Custom(1),
            position: 0.5,
        };
        assert_eq!(show.apply(custom), Err(ActionError::NotInMix));
        let stinger = Action::MixTransition {
            mix: MIX,
            kind: TransitionKind::Stinger(1),
            duration_ms: 0,
        };
        assert_eq!(show.apply(stinger), Err(ActionError::NotInMix));
    }

    #[test]
    fn a_mix_is_never_inside_itself() {
        let mut show = show();
        let before = show.clone();
        let inside = InputLayer {
            input: OUTER,
            transform: Transform::IDENTITY,
        };
        for action in [
            Action::SetMixPreview {
                mix: MIX,
                input: OUTER,
            },
            Action::SetMixProgram {
                mix: MIX,
                input: MIX,
            },
            Action::SetSource {
                input: A,
                source: mix(Some(OUTER), None),
            },
            Action::SetLayers {
                input: A,
                layers: vec![inside],
            },
        ] {
            assert_eq!(show.apply(action), Err(ActionError::InvalidLayers));
        }
        let missing = InputId(9);
        let refused = add(&mut show, mix(Some(missing), None));
        assert_eq!(refused, Err(ActionError::UnknownInput(missing)));
        assert_eq!(show, before);
    }

    #[test]
    fn sound_and_tally_follow_the_mix() {
        let mut show = show();
        for input in [A, B] {
            let audio = AudioChannel {
                follow_video: true,
                ..AudioChannel::UNITY
            };
            show.apply(Action::SetAudio { input, audio }).unwrap();
        }
        let gains = |show: &Show| {
            let gains = show.audio_gains();
            [gains[0].1, gains[1].1]
        };
        assert_eq!(gains(&show), [0.0, 0.0]);
        show.apply(Action::SetProgram { input: OUTER }).unwrap();
        assert_eq!(gains(&show), [1.0, 0.0]);
        let tallies = show.tallies();
        assert_eq!(tallies.of(A), Some(Tally::Program));
        assert_eq!(tallies.of(B), Some(Tally::Preview));
        show.apply(position(0.25)).unwrap();
        assert_eq!(gains(&show), [0.75, 0.25]);
        assert_eq!(show.tallies().of(B), Some(Tally::Program));
    }

    #[test]
    fn a_removed_input_leaves_the_mix() {
        let mut show = show();
        let events = show.apply(Action::RemoveInput { input: A }).unwrap();
        assert!(events.contains(&Event::MixProgramChanged {
            mix: MIX,
            from: Some(A),
            to: None
        }));
        assert_eq!(*state(&show, MIX), *mix(Some(B), None).mix().unwrap());
    }

    #[test]
    fn a_file_keeps_the_mix_and_refuses_loops() {
        let mut show = show();
        show.apply(fade(1000)).unwrap();
        let text = show.to_show_file();
        let loaded = Show::from_show_file(&text).unwrap();
        assert_eq!(*state(&loaded, MIX), *mix(Some(B), Some(A)).mix().unwrap());
        for id in [MIX, InputId(9)] {
            let bad = text.replace("\"preview\": 2", &format!("\"preview\": {}", id.0));
            assert_ne!(bad, text);
            assert!(Show::from_show_file(&bad).is_err());
        }
    }

    #[test]
    fn a_scene_brings_its_mix_back() {
        let mut show = show();
        show.apply(Action::SetProgram { input: OUTER }).unwrap();
        let name = String::from("Start");
        let save = Action::SaveScene {
            name: name.clone(),
            keep_overlays: Vec::new(),
        };
        show.apply(save).unwrap();
        show.apply(Action::CutMix { mix: MIX }).unwrap();
        show.apply(fade(1000)).unwrap();
        let events = show.apply(Action::RecallScene { name }).unwrap();
        let kind = TransitionKind::Fade;
        assert!(events.contains(&Event::MixTransitionCancelled { mix: MIX, kind }));
        assert_eq!(*state(&show, MIX), *mix(Some(B), Some(A)).mix().unwrap());
    }

    #[test]
    fn a_backup_takes_over_inside_a_mix() {
        let mut show = show();
        let backup = Some(B);
        show.apply(Action::SetBackup { input: A, backup }).unwrap();
        show.set_failed([A].into());
        let events = show.advance_frame();
        assert!(events.contains(&Event::BackupTookOver {
            input: A,
            backup: B
        }));
        assert_eq!(state(&show, MIX).program, Some(B));
    }
}

use serde::{Deserialize, Serialize};

use crate::{
    ActionError, Event, InputId, InputSource, Playback, Show, TransitionButton, TransitionKind,
};

/// A clip with see-through parts that covers the screen while the shot behind it changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stinger {
    pub input: InputId,
    /// When the clip covers the whole screen, so the change behind it is not seen.
    pub cut_ms: u32,
    pub duration_ms: u32,
}

pub type Stingers = [Option<Stinger>; Stinger::COUNT];

impl Stinger {
    pub const COUNT: usize = 8;

    pub(crate) fn is_valid(self) -> bool {
        (1..=TransitionButton::MAX_DURATION_MS).contains(&self.duration_ms)
            && self.cut_ms <= self.duration_ms
    }
}

pub(crate) fn can_sting(source: &InputSource) -> bool {
    matches!(
        source,
        InputSource::Video { .. } | InputSource::ImageSequence { .. }
    )
}

/// The clip in front of a running transition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cover {
    pub input: InputId,
    pub cut_frame: u32,
}

impl Show {
    pub fn stingers(&self) -> &Stingers {
        &self.stingers
    }

    pub(crate) fn set_stinger(
        &mut self,
        slot: usize,
        stinger: Option<Stinger>,
    ) -> Result<Vec<Event>, ActionError> {
        let index = slot.checked_sub(1).filter(|i| *i < Stinger::COUNT);
        let index = index.ok_or(ActionError::InvalidStinger)?;
        if let Some(s) = stinger {
            let input = self.input(s.input);
            let input = input.ok_or(ActionError::UnknownInput(s.input))?;
            if !can_sting(&input.source) {
                return Err(ActionError::NotAClip(s.input));
            }
            if !s.is_valid() {
                return Err(ActionError::InvalidStinger);
            }
        }
        if self.stingers[index] == stinger {
            return Ok(Vec::new());
        }
        let old = std::mem::replace(&mut self.stingers[index], stinger);
        let mut events = vec![Event::StingerChanged { slot, stinger }];
        if let Some(s) = stinger
            && old.is_none_or(|old| old.input != s.input)
            && self.cover_input() != Some(s.input)
        {
            events.extend(self.cue(s.input));
        }
        Ok(events)
    }

    /// The stinger a transition to `to` needs, or `None` for other kinds.
    pub(crate) fn stinger(
        &self,
        kind: TransitionKind,
        to: InputId,
    ) -> Result<Option<Stinger>, ActionError> {
        let TransitionKind::Stinger(slot) = kind else {
            return Ok(None);
        };
        let index = usize::from(slot).checked_sub(1);
        let stinger = index
            .and_then(|i| self.stingers.get(i).copied().flatten())
            .ok_or(ActionError::NoStinger(slot))?;
        if stinger.input == to || self.program == Some(stinger.input) {
            return Err(ActionError::InputInUse(stinger.input));
        }
        Ok(Some(stinger))
    }

    pub(crate) fn cover_input(&self) -> Option<InputId> {
        self.transition()?.cover.map(|c| c.input)
    }

    /// Waits at the first picture, so the clip starts without a delay.
    pub(crate) fn cue(&mut self, input: InputId) -> Vec<Event> {
        let mut events = Vec::new();
        let playback = Playback {
            playing: false,
            looping: false,
        };
        if let Ok(current) = self.playback_mut(input)
            && *current != playback
        {
            *current = playback;
            events.push(Event::PlaybackChanged { input, playback });
        }
        self.uncued.remove(&input);
        events.push(Event::Seeked {
            input,
            position_ms: 0,
        });
        events
    }

    pub(crate) fn play_cued(&mut self, input: InputId) -> Vec<Event> {
        let mut events = Vec::new();
        if self.uncued.contains(&input) {
            events = self.cue(input);
        }
        if let Ok(current) = self.playback_mut(input) {
            current.playing = true;
            let playback = *current;
            events.push(Event::PlaybackChanged { input, playback });
        }
        self.uncued.insert(input);
        events
    }

    pub(crate) fn clear_stingers_of(&mut self, input: InputId) -> Vec<Event> {
        let mut events = Vec::new();
        for (slot, stinger) in (1..).zip(&mut self.stingers) {
            if stinger.take_if(|s| s.input == input).is_some() {
                events.push(Event::StingerChanged {
                    slot,
                    stinger: None,
                });
            }
        }
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Action, AudioChannel, OverlayEffect, Rgba, VideoFormat};

    const A: InputId = InputId(1);
    const B: InputId = InputId(2);
    const CLIP: InputId = InputId(3);
    const GO: Action = Action::Transition {
        kind: TransitionKind::Stinger(8),
        duration_ms: 0,
    };

    // At 60 frames a second: the change is after 6 frames, the end after 12.
    const STINGER: Stinger = Stinger {
        input: CLIP,
        cut_ms: 100,
        duration_ms: 200,
    };

    fn set(slot: usize, stinger: Option<Stinger>) -> Action {
        Action::SetStinger { slot, stinger }
    }

    fn show() -> Show {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        let color = InputSource::Color { color: Rgba::BLACK };
        let clip = InputSource::Video {
            path: "sting.mov".into(),
            playback: Playback {
                playing: true,
                looping: true,
            },
        };
        for (name, source) in [("A", color.clone()), ("B", color), ("Clip", clip)] {
            let name = name.into();
            show.apply(Action::AddInput { name, source }).unwrap();
        }
        show.apply(Action::SetProgram { input: A }).unwrap();
        show.apply(Action::SetPreview { input: B }).unwrap();
        show.apply(set(8, Some(STINGER))).unwrap();
        show
    }

    fn seen(show: &Show) -> Vec<InputId> {
        let layers = show.program_composition().layers;
        layers.iter().map(|l| l.input).collect()
    }

    fn playing(show: &mut Show) -> bool {
        show.playback_mut(CLIP).unwrap().playing
    }

    #[test]
    fn the_shot_changes_behind_the_clip() {
        let mut show = show();
        for input in [A, B] {
            let audio = AudioChannel {
                follow_video: true,
                ..AudioChannel::UNITY
            };
            show.apply(Action::SetAudio { input, audio }).unwrap();
        }
        assert!(!playing(&mut show), "it waits at its start");
        show.apply(GO).unwrap();
        assert!(playing(&mut show));
        for _ in 0..5 {
            assert_eq!(show.advance_frame(), []);
        }
        assert_eq!(seen(&show), [A, CLIP]);
        assert_eq!(show.audio_gains()[..2], [(A, 1.0), (B, 0.0)]);
        show.advance_frame();
        assert_eq!(seen(&show), [B, CLIP]);
        assert_eq!(show.audio_gains()[..2], [(A, 0.0), (B, 1.0)]);
        for _ in 0..5 {
            assert_eq!(show.advance_frame(), []);
        }
        let events = show.advance_frame();
        assert!(events.contains(&Event::Seeked {
            input: CLIP,
            position_ms: 0
        }));
        assert_eq!(seen(&show), [B]);
        assert_eq!(show.preview(), Some(A));
        assert!(!playing(&mut show), "it waits for the next time");
    }

    #[test]
    fn a_clip_that_was_moved_starts_over() {
        let mut show = show();
        let seeked = |events: &[Event]| events.iter().any(|e| matches!(e, Event::Seeked { .. }));
        let mut once = show.clone();
        assert!(!seeked(&once.apply(GO).unwrap()));
        show.apply(Action::Seek {
            input: CLIP,
            position_ms: 50,
        })
        .unwrap();
        assert!(seeked(&show.apply(GO).unwrap()));
    }

    #[test]
    fn bad_stingers_change_nothing() {
        let mut show = show();
        let before = show.clone();
        let with = |change: fn(&mut Stinger)| {
            let mut stinger = STINGER;
            change(&mut stinger);
            set(1, Some(stinger))
        };
        let kind = TransitionKind::Stinger(2);
        let effect = OverlayEffect {
            enter: kind,
            ..OverlayEffect::default()
        };
        for (action, error) in [
            (set(0, None), ActionError::InvalidStinger),
            (set(9, Some(STINGER)), ActionError::InvalidStinger),
            (with(|s| s.cut_ms = 201), ActionError::InvalidStinger),
            (with(|s| s.input = A), ActionError::NotAClip(A)),
            (
                with(|s| s.input = InputId(9)),
                ActionError::UnknownInput(InputId(9)),
            ),
            (
                Action::Transition {
                    kind,
                    duration_ms: 0,
                },
                ActionError::NoStinger(2),
            ),
            (
                Action::QuickPlay {
                    input: CLIP,
                    kind: TransitionKind::Stinger(8),
                    duration_ms: 0,
                },
                ActionError::InputInUse(CLIP),
            ),
            (
                Action::SetTransitionPosition {
                    kind: TransitionKind::Stinger(8),
                    position: 0.5,
                },
                ActionError::StingerByHand,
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
    fn a_clip_cannot_leave_while_it_plays_and_empties_its_slot() {
        let mut show = show();
        let mut running = show.clone();
        running.apply(GO).unwrap();
        let remove = Action::RemoveInput { input: CLIP };
        assert_eq!(
            running.apply(remove.clone()),
            Err(ActionError::InputInUse(CLIP))
        );
        let events = show.apply(remove).unwrap();
        assert!(events.contains(&Event::StingerChanged {
            slot: 8,
            stinger: None
        }));
        assert_eq!(show.stingers(), &Stingers::default());
    }

    #[test]
    fn a_stinger_only_takes_another_clip() {
        let mut show = show();
        let set = |source| Action::SetSource {
            input: CLIP,
            source,
        };
        let clip = set(InputSource::Video {
            path: "other.mov".into(),
            playback: Playback {
                playing: true,
                looping: true,
            },
        });
        let mut running = show.clone();
        running.apply(GO).unwrap();
        let busy = running.apply(clip.clone());
        assert_eq!(busy, Err(ActionError::InputInUse(CLIP)));
        let color = set(InputSource::Color { color: Rgba::BLACK });
        assert_eq!(show.apply(color), Err(ActionError::NotAClip(CLIP)));
        let events = show.apply(clip).unwrap();
        assert_eq!(events[0], Event::SourceChanged { input: CLIP });
        assert!(!playing(&mut show), "it waits at its start");
        assert_eq!(show.stingers()[7], Some(STINGER));
    }

    #[test]
    fn stingers_are_saved_ready_to_run() {
        let mut show = show();
        let saved = show.to_show_file();
        assert_eq!(Show::from_show_file(&saved).unwrap(), show);
        show.apply(GO).unwrap();
        let mut loaded = Show::from_show_file(&show.to_show_file()).unwrap();
        assert_eq!(loaded.stingers()[7], Some(STINGER));
        assert!(!playing(&mut loaded));
        let bad = saved.replace("\"cut_ms\": 100", "\"cut_ms\": 900");
        assert!(Show::from_show_file(&bad).is_err());
    }
}

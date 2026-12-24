use serde::{Deserialize, Serialize};

use crate::{ActionError, Event, InputId, Layer, Show, TransitionButton, TransitionKind};

/// How inputs come onto an overlay channel and go off it. Zero is instant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct OverlayEffect {
    pub enter: TransitionKind,
    pub enter_ms: u32,
    /// Plays backwards: an input that leaves with a slide goes off where it would come on.
    pub leave: TransitionKind,
    pub leave_ms: u32,
}

impl Default for OverlayEffect {
    fn default() -> Self {
        Self {
            enter: TransitionKind::Fade,
            enter_ms: 0,
            leave: TransitionKind::Fade,
            leave_ms: 0,
        }
    }
}

impl OverlayEffect {
    /// A new show has this many channels. Using a higher one adds it.
    pub const CHANNELS: usize = 8;
    pub const MAX_CHANNELS: usize = 1000;
    pub const MAX_DURATION_MS: u32 = TransitionButton::MAX_DURATION_MS;

    pub(crate) fn is_valid(self) -> bool {
        let covers = |kind| matches!(kind, TransitionKind::Stinger(_));
        self.enter_ms.max(self.leave_ms) <= Self::MAX_DURATION_MS
            && !covers(self.enter)
            && !covers(self.leave)
    }
}

pub(crate) fn overlay_index(channel: usize) -> Result<usize, ActionError> {
    if (1..=OverlayEffect::MAX_CHANNELS).contains(&channel) {
        Ok(channel - 1)
    } else {
        Err(ActionError::InvalidOverlay)
    }
}

/// An input on its way onto or off an overlay channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Move {
    index: usize,
    pub(crate) input: InputId,
    kind: TransitionKind,
    leaving: bool,
    /// The title or graphic moves by itself, instead of the whole picture.
    own: bool,
    elapsed: u32,
    total: u32,
}

impl Move {
    /// How far on air the input is, from 0 to 1.
    #[allow(clippy::cast_precision_loss)]
    fn amount(self) -> f32 {
        let done = self.elapsed as f32 / self.total as f32;
        if self.leaving { 1.0 - done } else { done }
    }
}

impl Show {
    pub fn overlay_effects(&self) -> &[OverlayEffect] {
        &self.overlay_effects
    }

    pub(crate) fn set_overlay_effect(
        &mut self,
        channel: usize,
        effect: OverlayEffect,
    ) -> Result<Vec<Event>, ActionError> {
        if !effect.is_valid() {
            return Err(ActionError::InvalidOverlayEffect);
        }
        let index = overlay_index(channel)?;
        let saved = self.overlay_effects.get(index).copied();
        if saved.unwrap_or_default() == effect {
            return Ok(Vec::new());
        }
        self.add_overlays(channel);
        self.overlay_effects[index] = effect;
        Ok(vec![Event::OverlayEffectChanged { channel, effect }])
    }

    pub(crate) fn set_overlay(
        &mut self,
        channel: usize,
        input: Option<InputId>,
    ) -> Result<Vec<Event>, ActionError> {
        if let Some(id) = input {
            self.ensure_exists(id)?;
        }
        let index = overlay_index(channel)?;
        if self.overlays.get(index).copied().flatten() == input {
            return Ok(Vec::new());
        }
        self.add_overlays(channel);
        let old = std::mem::replace(&mut self.overlays[index], input);
        // Reversing halfway carries on from where the input is, without a jump.
        let old = old.map(|id| (id, self.overlay_amount(index, id)));
        let new = input.map(|id| (id, self.overlay_amount(index, id)));
        self.stop_moves(index);
        let effect = self.overlay_effects[index];
        if let Some((id, amount)) = old {
            if self.is_animated(id) {
                let frames = self.rewind_motion(id);
                self.start_own_move(index, id, true, frames);
            } else {
                self.start_move(index, id, true, effect, 1.0 - amount.unwrap_or(1.0));
            }
        }
        if let Some((id, amount)) = new {
            if self.is_animated(id) {
                self.start_own_move(index, id, false, self.motion_left(id));
            } else {
                self.start_move(index, id, false, effect, amount.unwrap_or(0.0));
            }
        }
        Ok(vec![Event::OverlayChanged { channel, input }])
    }

    /// Makes sure there are at least `count` channels.
    pub(crate) fn add_overlays(&mut self, count: usize) {
        let count = count.max(self.overlays.len());
        self.overlays.resize(count, None);
        self.overlay_effects.resize(count, OverlayEffect::default());
    }

    pub(crate) fn stop_moves(&mut self, index: usize) {
        self.overlay_moves.retain(|m| m.index != index);
    }

    fn overlay_amount(&self, index: usize, input: InputId) -> Option<f32> {
        self.overlay_moves
            .iter()
            .find(|m| m.index == index && m.input == input)
            .map(|m| m.amount())
    }

    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        clippy::cast_sign_loss
    )]
    fn start_move(
        &mut self,
        index: usize,
        input: InputId,
        leaving: bool,
        effect: OverlayEffect,
        done: f32,
    ) {
        let (kind, ms) = if leaving {
            (effect.leave, effect.leave_ms)
        } else {
            (effect.enter, effect.enter_ms)
        };
        if ms == 0 {
            return;
        }
        let total = self.format.frame_rate.frames_for_millis(ms);
        self.overlay_moves.push(Move {
            index,
            input,
            kind,
            leaving,
            own: false,
            elapsed: (done * total as f32).round() as u32,
            total,
        });
    }

    fn start_own_move(&mut self, index: usize, input: InputId, leaving: bool, total: u32) {
        if total > 0 {
            self.overlay_moves.push(Move {
                index,
                input,
                kind: TransitionKind::Fade,
                leaving,
                own: true,
                elapsed: 0,
                total,
            });
        }
    }

    /// Titles and graphics that are going off by themselves.
    pub(crate) fn rewinding(&self) -> impl Iterator<Item = InputId> {
        let moves = self.overlay_moves.iter();
        moves.filter(|m| m.own && m.leaving).map(|m| m.input)
    }

    pub(crate) fn advance_overlays(&mut self) -> Vec<Event> {
        for m in &mut self.overlay_moves {
            m.elapsed += 1;
        }
        self.overlay_moves
            .extract_if(.., |m| m.elapsed >= m.total)
            .map(|m| {
                let (channel, input) = (m.index + 1, m.input);
                if m.leaving {
                    Event::OverlayLeft { channel, input }
                } else {
                    Event::OverlayEntered { channel, input }
                }
            })
            .collect()
    }

    /// The overlays from bottom to top, with an input that leaves below the one replacing it.
    pub(crate) fn overlay_layers(&self) -> Vec<Layer> {
        let mut layers = Vec::new();
        for (index, slot) in self.overlays.iter().enumerate() {
            let moves = || self.overlay_moves.iter().filter(|m| m.index == index);
            let settled = slot.filter(|id| !moves().any(|m| m.input == *id));
            for m in moves() {
                let placed = self.layer(m.input);
                let amount = if m.own { 1.0 } else { m.amount() };
                layers.extend(m.kind.layers(None, placed, amount));
            }
            layers.extend(settled.map(|id| self.layer(id)));
        }
        layers
    }

    /// How much of an input the overlay channels show, from 0 to 1.
    pub(crate) fn on_overlay(&self, id: InputId) -> f32 {
        let moving = self.overlay_moves.iter().filter(|m| m.input == id);
        let settled = (0..)
            .zip(&self.overlays)
            .any(|(index, slot)| *slot == Some(id) && self.overlay_amount(index, id).is_none());
        moving
            .map(|m| m.amount())
            .fold(f32::from(u8::from(settled)), f32::max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Action, AudioChannel, InputSource, Rgba, VideoFormat};

    const A: InputId = InputId(1);
    const B: InputId = InputId(2);

    fn show(effect: OverlayEffect) -> Show {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        for input in [A, B] {
            let source = InputSource::Color { color: Rgba::BLACK };
            let name = "Logo".into();
            show.apply(Action::AddInput { name, source }).unwrap();
            let audio = AudioChannel {
                follow_video: true,
                ..AudioChannel::UNITY
            };
            show.apply(Action::SetAudio { input, audio }).unwrap();
        }
        let action = Action::SetOverlayEffect { channel: 2, effect };
        assert_eq!(show.apply(action.clone()).unwrap().len(), 1);
        assert_eq!(show.apply(action).unwrap(), []);
        show
    }

    fn put(show: &mut Show, input: Option<InputId>) {
        show.apply(Action::SetOverlay { channel: 2, input })
            .unwrap();
    }

    fn run(show: &mut Show, frames: u32) -> Vec<Event> {
        (0..frames).flat_map(|_| show.advance_frame()).collect()
    }

    fn layers(show: &Show) -> Vec<(InputId, f32)> {
        let layers = show.program_composition().layers;
        layers.iter().map(|l| (l.input, l.opacity)).collect()
    }

    // Twenty frames in and ten out, at the default 60 frames a second.
    const FADES: OverlayEffect = OverlayEffect {
        enter: TransitionKind::Fade,
        enter_ms: 333,
        leave: TransitionKind::Fade,
        leave_ms: 166,
    };

    #[test]
    fn an_overlay_fades_in_and_out_with_its_sound() {
        let mut show = show(FADES);
        put(&mut show, Some(A));
        assert_eq!(layers(&show), [(A, 0.0)]);
        assert_eq!(run(&mut show, 10), []);
        assert_eq!(layers(&show), [(A, 0.5)]);
        assert_eq!(show.audio_gains()[0], (A, 0.5));
        let entered = Event::OverlayEntered {
            channel: 2,
            input: A,
        };
        assert_eq!(run(&mut show, 60), [entered]);
        assert_eq!(layers(&show), [(A, 1.0)]);

        put(&mut show, None);
        assert_eq!(layers(&show), [(A, 1.0)]);
        run(&mut show, 5);
        assert_eq!(layers(&show), [(A, 0.5)]);
        let left = Event::OverlayLeft {
            channel: 2,
            input: A,
        };
        assert_eq!(run(&mut show, 60), [left]);
        assert_eq!(layers(&show), []);
        assert_eq!(show.audio_gains()[0], (A, 0.0));
    }

    #[test]
    fn turning_back_halfway_does_not_jump() {
        let mut show = show(FADES);
        put(&mut show, Some(A));
        run(&mut show, 10);
        put(&mut show, None);
        assert_eq!(layers(&show), [(A, 0.5)]);
        put(&mut show, Some(A));
        assert_eq!(layers(&show), [(A, 0.5)]);
        put(&mut show, Some(B));
        assert_eq!(layers(&show), [(A, 0.5), (B, 0.0)]);
        assert_eq!(run(&mut show, 60).len(), 2);
        assert_eq!(layers(&show), [(B, 1.0)]);
    }

    #[test]
    fn a_removed_input_stops_moving() {
        let mut show = show(FADES);
        put(&mut show, Some(A));
        run(&mut show, 3);
        show.apply(Action::RemoveInput { input: A }).unwrap();
        assert_eq!(layers(&show), []);
        assert_eq!(run(&mut show, 60), []);
    }

    #[test]
    fn a_higher_channel_is_added_when_it_is_used() {
        let mut show = show(FADES);
        let set = |channel, input| Action::SetOverlay { channel, input };
        assert_eq!(show.apply(set(40, None)).unwrap(), []);
        assert_eq!(show.overlays().len(), 8);
        show.apply(set(40, Some(A))).unwrap();
        show.apply(set(3, Some(B))).unwrap();
        let effect = Action::SetOverlayEffect {
            channel: 41,
            effect: FADES,
        };
        show.apply(effect).unwrap();
        assert_eq!(layers(&show), [(B, 1.0), (A, 1.0)]);

        let loaded = Show::from_show_file(&show.to_show_file()).unwrap();
        assert_eq!(loaded, show);
        assert_eq!(loaded.overlays().len(), 41);
    }

    #[test]
    fn effects_are_saved_and_checked() {
        let show = show(FADES);
        let text = show.to_show_file();
        let loaded = Show::from_show_file(&text).unwrap();
        assert_eq!(loaded.overlay_effects()[1], FADES);
        let long = text.replace("333", "60001");
        assert!(Show::from_show_file(&long).is_err());

        let mut show = show;
        let effect = OverlayEffect {
            leave_ms: 60_001,
            ..FADES
        };
        let set = |channel, effect| Action::SetOverlayEffect { channel, effect };
        assert_eq!(
            show.apply(set(1, effect)),
            Err(ActionError::InvalidOverlayEffect)
        );
        for channel in [0, 1001] {
            assert_eq!(
                show.apply(set(channel, FADES)),
                Err(ActionError::InvalidOverlay)
            );
        }
    }
}

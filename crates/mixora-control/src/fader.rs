use mixora_core::{Action, AudioBus, AudioChannel, InputId, Show, TransitionKind};
use serde::Deserialize;

/// A fader of a controller, from 0.0 to 1.0.
#[derive(Debug, Clone)]
pub(crate) struct Fader {
    target: Target,
    /// The end the T-bar started from, once it has been moved.
    from_top: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Target {
    TBar(TransitionKind),
    Input(InputId),
    Bus(AudioBus),
}

impl Fader {
    pub(crate) fn new(target: Target) -> Self {
        let from_top = None;
        Self { target, from_top }
    }

    pub(crate) fn action(&mut self, level: f32, show: &Show) -> Option<Action> {
        Some(match self.target {
            Target::TBar(kind) => {
                let from_top = self.from_top.get_or_insert(level > 0.5);
                let position = if *from_top { 1.0 - level } else { level };
                // The far end becomes the start of the next transition.
                if position >= 1.0 {
                    *from_top = !*from_top;
                }
                Action::SetTransitionPosition { kind, position }
            }
            Target::Input(input) => {
                let mut audio = show.input(input)?.audio;
                audio.gain_db = level_db(level);
                Action::SetAudio { input, audio }
            }
            Target::Bus(bus) => {
                let mut settings = show.bus(bus);
                settings.gain_db = level_db(level);
                Action::SetBus { bus, settings }
            }
        })
    }
}

/// The same curve as other mixers: halfway is about -24 dB, the top is 0 dB.
fn level_db(level: f32) -> f32 {
    (80.0 * level.log10()).max(AudioChannel::MIN_GAIN_DB)
}

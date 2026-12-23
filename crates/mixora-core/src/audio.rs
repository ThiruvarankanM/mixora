use serde::{Deserialize, Serialize};

/// One input's strip on the audio mixer.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioChannel {
    /// Fader level in dB. [`AudioChannel::MIN_GAIN_DB`] is fully down (silence).
    pub gain_db: f32,
    pub muted: bool,
    /// While any input is soloed, only soloed inputs are heard.
    pub solo: bool,
    /// Heard only while the input is on program or an overlay, fading with transitions.
    pub follow_video: bool,
    /// Plays this input's audio later, to match late video.
    pub delay_ms: u32,
}

impl AudioChannel {
    pub const UNITY: Self = Self {
        gain_db: 0.0,
        muted: false,
        solo: false,
        follow_video: false,
        delay_ms: 0,
    };
    pub const MIN_GAIN_DB: f32 = -96.0;
    pub const MAX_GAIN_DB: f32 = 12.0;
    pub const MAX_DELAY_MS: u32 = 2000;

    pub fn is_valid(&self) -> bool {
        (Self::MIN_GAIN_DB..=Self::MAX_GAIN_DB).contains(&self.gain_db)
            && self.delay_ms <= Self::MAX_DELAY_MS
    }

    /// Amplitude factor from the fader alone, ignoring mute and solo.
    pub fn fader_gain(&self) -> f32 {
        if self.gain_db <= Self::MIN_GAIN_DB {
            0.0
        } else {
            10f32.powf(self.gain_db / 20.0)
        }
    }
}

impl Default for AudioChannel {
    fn default() -> Self {
        Self::UNITY
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(gain_db: f32) -> AudioChannel {
        AudioChannel {
            gain_db,
            ..AudioChannel::UNITY
        }
    }

    #[test]
    fn fader_gain_follows_decibels() {
        assert!((at(0.0).fader_gain() - 1.0).abs() < 1e-6);
        assert!((at(-6.0).fader_gain() - 0.501).abs() < 1e-3);
        assert!((at(12.0).fader_gain() - 3.981).abs() < 1e-3);
        assert!(at(AudioChannel::MIN_GAIN_DB).fader_gain().abs() < f32::EPSILON);
    }

    #[test]
    fn validates_range() {
        assert!(at(-96.0).is_valid() && at(12.0).is_valid());
        assert!(
            !AudioChannel {
                delay_ms: 2001,
                ..AudioChannel::UNITY
            }
            .is_valid()
        );
        assert!(!at(12.5).is_valid() && !at(-97.0).is_valid() && !at(f32::NAN).is_valid());
    }
}

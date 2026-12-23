use serde::{Deserialize, Serialize};

use crate::{AudioBus, BusSet};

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
    pub eq: Equalizer,
    /// Silences the input while it is quieter than this. `None` is off.
    pub gate_db: Option<f32>,
    pub compressor: Option<Compressor>,
    /// The mixes this input is heard on.
    pub buses: BusSet,
    /// The mix a guest in this input hears, without themselves.
    pub hears: AudioBus,
}

/// Bass, middle and treble, each from -15 to 15 dB.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Equalizer {
    pub low_db: f32,
    pub mid_db: f32,
    pub high_db: f32,
}

impl Equalizer {
    pub const FLAT: Self = Self {
        low_db: 0.0,
        mid_db: 0.0,
        high_db: 0.0,
    };
    pub const MAX_DB: f32 = 15.0;

    fn is_valid(&self) -> bool {
        [self.low_db, self.mid_db, self.high_db]
            .iter()
            .all(|db| (-Self::MAX_DB..=Self::MAX_DB).contains(db))
    }
}

/// Turns down sound above `threshold_db`, so loud and quiet parts are closer together.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Compressor {
    /// -60 to 0.
    pub threshold_db: f32,
    /// How many dB above the threshold become one, 1 to 20.
    pub ratio: f32,
    /// Added afterwards, 0 to 24.
    pub makeup_db: f32,
}

impl Compressor {
    pub const MIN_THRESHOLD_DB: f32 = -60.0;
    pub const MAX_RATIO: f32 = 20.0;
    pub const MAX_MAKEUP_DB: f32 = 24.0;

    fn is_valid(&self) -> bool {
        (Self::MIN_THRESHOLD_DB..=0.0).contains(&self.threshold_db)
            && (1.0..=Self::MAX_RATIO).contains(&self.ratio)
            && (0.0..=Self::MAX_MAKEUP_DB).contains(&self.makeup_db)
    }
}

impl Default for Compressor {
    /// Suits speech.
    fn default() -> Self {
        Self {
            threshold_db: -20.0,
            ratio: 3.0,
            makeup_db: 0.0,
        }
    }
}

impl AudioChannel {
    pub const UNITY: Self = Self {
        gain_db: 0.0,
        muted: false,
        solo: false,
        follow_video: false,
        delay_ms: 0,
        eq: Equalizer::FLAT,
        gate_db: None,
        compressor: None,
        buses: BusSet::MASTER,
        hears: AudioBus::Master,
    };
    pub const MIN_GAIN_DB: f32 = -96.0;
    pub const MAX_GAIN_DB: f32 = 12.0;
    pub const MAX_DELAY_MS: u32 = 2000;
    pub const MIN_GATE_DB: f32 = -80.0;

    pub fn is_valid(&self) -> bool {
        (Self::MIN_GAIN_DB..=Self::MAX_GAIN_DB).contains(&self.gain_db)
            && self.delay_ms <= Self::MAX_DELAY_MS
            && self.eq.is_valid()
            && self
                .gate_db
                .is_none_or(|db| (Self::MIN_GATE_DB..=0.0).contains(&db))
            && self.compressor.is_none_or(|c| c.is_valid())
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
        for bad in [
            r#"{"eq": {"low_db": 15.5}}"#,
            r#"{"eq": {"high_db": -16}}"#,
            r#"{"gate_db": 1}"#,
            r#"{"gate_db": -81}"#,
            r#"{"compressor": {"ratio": 0.5}}"#,
            r#"{"compressor": {"threshold_db": 1}}"#,
            r#"{"compressor": {"makeup_db": 25}}"#,
        ] {
            let audio: AudioChannel = serde_json::from_str(bad).unwrap();
            assert!(!audio.is_valid(), "{bad}");
        }
        let edge = r#"{"eq": {"mid_db": -15}, "gate_db": -80, "compressor": {}}"#;
        assert!(
            serde_json::from_str::<AudioChannel>(edge)
                .unwrap()
                .is_valid()
        );
        assert!(!at(12.5).is_valid() && !at(-97.0).is_valid() && !at(f32::NAN).is_valid());
    }
}

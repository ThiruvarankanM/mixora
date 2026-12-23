use std::f32::consts::TAU;

use crate::Effects;

const RATE: f32 = 48_000.0;
const LOW_HZ: f32 = 120.0;
const MID_HZ: f32 = 1_000.0;
const HIGH_HZ: f32 = 8_000.0;
/// How long a gate stays open after the sound drops, so it does not chop words.
const GATE_HOLD: u32 = 4_800;

#[derive(Debug, Clone, Copy, Default)]
struct Coefficients {
    b: [f32; 3],
    a: [f32; 2],
}

#[derive(Debug, Clone, Copy)]
enum Band {
    Low,
    Mid,
    High,
}

impl Coefficients {
    /// The standard "Audio EQ Cookbook" shelves and peak.
    fn new(band: Band, gain_db: f32) -> Self {
        let a = 10f32.powf(gain_db / 40.0);
        let hz = match band {
            Band::Low => LOW_HZ,
            Band::Mid => MID_HZ,
            Band::High => HIGH_HZ,
        };
        let (sin, cos) = (TAU * hz / RATE).sin_cos();
        let alpha = sin * std::f32::consts::FRAC_1_SQRT_2;
        let slope = 2.0 * a.sqrt() * alpha;
        let (up, down) = (a + 1.0, a - 1.0);
        let (b, d) = match band {
            Band::Low => (
                [
                    a * (up - down * cos + slope),
                    2.0 * a * (down - up * cos),
                    a * (up - down * cos - slope),
                ],
                [
                    up + down * cos + slope,
                    -2.0 * (down + up * cos),
                    up + down * cos - slope,
                ],
            ),
            Band::Mid => (
                [1.0 + alpha * a, -2.0 * cos, 1.0 - alpha * a],
                [1.0 + alpha / a, -2.0 * cos, 1.0 - alpha / a],
            ),
            Band::High => (
                [
                    a * (up + down * cos + slope),
                    -2.0 * a * (down + up * cos),
                    a * (up + down * cos - slope),
                ],
                [
                    up - down * cos + slope,
                    2.0 * (down - up * cos),
                    up - down * cos - slope,
                ],
            ),
        };
        Self {
            b: b.map(|v| v / d[0]),
            a: [d[1] / d[0], d[2] / d[0]],
        }
    }

    fn filter(&self, state: &mut [f32; 2], x: f32) -> f32 {
        let y = self.b[0] * x + state[0];
        state[0] = settle(self.b[1] * x - self.a[0] * y + state[1]);
        state[1] = settle(self.b[2] * x - self.a[1] * y);
        y
    }
}

/// Tiny leftovers slow some processors down a lot.
fn settle(value: f32) -> f32 {
    if value.abs() < 1e-20 { 0.0 } else { value }
}

/// How far a value moves towards its target per sample to get most of the way in `ms`.
fn pace(ms: f32) -> f32 {
    1.0 - (-1000.0 / (ms * RATE)).exp()
}

fn from_db(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

/// Gate, equalizer and compressor for one stereo input, in that order.
#[derive(Debug)]
pub struct Processor {
    settings: Effects,
    bands: [Coefficients; 3],
    filters: [[[f32; 2]; 3]; 2],
    held: u32,
    gate: f32,
    loudness: f32,
    reduction_db: f32,
}

impl Processor {
    pub fn new(settings: Effects) -> Self {
        let [low, mid, high] = settings.eq_db;
        Self {
            settings,
            bands: [
                Coefficients::new(Band::Low, low),
                Coefficients::new(Band::Mid, mid),
                Coefficients::new(Band::High, high),
            ],
            filters: [[[0.0; 2]; 3]; 2],
            held: 0,
            gate: 1.0,
            loudness: 0.0,
            reduction_db: 0.0,
        }
    }

    /// Changes the settings without a jump in the sound.
    pub fn set(&mut self, settings: Effects) {
        if settings != self.settings {
            self.settings = settings;
            self.bands = Self::new(settings).bands;
        }
    }

    pub fn process(&mut self, samples: &mut [[f32; 2]]) {
        let equalize = self.settings.eq_db.iter().any(|db| *db != 0.0);
        for frame in samples {
            if let Some(threshold) = self.settings.gate_db {
                self.gate(frame, from_db(threshold));
            }
            if equalize {
                for (sample, filters) in frame.iter_mut().zip(&mut self.filters) {
                    for (band, state) in self.bands.iter().zip(filters) {
                        *sample = band.filter(state, *sample);
                    }
                }
            }
            self.compress(frame);
        }
    }

    fn gate(&mut self, frame: &mut [f32; 2], threshold: f32) {
        self.held = if peak(*frame) >= threshold {
            GATE_HOLD
        } else {
            self.held.saturating_sub(1)
        };
        let (target, ms) = if self.held > 0 {
            (1.0, 1.0)
        } else {
            (0.0, 60.0)
        };
        self.gate = settle(self.gate + (target - self.gate) * pace(ms));
        *frame = frame.map(|s| s * self.gate);
    }

    fn compress(&mut self, frame: &mut [f32; 2]) {
        let Some(settings) = self.settings.compressor else {
            return;
        };
        self.loudness = settle(peak(*frame).max(self.loudness * (1.0 - pace(150.0))));
        let over = 20.0 * self.loudness.max(1e-6).log10() - settings.threshold_db;
        let target = over.max(0.0) * (1.0 - 1.0 / settings.ratio);
        self.reduction_db += (target - self.reduction_db) * pace(5.0);
        let gain = from_db(settings.makeup_db - self.reduction_db);
        *frame = frame.map(|s| s * gain);
    }
}

fn peak(frame: [f32; 2]) -> f32 {
    frame[0].abs().max(frame[1].abs())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Compressor;

    const SECOND: usize = 48_000;

    fn tone(hz: f32, level_db: f32, length: usize) -> Vec<[f32; 2]> {
        #[allow(clippy::cast_precision_loss)]
        let at = |n: usize| (TAU * (hz * n as f32 / RATE).fract()).sin() * from_db(level_db);
        (0..length).map(|n| [at(n); 2]).collect()
    }

    /// The level, in dB, that a settled tone comes out at.
    fn out(settings: Effects, hz: f32, level_db: f32) -> f32 {
        let mut samples = tone(hz, level_db, SECOND);
        Processor::new(settings).process(&mut samples);
        let loudest = samples[SECOND / 2..]
            .iter()
            .copied()
            .map(peak)
            .fold(0.0, f32::max);
        20.0 * loudest.max(1e-6).log10()
    }

    #[track_caller]
    fn close(found: f32, wanted: f32) {
        assert!((found - wanted).abs() < 0.6, "{found} dB, not {wanted} dB");
    }

    #[test]
    fn neutral_settings_change_nothing() {
        let mut samples = tone(440.0, -6.0, 1000);
        Processor::new(Effects::default()).process(&mut samples);
        assert_eq!(samples, tone(440.0, -6.0, 1000));
    }

    #[test]
    fn each_band_moves_its_own_range() {
        for (band, hz) in [30.0, 1_000.0, 18_000.0].into_iter().enumerate() {
            for gain in [-12.0, 12.0] {
                let mut settings = Effects::default();
                settings.eq_db[band] = gain;
                close(out(settings, hz, -20.0), -20.0 + gain);
                let far = if band == 2 { 30.0 } else { 18_000.0 };
                close(out(settings, far, -20.0), -20.0);
            }
        }
    }

    #[test]
    fn the_gate_silences_only_quiet_sound() {
        let settings = Effects {
            gate_db: Some(-40.0),
            ..Effects::default()
        };
        assert!(out(settings, 440.0, -50.0) < -90.0);
        close(out(settings, 440.0, -30.0), -30.0);
        close(out(settings, 60.0, -39.0), -39.0);
    }

    #[test]
    fn the_gate_stays_open_through_short_pauses() {
        let mut gate = Processor::new(Effects {
            gate_db: Some(-40.0),
            ..Effects::default()
        });
        gate.process(&mut tone(440.0, -10.0, SECOND));
        gate.process(&mut vec![[0.0; 2]; 4_000]);
        assert!(gate.gate > 0.99);
        gate.process(&mut vec![[0.0; 2]; SECOND]);
        assert!(gate.gate < 0.01);
    }

    #[test]
    fn the_compressor_tames_loud_sound_by_its_ratio() {
        let settings = Effects {
            compressor: Some(Compressor {
                threshold_db: -20.0,
                ratio: 4.0,
                makeup_db: 0.0,
            }),
            ..Effects::default()
        };
        close(out(settings, 1_000.0, 0.0), -15.0);
        close(out(settings, 1_000.0, -8.0), -17.0);
        close(out(settings, 1_000.0, -30.0), -30.0);
        let mut louder = settings;
        louder.compressor.as_mut().unwrap().makeup_db = 6.0;
        close(out(louder, 1_000.0, -30.0), -24.0);
    }

    #[test]
    fn extreme_settings_stay_finite() {
        let mut processor = Processor::new(Effects {
            eq_db: [15.0; 3],
            gate_db: Some(-80.0),
            compressor: Some(Compressor {
                threshold_db: -60.0,
                ratio: 20.0,
                makeup_db: 24.0,
            }),
        });
        for hz in [20.0, 1_000.0, 20_000.0] {
            let mut samples = tone(hz, 12.0, SECOND);
            processor.process(&mut samples);
            processor.process(&mut vec![[0.0; 2]; SECOND]);
            assert!(samples.iter().flatten().all(|s| s.is_finite()));
        }
    }
}

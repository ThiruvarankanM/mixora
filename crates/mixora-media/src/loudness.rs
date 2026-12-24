use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use ebur128::{EbuR128, Mode};
use gstreamer as gst;
use gstreamer::prelude::*;

use crate::audio::{RATE, lock};
use crate::{Loudness, MediaError};

/// Frames between two readings: a tenth of a second.
const READING: usize = RATE as usize / 10;

/// Measures the loudness of the sound passing a pad, by EBU R128.
#[derive(Debug, Default)]
pub(crate) struct LoudnessMeter {
    reading: Arc<Mutex<Loudness>>,
    reset: Arc<AtomicBool>,
}

impl LoudnessMeter {
    pub fn on(pad: &gst::Pad) -> Result<Self, MediaError> {
        let fail = |e: &dyn std::fmt::Display| MediaError::Audio(e.to_string());
        // The histogram keeps memory constant however long the show is.
        let mode = Mode::M | Mode::S | Mode::I | Mode::LRA | Mode::TRUE_PEAK | Mode::HISTOGRAM;
        let meter = EbuR128::new(2, RATE as u32, mode).map_err(|e| fail(&e))?;
        let this = Self::default();
        let (reading, reset) = (this.reading.clone(), this.reset.clone());
        let state = Mutex::new((meter, Vec::new(), 0));
        pad.add_probe(gst::PadProbeType::BUFFER, move |_, info| {
            let (meter, samples, unread) = &mut *lock(&state);
            if reset.swap(false, Ordering::Relaxed) {
                restart(meter, samples);
                *unread = 0;
                *lock(&reading) = Loudness::default();
            }
            if let Some(map) = info.buffer().and_then(|b| b.map_readable().ok()) {
                samples.clear();
                samples.extend(
                    map.as_chunks::<4>()
                        .0
                        .iter()
                        .map(|&b| f32::from_le_bytes(b)),
                );
                if meter.add_frames_f32(samples).is_ok() {
                    *unread += samples.len() / 2;
                }
                if *unread >= READING {
                    *unread = 0;
                    *lock(&reading) = read(meter);
                }
            }
            gst::PadProbeReturn::Ok
        })
        .ok_or_else(|| fail(&"could not measure the loudness"))?;
        Ok(this)
    }

    pub fn reading(&self) -> Loudness {
        *lock(&self.reading)
    }

    pub fn reset(&self) {
        self.reset.store(true, Ordering::Relaxed);
    }
}

/// Warms the filters with the sound just before, or the cut would read as a peak.
fn restart(meter: &mut EbuR128, before: &[f32]) {
    meter.reset();
    let _ = meter.seed_frames_f32(before);
}

fn read(meter: &EbuR128) -> Loudness {
    let peak = [0, 1]
        .into_iter()
        .filter_map(|channel| meter.true_peak(channel).ok())
        .fold(0.0, f64::max);
    Loudness {
        momentary: tenths(meter.loudness_momentary().ok()),
        short_term: tenths(meter.loudness_shortterm().ok()),
        integrated: tenths(meter.loudness_global().ok()),
        range: tenths(meter.loudness_range().ok()),
        true_peak_db: tenths(Some(20.0 * peak.log10())),
    }
}

/// Meters show one decimal; silence has no value.
#[allow(clippy::cast_possible_truncation)]
fn tenths(value: Option<f64>) -> Option<f32> {
    let value = value.filter(|v| v.is_finite())?;
    Some(((value * 10.0).round() / 10.0) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Levels in dBFS and seconds of a stereo 1 kHz sine, as EBU Tech 3341 lists them.
    fn measure(parts: &[(f64, usize)]) -> Loudness {
        let mode = Mode::M | Mode::S | Mode::I | Mode::LRA | Mode::TRUE_PEAK | Mode::HISTOGRAM;
        let mut meter = EbuR128::new(2, RATE as u32, mode).unwrap();
        for &(level, seconds) in parts {
            let gain = 10_f64.powf(level / 20.0);
            #[allow(clippy::cast_precision_loss)]
            let samples: Vec<f64> = (0..seconds * RATE as usize)
                .map(|n| gain * (std::f64::consts::TAU * 1000.0 * n as f64 / f64::from(RATE)).sin())
                .flat_map(|v| [v, v])
                .collect();
            meter.add_frames_f64(&samples).unwrap();
        }
        read(&meter)
    }

    fn near(value: Option<f32>, expected: f32, tolerance: f32) {
        let value = value.unwrap();
        assert!(
            (value - expected).abs() <= tolerance + 0.01,
            "{value} not {expected}"
        );
    }

    #[test]
    fn steady_tones_read_their_level() {
        for level in [-23.0_f32, -33.0] {
            let loudness = measure(&[(level.into(), 20)]);
            near(loudness.momentary, level, 0.1);
            near(loudness.short_term, level, 0.1);
            near(loudness.integrated, level, 0.1);
            near(loudness.true_peak_db, level, 0.4);
            near(loudness.range, 0.0, 0.1);
        }
    }

    #[test]
    fn quiet_parts_do_not_lower_the_programme() {
        let parts = [(-36.0, 10), (-23.0, 60), (-36.0, 10)];
        near(measure(&parts).integrated, -23.0, 0.1);
        let parts = [
            (-72.0, 10),
            (-36.0, 10),
            (-23.0, 60),
            (-36.0, 10),
            (-72.0, 10),
        ];
        near(measure(&parts).integrated, -23.0, 0.1);
    }

    #[test]
    fn the_range_spans_quiet_to_loud() {
        near(measure(&[(-20.0, 20), (-30.0, 20)]).range, 10.0, 1.0);
        near(measure(&[(-20.0, 20), (-15.0, 20)]).range, 5.0, 1.0);
    }

    #[test]
    fn starting_again_inside_a_wave_adds_no_peak() {
        let mode = Mode::I | Mode::TRUE_PEAK;
        let mut meter = EbuR128::new(2, RATE as u32, mode).unwrap();
        #[allow(clippy::cast_precision_loss)]
        let samples: Vec<f32> = (0..RATE as usize)
            .map(|n| 0.1 * (std::f32::consts::TAU * 400.0 * n as f32 / RATE as f32).sin())
            .flat_map(|v| [v, v])
            .collect();
        // Cut at the top of a wave of 120 samples.
        let (before, after) = samples.split_at(2 * (4800 + 30));
        meter.add_frames_f32(before).unwrap();
        restart(&mut meter, before);
        meter.add_frames_f32(after).unwrap();
        near(read(&meter).true_peak_db, -20.0, 0.1);
    }

    #[test]
    fn silence_has_no_loudness() {
        assert_eq!(measure(&[(f64::NEG_INFINITY, 5)]).integrated, None);
        assert_eq!(measure(&[(f64::NEG_INFINITY, 5)]).true_peak_db, None);
    }
}

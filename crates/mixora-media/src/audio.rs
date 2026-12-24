use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::thread;

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use gstreamer_app::gst_base::{BaseSink, prelude::BaseSinkExt};

use crate::effects::Processor;
use crate::loudness::LoudnessMeter;
use crate::{Effects, Level, MediaError};

#[derive(Debug, Default)]
struct Levels {
    inputs: HashMap<u32, Level>,
    master: Option<Level>,
}

#[derive(Debug)]
struct Strip {
    elements: [gst::Element; 4],
    pad: gst::Pad,
    effects: Arc<Mutex<Effects>>,
}

/// Where an input's audio enters the mixer. Hand it to the player that decodes the input.
#[derive(Debug, Clone)]
pub struct AudioFeed {
    src: gst_app::AppSrc,
}

/// Mixes every input's audio into one bus with a fader and a meter per input.
#[derive(Debug)]
pub(crate) struct Mix {
    pipeline: gst::Pipeline,
    mixer: gst::Element,
    fader: gst::Element,
    master: gst::Pad,
    strips: Mutex<HashMap<u32, Strip>>,
    levels: Arc<Mutex<Levels>>,
}

pub(crate) const RATE: i32 = 48_000;
const METER_INTERVAL_NS: u64 = 50_000_000;
// Lets inputs arrive this late and still be mixed.
pub(crate) const MIX_LATENCY_NS: u64 = 50_000_000;
const STOP: &str = "mixora-stop";

pub(crate) fn caps() -> gst::Caps {
    gst::Caps::builder("audio/x-raw")
        .field("format", "F32LE")
        .field("layout", "interleaved")
        .field("rate", RATE)
        .field("channels", 2)
        .build()
}

impl Mix {
    pub fn new() -> Result<Self, MediaError> {
        let mixer = Self::build()?;
        mixer
            .pipeline
            .set_state(gst::State::Playing)
            .map_err(|e| MediaError::Audio(e.to_string()))?;
        Ok(mixer)
    }

    fn build() -> Result<Self, MediaError> {
        let fail = |e: &dyn std::fmt::Display| MediaError::Audio(e.to_string());
        crate::gst_init().map_err(|e| fail(&e))?;
        let make = |factory: &str| {
            gst::ElementFactory::make(factory)
                .build()
                .map_err(|e| fail(&e))
        };
        // A silent live source keeps the mix running while no input plays.
        let silence = gst::ElementFactory::make("audiotestsrc")
            .property_from_str("wave", "silence")
            .property("is-live", true)
            .build()
            .map_err(|e| fail(&e))?;
        let filter = gst::ElementFactory::make("capsfilter")
            .property("caps", caps())
            .build()
            .map_err(|e| fail(&e))?;
        let mixer = gst::ElementFactory::make("audiomixer")
            .property("latency", MIX_LATENCY_NS)
            .build()
            .map_err(|e| fail(&e))?;
        let meter = meter("level-master").map_err(|e| fail(&e))?;
        let master = meter
            .static_pad("src")
            .ok_or_else(|| fail(&"no master pad"))?;
        let output_format = gst::ElementFactory::make("capsfilter")
            .property("caps", caps())
            .build()
            .map_err(|e| fail(&e))?;
        let fader = make("volume")?;
        let queue = make("queue")?;
        // Sound devices play a copy, so a broken one cannot stop the mix.
        let sink = gst::ElementFactory::make("fakesink")
            .property("sync", true)
            .build()
            .map_err(|e| fail(&e))?;
        let pipeline = gst::Pipeline::new();
        let chain = [
            &silence,
            &filter,
            &mixer,
            &output_format,
            &fader,
            &meter,
            &queue,
            &sink,
        ];
        pipeline
            .add_many(chain)
            .and_then(|()| gst::Element::link_many(chain))
            .map_err(|e| fail(&e))?;

        ignore_inactive_once_fed(&filter, &mixer).ok_or_else(|| fail(&"no silence pad"))?;

        let levels = Arc::new(Mutex::new(Levels::default()));
        watch_meters(&pipeline, levels.clone());
        Ok(Self {
            pipeline,
            mixer,
            fader,
            master,
            strips: Mutex::new(HashMap::new()),
            levels,
        })
    }

    /// Adds a strip for `key` at unity gain, replacing any strip it had.
    pub fn add(&self, key: u32) -> Result<AudioFeed, MediaError> {
        self.remove(key);
        let fail = |e: &dyn std::fmt::Display| MediaError::Audio(e.to_string());
        let src = gst_app::AppSrc::builder()
            .caps(&caps())
            .is_live(true)
            .format(gst::Format::Time)
            .do_timestamp(true)
            .build();
        let volume = gst::ElementFactory::make("volume")
            .build()
            .map_err(|e| fail(&e))?;
        let meter = meter(&format!("level-{key}")).map_err(|e| fail(&e))?;
        // Allow the live silence source and timestamped feeds to negotiate a common latency.
        let queue = gst::ElementFactory::make("queue")
            .property_from_str("leaky", "downstream")
            .property("max-size-time", 2 * MIX_LATENCY_NS)
            .property("max-size-buffers", 0u32)
            .build()
            .map_err(|e| fail(&e))?;
        let effects = Arc::new(Mutex::new(Effects::default()));
        apply_effects(&queue, effects.clone()).ok_or_else(|| fail(&"no queue pad"))?;
        let elements = [src.clone().upcast(), queue, volume, meter];
        self.pipeline.add_many(&elements).map_err(|e| fail(&e))?;
        if let Err(error) =
            gst::Element::link_many(&elements).and_then(|()| elements[3].link(&self.mixer))
        {
            let _ = self.pipeline.remove_many(&elements);
            return Err(fail(&error));
        }
        let pad = elements[3]
            .static_pad("src")
            .and_then(|p| p.peer())
            .ok_or_else(|| fail(&"the mixer gave no input pad"))?;
        for element in elements.iter().rev() {
            if let Err(error) = element.sync_state_with_parent() {
                for part in &elements {
                    let _ = part.set_state(gst::State::Null);
                }
                self.mixer.release_request_pad(&pad);
                let _ = self.pipeline.remove_many(&elements);
                return Err(fail(&error));
            }
        }
        lock(&self.strips).insert(
            key,
            Strip {
                elements,
                pad,
                effects,
            },
        );
        Ok(AudioFeed { src })
    }

    pub fn remove(&self, key: u32) {
        let Some(strip) = lock(&self.strips).remove(&key) else {
            return;
        };
        for element in &strip.elements {
            let _ = element.set_state(gst::State::Null);
        }
        let _ = self.pipeline.remove_many(&strip.elements);
        self.mixer.release_request_pad(&strip.pad);
        lock(&self.levels).inputs.remove(&key);
    }

    /// Sets a strip's amplitude factor, 1.0 for unity.
    pub fn set_gain(&self, key: u32, gain: f32) {
        if let Some(strip) = lock(&self.strips).get(&key) {
            strip.elements[2].set_property("volume", f64::from(gain).clamp(0.0, 10.0));
        }
    }

    pub fn set_effects(&self, key: u32, effects: Effects) {
        if let Some(strip) = lock(&self.strips).get(&key) {
            *lock(&strip.effects) = effects;
        }
    }

    /// Plays a strip's audio this much later.
    pub fn set_delay(&self, key: u32, delay_ms: u32) {
        let delay = u64::from(delay_ms) * 1_000_000;
        if let Some(strip) = lock(&self.strips).get(&key)
            && strip.pad.offset() != i64::try_from(delay).unwrap_or(i64::MAX)
        {
            // The mixer holds delayed audio back, so the queue must have room for it.
            strip.elements[1].set_property("max-size-time", 2 * MIX_LATENCY_NS + delay);
            strip
                .pad
                .set_offset(i64::try_from(delay).unwrap_or(i64::MAX));
        }
    }

    /// The strip's level after its fader; silent until it has played.
    pub fn level(&self, key: u32) -> Level {
        lock(&self.levels)
            .inputs
            .get(&key)
            .copied()
            .unwrap_or(Level::SILENT)
    }

    /// Sets the amplitude factor of the whole mix.
    pub fn set_master_gain(&self, gain: f32) {
        self.fader
            .set_property("volume", f64::from(gain).clamp(0.0, 10.0));
    }

    /// Whether a strip is part of this mix. Its meter and its copies carry on without it.
    pub fn set_heard(&self, key: u32, heard: bool) {
        if let Some(strip) = lock(&self.strips).get(&key)
            && strip.pad.property::<bool>("mute") == heard
        {
            strip.pad.set_property("mute", !heard);
        }
    }

    /// Where a strip's sound comes in, before its effects and fader.
    pub fn strip_input(&self, key: u32) -> Option<gst::Pad> {
        lock(&self.strips).get(&key)?.elements[1].static_pad("sink")
    }

    /// Where a strip's sound leaves its fader.
    pub fn strip_output(&self, key: u32) -> Option<gst::Pad> {
        lock(&self.strips).get(&key)?.elements[3].static_pad("src")
    }

    /// Copies the mix into `feed` until the returned tap is dropped.
    pub fn tap(&self, feed: AudioFeed) -> Result<Tap, MediaError> {
        self.copy(self.master.clone(), feed)
    }

    /// Copies what passes `pad`, a pad of this mix, into `feed`.
    pub fn copy(&self, pad: gst::Pad, feed: AudioFeed) -> Result<Tap, MediaError> {
        // Observe the fixed path instead of adding sinks during preroll.
        // A copy must never renegotiate the mix.
        let mixer = self.pipeline.downgrade();
        let origin = OnceLock::new();
        let probe = pad
            .add_probe(gst::PadProbeType::BUFFER, move |_, info| {
                if let Some(buffer) = info.buffer() {
                    if let Some(pts) = buffer.pts()
                        && let Some(mixer) = mixer.upgrade()
                        && let Some(input_now) = mixer.current_running_time()
                        && let Some(output_now) = feed.src.current_running_time()
                    {
                        // Keep sample spacing intact even when a thread wakes late.
                        // The output may have started after this sample was mixed.
                        let &(input, output) = origin.get_or_init(|| (input_now, output_now));
                        if let Some(stamp) = rebase(pts, input, output) {
                            feed.forward(buffer.to_owned(), Some(stamp));
                        }
                    } else {
                        feed.forward(buffer.to_owned(), None);
                    }
                }
                gst::PadProbeReturn::Ok
            })
            .ok_or_else(|| MediaError::Audio("could not copy the sound".into()))?;
        Ok(Tap {
            pad,
            probe: Some(probe),
        })
    }

    /// Measures the loudness after the master fader.
    pub fn loudness(&self) -> Result<LoudnessMeter, MediaError> {
        LoudnessMeter::on(&self.master)
    }

    /// The level after the master fader.
    pub fn master_level(&self) -> Level {
        lock(&self.levels).master.unwrap_or(Level::SILENT)
    }
}

impl Drop for Mix {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
        if let Some(bus) = self.pipeline.bus() {
            let _ = bus.post(gst::message::Application::new(gst::Structure::new_empty(
                STOP,
            )));
        }
    }
}

/// A copy of some sound flowing into an [`AudioFeed`]; dropping it stops the copy.
#[derive(Debug)]
pub(crate) struct Tap {
    pad: gst::Pad,
    probe: Option<gst::PadProbeId>,
}

impl Tap {
    pub fn is_from(&self, pad: &gst::Pad) -> bool {
        self.pad == *pad
    }
}

impl Drop for Tap {
    fn drop(&mut self) {
        if let Some(id) = self.probe.take() {
            self.pad.remove_probe(id);
        }
    }
}

/// A mixer that ignores inactive pads ends for good if its first deadline finds no active one.
fn ignore_inactive_once_fed(silence: &gst::Element, mixer: &gst::Element) -> Option<()> {
    let mixer = mixer.downgrade();
    let fed = AtomicBool::new(false);
    silence
        .static_pad("src")?
        .add_probe(gst::PadProbeType::BUFFER, move |_, _| {
            // The second buffer shows that the first one reached the mixer.
            if !fed.swap(true, Ordering::Relaxed) {
                return gst::PadProbeReturn::Ok;
            }
            if let Some(mixer) = mixer.upgrade() {
                mixer.set_property("ignore-inactive-pads", true);
            }
            gst::PadProbeReturn::Remove
        })
        .map(drop)
}

fn rebase(
    pts: gst::ClockTime,
    input: gst::ClockTime,
    output: gst::ClockTime,
) -> Option<gst::ClockTime> {
    if input >= output {
        pts.checked_sub(input - output)
    } else {
        pts.checked_add(output - input)
    }
}

// A seek or loop changes the mapping from file PTS to playback time.
// Translate through the current segment before crossing pipeline clocks.
// Live players are heard `latency` after their timestamps.
fn playback_stamp(
    sample: &gst::Sample,
    latency: gst::ClockTime,
    player_now: gst::ClockTime,
    mixer_now: gst::ClockTime,
) -> Option<gst::ClockTime> {
    let segment = sample.segment()?.downcast_ref::<gst::ClockTime>()?;
    let running = segment.to_running_time(sample.buffer()?.pts()?)?;
    rebase(running + latency, player_now, mixer_now)
}

fn latency(sink: &gst_app::AppSink) -> gst::ClockTime {
    sink.dynamic_cast_ref::<BaseSink>()
        .map_or(gst::ClockTime::ZERO, BaseSinkExt::latency)
}

impl AudioFeed {
    fn forward(&self, mut buffer: gst::Buffer, stamp: Option<gst::ClockTime>) {
        let writable = buffer.make_mut();
        writable.set_pts(stamp);
        writable.set_dts(stamp);
        let _ = self.src.push_buffer(buffer);
    }

    /// A feed whose audio leaves through `src`, which takes the mixer's format.
    pub(crate) fn new(src: gst_app::AppSrc) -> Self {
        Self { src }
    }

    /// An appsink that forwards decoded audio into this feed, paced by its own pipeline.
    pub(crate) fn sink(self) -> gst_app::AppSink {
        self.input_sink(false)
    }

    pub(crate) fn playback_sink(self) -> gst_app::AppSink {
        self.input_sink(true)
    }

    fn input_sink(self, playback: bool) -> gst_app::AppSink {
        let sink = gst_app::AppSink::builder().caps(&caps()).sync(true).build();
        sink.set_callbacks(
            gst_app::AppSinkCallbacks::builder()
                .new_sample(move |s| {
                    let sample = s.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    if let Some(buffer) = sample.buffer_owned() {
                        let stamp = if playback {
                            s.current_running_time()
                                .zip(self.src.current_running_time())
                                .and_then(|(player, mixer)| {
                                    playback_stamp(&sample, latency(s), player, mixer)
                                })
                        } else {
                            None
                        };
                        self.forward(buffer, stamp);
                    }
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );
        sink
    }
}

fn meter(name: &str) -> Result<gst::Element, gst::glib::BoolError> {
    gst::ElementFactory::make("level")
        .name(name)
        .property("interval", METER_INTERVAL_NS)
        .property("post-messages", true)
        .build()
}

/// Processes the sound leaving `element`. The settings are only locked to copy them.
fn apply_effects(element: &gst::Element, settings: Arc<Mutex<Effects>>) -> Option<()> {
    let processor = Mutex::new(Processor::new(Effects::default()));
    element
        .static_pad("src")?
        .add_probe(gst::PadProbeType::BUFFER, move |_, info| {
            let settings = *lock(&settings);
            let mut processor = lock(&processor);
            processor.set(settings);
            if settings != Effects::default()
                && let Some(buffer) = info.buffer_mut()
                && let Ok(mut map) = buffer.make_mut().map_writable()
            {
                let mut samples: Vec<[f32; 2]> = map
                    .as_chunks::<8>()
                    .0
                    .iter()
                    .map(|&[a, b, c, d, e, f, g, h]| {
                        [
                            f32::from_le_bytes([a, b, c, d]),
                            f32::from_le_bytes([e, f, g, h]),
                        ]
                    })
                    .collect();
                processor.process(&mut samples);
                for (bytes, frame) in map
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(samples.iter().flatten())
                {
                    *bytes = frame.to_le_bytes();
                }
            }
            gst::PadProbeReturn::Ok
        })?;
    Some(())
}

fn watch_meters(pipeline: &gst::Pipeline, levels: Arc<Mutex<Levels>>) {
    let Some(bus) = pipeline.bus() else { return };
    thread::Builder::new()
        .name("mixora-audio-bus".into())
        .spawn(move || {
            for message in bus.iter_timed(gst::ClockTime::NONE) {
                match message.view() {
                    gst::MessageView::Element(e) => {
                        let (Some(s), Some(src)) = (e.structure(), message.src()) else {
                            continue;
                        };
                        let Some(level) = parse_level(s) else {
                            continue;
                        };
                        let name = src.name();
                        let mut levels = lock(&levels);
                        if name == "level-master" {
                            levels.master = Some(level);
                        } else if let Some(key) =
                            name.strip_prefix("level-").and_then(|k| k.parse().ok())
                        {
                            levels.inputs.insert(key, level);
                        }
                    }
                    gst::MessageView::Application(a)
                        if a.structure().is_some_and(|s| s.name() == STOP) =>
                    {
                        return;
                    }
                    _ => {}
                }
            }
        })
        .expect("spawning the audio bus thread");
}

fn parse_level(s: &gst::StructureRef) -> Option<Level> {
    if s.name() != "level" {
        return None;
    }
    let loudest = |field: &str| {
        let values = s.get::<gst::glib::ValueArray>(field).ok()?;
        #[allow(clippy::cast_possible_truncation)]
        values
            .iter()
            .filter_map(|v| v.get::<f64>().ok())
            .map(|db| (db as f32).max(Level::FLOOR_DB))
            .reduce(f32::max)
    };
    Some(Level {
        peak_db: loudest("peak")?,
        rms_db: loudest("rms")?,
    })
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod timing_tests {
    use super::*;

    #[test]
    fn seeked_file_audio_keeps_its_schedule_on_late_callbacks() {
        crate::gst_init().unwrap();
        let ms = gst::ClockTime::from_mseconds;
        let mut segment = gst::FormattedSegment::<gst::ClockTime>::new();
        segment.set_start(ms(5000));
        segment.set_base(ms(100));
        let mut buffer = gst::Buffer::new();
        buffer.get_mut().unwrap().set_pts(ms(5020));
        let sample = gst::Sample::builder()
            .segment(&segment)
            .buffer(&buffer)
            .build();
        assert_eq!(
            playback_stamp(&sample, ms(0), ms(120), ms(1120)),
            Some(ms(1120))
        );
        assert_eq!(
            playback_stamp(&sample, ms(0), ms(150), ms(1150)),
            Some(ms(1120))
        );
        assert_eq!(
            playback_stamp(&sample, ms(200), ms(320), ms(1320)),
            Some(ms(1320))
        );
    }

    #[test]
    fn mixer_timestamps_preserve_spacing_and_exclude_pre_record_audio() {
        let ms = gst::ClockTime::from_mseconds;
        assert_eq!(rebase(ms(949), ms(1000), ms(50)), None);
        assert_eq!(rebase(ms(950), ms(1000), ms(50)), Some(ms(0)));
        assert_eq!(rebase(ms(960), ms(1000), ms(50)), Some(ms(10)));
        assert_eq!(rebase(ms(960), ms(1000), ms(1020)), Some(ms(980)));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;
    use std::time::Duration;

    use super::*;

    #[test]
    fn the_mix_survives_a_slow_start() {
        let mixer = Mix::build().unwrap();
        let heard = Arc::new(AtomicUsize::new(0));
        let count = heard.clone();
        mixer
            .master
            .add_probe(gst::PadProbeType::BUFFER, move |_, _| {
                count.fetch_add(1, Ordering::Relaxed);
                gst::PadProbeReturn::Ok
            });
        // The first deadline of the mix passes before any sound arrives.
        let late = mixer.mixer.sink_pads()[0].peer().unwrap();
        late.add_probe(gst::PadProbeType::BUFFER, |_, _| {
            thread::sleep(Duration::from_millis(300));
            gst::PadProbeReturn::Remove
        });
        mixer.pipeline.set_state(gst::State::Playing).unwrap();
        thread::sleep(Duration::from_secs(1));
        let heard = heard.load(Ordering::Relaxed);
        assert!(heard > 50, "{heard} buffers");
    }
}

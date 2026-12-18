use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;

use crate::{Level, MediaError};

#[derive(Debug, Default)]
struct Levels {
    inputs: HashMap<u32, Level>,
    master: Option<Level>,
}

#[derive(Debug)]
struct Strip {
    elements: [gst::Element; 4],
    pad: gst::Pad,
}

/// Where an input's audio enters the mixer. Hand it to the player that decodes the input.
#[derive(Debug, Clone)]
pub struct AudioFeed {
    src: gst_app::AppSrc,
}

/// Mixes every input's audio into one program mix with a fader and a meter per input.
#[derive(Debug)]
pub struct AudioMixer {
    pipeline: gst::Pipeline,
    mixer: gst::Element,
    tee: gst::Element,
    strips: Mutex<HashMap<u32, Strip>>,
    levels: Arc<Mutex<Levels>>,
}

const RATE: i32 = 48_000;
const METER_INTERVAL_NS: u64 = 50_000_000;
// Lets inputs arrive this late and still be mixed.
const MIX_LATENCY_NS: u64 = 50_000_000;
const STOP: &str = "mixora-stop";

pub(crate) fn caps() -> gst::Caps {
    gst::Caps::builder("audio/x-raw")
        .field("format", "F32LE")
        .field("layout", "interleaved")
        .field("rate", RATE)
        .field("channels", 2)
        .build()
}

impl AudioMixer {
    /// Starts the mixer; `play` sends the mix to the system's default output, otherwise it is discarded.
    pub fn new(play: bool) -> Result<Self, MediaError> {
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
            .property("ignore-inactive-pads", true)
            .build()
            .map_err(|e| fail(&e))?;
        let meter = meter("level-master").map_err(|e| fail(&e))?;
        let tee = make("tee")?;
        let queue = make("queue")?;
        let sink = if play {
            make("autoaudiosink")?
        } else {
            gst::ElementFactory::make("fakesink")
                .property("sync", true)
                .build()
                .map_err(|e| fail(&e))?
        };
        let pipeline = gst::Pipeline::new();
        let chain = [&silence, &filter, &mixer, &meter, &tee, &queue, &sink];
        pipeline
            .add_many(chain)
            .and_then(|()| gst::Element::link_many(chain))
            .map_err(|e| fail(&e))?;

        let levels = Arc::new(Mutex::new(Levels::default()));
        watch_meters(&pipeline, levels.clone());
        pipeline
            .set_state(gst::State::Playing)
            .map_err(|e| fail(&e))?;
        Ok(Self {
            pipeline,
            mixer,
            tee,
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
            .build()
            .map_err(|e| fail(&e))?;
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
        lock(&self.strips).insert(key, Strip { elements, pad });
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

    /// The strip's level after its fader; silent until it has played.
    pub fn level(&self, key: u32) -> Level {
        lock(&self.levels)
            .inputs
            .get(&key)
            .copied()
            .unwrap_or(Level::SILENT)
    }

    /// Copies the program mix into `feed` until the returned tap is dropped.
    pub fn tap(&self, feed: AudioFeed) -> Result<Tap, MediaError> {
        let fail = |e: &dyn std::fmt::Display| MediaError::Audio(e.to_string());
        let queue = gst::ElementFactory::make("queue")
            .property_from_str("leaky", "downstream")
            .build()
            .map_err(|e| fail(&e))?;
        let sink = feed.sink();
        // This branch joins a live mixer. Waiting for preroll here can pause
        // the master while the new branch waits for its own first sample.
        sink.set_property("async", false);
        let elements = [queue, sink.upcast()];
        self.pipeline.add_many(&elements).map_err(|e| fail(&e))?;
        let mut tap = Tap {
            pipeline: self.pipeline.clone(),
            tee: self.tee.clone(),
            elements,
            pad: None,
        };
        gst::Element::link_many(&tap.elements).map_err(|e| fail(&e))?;
        // Activate downstream first. A live tee may immediately push data
        // into a newly linked queue and propagate a flushing flow error.
        for element in tap.elements.iter().rev() {
            element.sync_state_with_parent().map_err(|e| fail(&e))?;
        }
        self.tee.link(&tap.elements[0]).map_err(|e| fail(&e))?;
        tap.pad = tap.elements[0].static_pad("sink").and_then(|p| p.peer());
        Ok(tap)
    }

    /// The program mix's level.
    pub fn master_level(&self) -> Level {
        lock(&self.levels).master.unwrap_or(Level::SILENT)
    }
}

impl Drop for AudioMixer {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
        if let Some(bus) = self.pipeline.bus() {
            let _ = bus.post(gst::message::Application::new(gst::Structure::new_empty(
                STOP,
            )));
        }
    }
}

/// A copy of the program mix flowing into an [`AudioFeed`]; dropping it stops the copy.
#[derive(Debug)]
pub struct Tap {
    pipeline: gst::Pipeline,
    tee: gst::Element,
    elements: [gst::Element; 2],
    pad: Option<gst::Pad>,
}

impl Drop for Tap {
    fn drop(&mut self) {
        if let Some(pad) = &self.pad {
            let _ = pad.unlink(&self.elements[0].static_pad("sink").expect("queue sink pad"));
            self.tee.release_request_pad(pad);
        }
        for element in &self.elements {
            let _ = element.set_state(gst::State::Null);
        }
        let _ = self.pipeline.remove_many(&self.elements);
    }
}

impl AudioFeed {
    /// A feed whose audio leaves through `src`, which takes the mixer's format.
    pub(crate) fn new(src: gst_app::AppSrc) -> Self {
        Self { src }
    }

    /// An appsink that forwards decoded audio into this feed, paced by its own pipeline.
    pub(crate) fn sink(self) -> gst_app::AppSink {
        let sink = gst_app::AppSink::builder().caps(&caps()).sync(true).build();
        sink.set_callbacks(
            gst_app::AppSinkCallbacks::builder()
                .new_sample(move |s| {
                    let sample = s.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    if let Some(mut buffer) = sample.buffer_owned() {
                        // The mixer stamps arrival time; the source's own timeline does not apply.
                        let buffer_mut = buffer.make_mut();
                        buffer_mut.set_pts(None);
                        buffer_mut.set_dts(None);
                        let _ = self.src.push_buffer(buffer);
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

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

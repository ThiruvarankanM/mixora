use std::sync::{Arc, Mutex};
use std::time::Duration;

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;
use mixora_omt::{Event, Picture, Receiver, Sound};

use crate::audio::{AudioFeed, lock};
use crate::guest::Timeline;

pub(crate) const PREFIX: &str = "omt://";
/// Pictures and sound wait this long, so ones the network delayed still arrive in time.
const LATENCY: gst::ClockTime = gst::ClockTime::from_mseconds(60);

/// The full names of the OMT sources on the network. The first call only starts the search.
pub fn omt_sources() -> Result<Vec<String>, String> {
    mixora_omt::sources()
}

fn source(waiting: u64) -> gst_app::AppSrc {
    let source = gst_app::AppSrc::builder()
        .is_live(true)
        .format(gst::Format::Time)
        .build();
    // A computer too slow for a source skips pictures instead of filling its memory.
    source.set_property_from_str("leaky-type", "downstream");
    source.set_property("max-buffers", waiting);
    source
}

fn link(
    pipeline: &gst::Pipeline,
    source: &gst_app::AppSrc,
    convert: &[&str],
    sink: &gst_app::AppSink,
) -> Result<(), String> {
    // The other half of the pipeline must not wait for this one.
    sink.set_property("async", false);
    let mut chain = vec![source.clone().upcast::<gst::Element>()];
    for factory in convert {
        chain.push(crate::encode::make(factory).map_err(|e| e.to_string())?);
    }
    chain.push(sink.clone().upcast());
    pipeline
        .add_many(&chain)
        .and_then(|()| gst::Element::link_many(&chain))
        .map_err(|e| e.to_string())
}

/// Where received media goes.
#[derive(Debug)]
pub(crate) struct Stage {
    pub pipeline: gst::Pipeline,
    video: gst_app::AppSrc,
    audio: Option<gst_app::AppSrc>,
    /// One for both, so pictures and sound stay together.
    timeline: Mutex<Timeline>,
    size: Mutex<(usize, usize)>,
    format: Mutex<(u32, usize)>,
}

impl Stage {
    pub fn new(pictures: &gst_app::AppSink, audio: Option<AudioFeed>) -> Result<Self, String> {
        let pipeline = gst::Pipeline::new();
        pipeline.set_latency(LATENCY);
        let video = source(8);
        link(&pipeline, &video, &[], pictures)?;
        let audio = audio.map(|feed| {
            let source = source(100);
            let convert = ["audioconvert", "audioresample"];
            link(&pipeline, &source, &convert, &feed.playback_sink()).map(|()| source)
        });
        Ok(Self {
            audio: audio.transpose()?,
            pipeline,
            video,
            timeline: Mutex::default(),
            size: Mutex::default(),
            format: Mutex::default(),
        })
    }

    fn stamp(&self, at: Duration) -> Option<gst::ClockTime> {
        let now = self.pipeline.current_running_time()?;
        let stamp = lock(&self.timeline).stamp(at, now.into());
        gst::ClockTime::try_from(stamp).ok()
    }

    fn show(&self, at: Duration, picture: Picture) -> Option<()> {
        let size = (picture.width, picture.height);
        let mut last = lock(&self.size);
        if *last != size {
            let (width, height) = (size.0.try_into().ok()?, size.1.try_into().ok()?);
            let format = gst_video::VideoFormat::Rgba;
            let info = gst_video::VideoInfo::builder(format, width, height).build();
            self.video.set_caps(Some(&info.ok()?.to_caps().ok()?));
            *last = size;
        }
        drop(last);
        let mut buffer = gst::Buffer::from_mut_slice(picture.rgba);
        buffer.get_mut()?.set_pts(self.stamp(at)?);
        self.video.push_buffer(buffer).ok().map(drop)
    }

    fn play(&self, at: Duration, sound: &Sound) -> Option<()> {
        let audio = self.audio.as_ref()?;
        let mut last = lock(&self.format);
        if *last != (sound.rate, sound.channels) {
            audio.set_caps(Some(&sound_caps(sound)?));
            *last = (sound.rate, sound.channels);
        }
        drop(last);
        let bytes: Vec<u8> = sound.samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        let mut buffer = gst::Buffer::from_mut_slice(bytes);
        buffer.get_mut()?.set_pts(self.stamp(at)?);
        audio.push_buffer(buffer).ok().map(drop)
    }
}

fn sound_caps(sound: &Sound) -> Option<gst::Caps> {
    let caps = gst::Caps::builder("audio/x-raw")
        .field("format", "F32LE")
        .field("layout", "interleaved")
        .field("rate", i32::try_from(sound.rate).ok()?)
        .field("channels", i32::try_from(sound.channels).ok()?);
    // What more than two channels are for is not known; the first two are left and right.
    let caps = match sound.channels {
        0..=2 => caps,
        channels => caps.field("channel-mask", gst::Bitmask::new((1 << channels) - 1)),
    };
    Some(caps.build())
}

/// Receives the source at `url` into `stage`. Blocks until it is connected.
pub(crate) fn receive(
    url: &str,
    stage: Stage,
    on_media: impl Fn() + Send + Sync + 'static,
    on_lost: impl Fn(String) + Send + Sync + 'static,
) -> Result<Receiver, String> {
    let places = mixora_omt::locate(url)?;
    let sound = stage.audio.is_some();
    let stage = Arc::new(stage);
    let on_event = move |event| {
        match event {
            Event::Picture(at, picture) => drop(stage.show(at, picture)),
            Event::Sound(at, sound) => drop(stage.play(at, &sound)),
            Event::Lost(why) => return on_lost(why),
        }
        on_media();
    };
    Receiver::connect(&places, sound, on_event).map_err(|e| e.to_string())
}

use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;
use mixora_omt::{Event, Outgoing, Picture, Reach, Receiver, Sender, Sound};

use crate::audio::{AudioFeed, RATE, caps, lock};
use crate::buses::{AudioMixer, MixTap};
use crate::encode::make;
use crate::guest::Timeline;
use crate::returns::{Running, moment};
use crate::{MediaError, OmtStats, VideoSpec};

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
        chain.push(make(factory).map_err(|e| e.to_string())?);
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

/// Offers pictures and sound to OMT programs until dropped.
#[derive(Debug)]
pub struct OmtOutput {
    sender: Arc<Sender>,
    opened: Instant,
    _sound: Option<(MixTap, Running)>,
}

impl OmtOutput {
    /// Without `announced`, only programs on this computer can connect, and only by its port.
    pub fn open(
        name: &str,
        sound: Option<(&AudioMixer, crate::Sound)>,
        announced: bool,
    ) -> Result<Self, MediaError> {
        let reach = if announced {
            Reach::Network
        } else {
            Reach::ThisComputer
        };
        let sender = Sender::open(name, reach).map_err(|e| MediaError::Omt(e.to_string()))?;
        let (sender, opened) = (Arc::new(sender), Instant::now());
        let sound = sound.map(|(mixer, sound)| {
            let sink = speaker(sender.clone(), opened);
            let chain = [
                make("audioconvert")?,
                make("audioresample")?,
                make("audiorate")?,
            ];
            let running = Running::start(&caps(), &chain, sink, 50).map_err(MediaError::Omt)?;
            let tap = mixer.tap(sound, AudioFeed::new(running.source.clone()))?;
            Ok::<_, MediaError>((tap, running))
        });
        Ok(Self {
            sender,
            opened,
            _sound: sound.transpose()?,
        })
    }

    /// Whether anyone takes pictures right now.
    pub fn is_watched(&self) -> bool {
        self.sender.is_watched()
    }

    /// Never blocks: a picture there was no time to send is replaced.
    pub fn show(
        &self,
        rgba: impl AsRef<[u8]> + Send + 'static,
        spec: VideoSpec,
        captured: Instant,
    ) {
        self.sender.show(Outgoing {
            width: spec.width as usize,
            height: spec.height as usize,
            rate: (spec.fps_num, spec.fps_den),
            at: captured.saturating_duration_since(self.opened),
            rgba: Box::new(rgba),
        });
    }

    pub fn stats(&self) -> OmtStats {
        let (traffic, tally) = (self.sender.traffic(), self.sender.tally());
        OmtStats {
            port: self.sender.port(),
            viewers: traffic.viewers,
            missed: traffic.missed,
            preview: tally.preview,
            program: tally.program,
        }
    }
}

fn speaker(sender: Arc<Sender>, opened: Instant) -> gst_app::AppSink {
    let sink = gst_app::AppSink::builder()
        .caps(&caps())
        .sync(false)
        .build();
    let start = OnceLock::new();
    let play = move |sink: &gst_app::AppSink, sample: &gst::Sample| {
        let at = moment(sink, sample, &start)?.saturating_duration_since(opened);
        let data = sample.buffer()?.map_readable().ok()?;
        let samples = data.as_chunks().0.iter().map(|s| f32::from_le_bytes(*s));
        let rate = RATE.try_into().ok()?;
        sender.play(at, rate, 2, &samples.collect::<Vec<_>>());
        Some(())
    };
    sink.set_callbacks(
        gst_app::AppSinkCallbacks::builder()
            .new_sample(move |sink| {
                let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                play(sink, &sample);
                Ok(gst::FlowSuccess::Ok)
            })
            .build(),
    );
    sink
}

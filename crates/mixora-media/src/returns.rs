use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::thread;
use std::time::{Duration, Instant};

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;

use crate::audio::{AudioFeed, Mix, Tap, caps, lock};
use crate::encode::make;
use crate::{MediaError, VideoSpec};

const VIDEO_BPS: i32 = 1_200_000;
const AUDIO_BPS: i32 = 96_000;
const KEYFRAME_PAUSE: Duration = Duration::from_millis(500);
/// The picture encoder closes once nobody has watched for this long.
const IDLE: Duration = Duration::from_secs(2);
/// About a second of sound and pictures.
const WAITING: usize = 100;

/// Encoded media on its way to guests.
#[derive(Debug, Clone)]
pub(crate) struct Packet {
    pub data: Arc<[u8]>,
    pub video: bool,
    pub complete: bool,
    /// When this was on Program, and the same on the clock all packets share.
    pub at: Instant,
    pub time: Duration,
}

/// What waits to be sent to one guest.
#[derive(Debug, Default)]
pub(crate) struct Inbox(Mutex<VecDeque<Packet>>);

impl Inbox {
    fn push(&self, packet: Packet) -> bool {
        let mut waiting = lock(&self.0);
        let full = waiting.len() >= WAITING;
        if full {
            waiting.clear();
        }
        waiting.push_back(packet);
        !full
    }

    pub fn pop(&self) -> Option<Packet> {
        lock(&self.0).pop_front()
    }
}

#[derive(Debug, Default)]
pub(crate) struct Listeners(Mutex<Vec<Weak<Inbox>>>);

impl Listeners {
    pub fn add(&self, inbox: &Arc<Inbox>) {
        lock(&self.0).push(Arc::downgrade(inbox));
    }

    pub fn is_empty(&self) -> bool {
        let mut inboxes = lock(&self.0);
        inboxes.retain(|inbox| inbox.strong_count() > 0);
        inboxes.is_empty()
    }

    /// Returns whether everyone had room for it.
    fn send(&self, packet: &Packet) -> bool {
        let inboxes = lock(&self.0);
        let mut all = true;
        for inbox in inboxes.iter().filter_map(Weak::upgrade) {
            all &= inbox.push(packet.clone());
        }
        all
    }
}

/// A guest who wants to hear the show.
#[derive(Debug, Clone)]
pub struct Listener(pub(crate) Arc<Listeners>);

impl PartialEq for Listener {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// The picture guests see, compressed once for all of them.
#[derive(Debug, Default)]
pub(crate) struct ReturnVideo {
    pub listeners: Arc<Listeners>,
    /// Someone needs a complete picture to start from.
    pub wanted: Arc<AtomicBool>,
    pictures: Mutex<Option<SyncSender<Picture>>>,
}

struct Picture {
    pixels: gst::Buffer,
    spec: VideoSpec,
    captured: Instant,
}

impl ReturnVideo {
    /// Never blocks: a picture the encoder has no time for is skipped.
    pub fn show(
        &self,
        rgba: impl AsRef<[u8]> + Send + 'static,
        spec: VideoSpec,
        captured: Instant,
    ) {
        let picture = Picture {
            pixels: gst::Buffer::from_slice(rgba),
            spec,
            captured,
        };
        let mut pictures = lock(&self.pictures);
        let sender = pictures.get_or_insert_with(|| {
            let (sender, receiver) = mpsc::sync_channel(1);
            let (listeners, wanted) = (self.listeners.clone(), self.wanted.clone());
            let spawned = thread::Builder::new()
                .name("mixora-return".into())
                .spawn(move || compress(&receiver, &listeners, &wanted));
            if let Err(e) = spawned {
                eprintln!("guests cannot see the show: {e}");
            }
            sender
        });
        if let Err(TrySendError::Disconnected(_)) = sender.try_send(picture) {
            *pictures = None;
        }
    }
}

fn compress(pictures: &Receiver<Picture>, listeners: &Arc<Listeners>, wanted: &Arc<AtomicBool>) {
    let mut encoder: Option<(VideoSpec, Result<Running, MediaError>)> = None;
    let mut last_complete = Instant::now();
    while let Ok(mut picture) = pictures.recv_timeout(IDLE) {
        if encoder
            .as_ref()
            .is_none_or(|(spec, _)| *spec != picture.spec)
        {
            let opened = open_video(picture.spec, listeners, wanted);
            if let Err(e) = &opened {
                eprintln!("guests cannot see the show: {e}");
            }
            encoder = Some((picture.spec, opened));
        }
        let Some((_, Ok(running))) = &encoder else {
            continue;
        };
        if last_complete.elapsed() >= KEYFRAME_PAUSE && wanted.swap(false, Ordering::Relaxed) {
            last_complete = Instant::now();
            let request = gst::Structure::new_empty("GstForceKeyUnit");
            running
                .sink
                .send_event(gst::event::CustomUpstream::new(request));
        }
        if let Some(now) = running.source.current_running_time() {
            let age = gst::ClockTime::try_from(picture.captured.elapsed()).unwrap_or_default();
            let Some(pts) = now.checked_sub(age) else {
                continue;
            };
            picture.pixels.make_mut().set_pts(pts);
            let _ = running.source.push_buffer(picture.pixels);
        }
    }
}

/// A pipeline from `source` to `sink`.
#[derive(Debug)]
pub(crate) struct Running {
    pipeline: gst::Pipeline,
    pub source: gst_app::AppSrc,
    sink: gst_app::AppSink,
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

fn open_video(
    spec: VideoSpec,
    listeners: &Arc<Listeners>,
    wanted: &Arc<AtomicBool>,
) -> Result<Running, MediaError> {
    let fail = |e: &dyn std::fmt::Display| MediaError::Guests(e.to_string());
    let size = |pixels: u32| i32::try_from(pixels).map_err(|e| fail(&e));
    let format = gst::Caps::builder("video/x-raw")
        .field("format", "RGBA")
        .field("width", size(spec.width)?)
        .field("height", size(spec.height)?)
        .field(
            "framerate",
            gst::Fraction::new(size(spec.fps_num)?, size(spec.fps_den)?),
        )
        .build();
    let encoder = make("vp8enc")?;
    encoder.set_property("deadline", 1_i64);
    encoder.set_property("cpu-used", 8);
    encoder.set_property("threads", 2);
    encoder.set_property("target-bitrate", VIDEO_BPS);
    encoder.set_property("keyframe-max-dist", 300);
    encoder.set_property_from_str("end-usage", "cbr");
    let chain = [make("videoconvert")?, encoder];
    let missed = wanted.clone();
    let sink = collector(listeners.clone(), true, move || {
        missed.store(true, Ordering::Relaxed);
    });
    Running::start(&format, &chain, sink, 2).map_err(MediaError::Guests)
}

impl Running {
    /// Skips the oldest buffers when more than `waiting` have not been taken.
    pub fn start(
        format: &gst::Caps,
        chain: &[gst::Element],
        sink: gst_app::AppSink,
        waiting: u64,
    ) -> Result<Self, String> {
        let source = gst_app::AppSrc::builder()
            .caps(format)
            .is_live(true)
            .format(gst::Format::Time)
            .build();
        source.set_property("max-bytes", 0_u64);
        source.set_property("max-buffers", waiting);
        source.set_property_from_str("leaky-type", "downstream");
        let pipeline = gst::Pipeline::new();
        let mut elements = vec![source.clone().upcast()];
        elements.extend_from_slice(chain);
        elements.push(sink.clone().upcast());
        pipeline
            .add_many(&elements)
            .and_then(|()| gst::Element::link_many(&elements))
            .map_err(|e| e.to_string())?;
        let running = Self {
            pipeline,
            source,
            sink,
        };
        let started = running.pipeline.set_state(gst::State::Playing);
        started.map_err(|e| e.to_string())?;
        Ok(running)
    }
}

/// Hands encoded media to `listeners`.
pub(crate) fn collector(
    listeners: Arc<Listeners>,
    video: bool,
    on_missed: impl Fn() + Send + 'static,
) -> gst_app::AppSink {
    let sink = gst_app::AppSink::builder().sync(false).build();
    let start = OnceLock::new();
    sink.set_callbacks(
        gst_app::AppSinkCallbacks::builder()
            .new_sample(move |sink| {
                let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                if let Some(packet) = packet(sink, &sample, &start, video)
                    && !listeners.send(&packet)
                {
                    on_missed();
                }
                Ok(gst::FlowSuccess::Ok)
            })
            .build(),
    );
    sink
}

/// When the start of `sample` went into the pipeline of `sink`.
pub(crate) fn moment(
    sink: &gst_app::AppSink,
    sample: &gst::Sample,
    start: &OnceLock<Instant>,
) -> Option<Instant> {
    let segment = sample.segment()?.downcast_ref::<gst::ClockTime>()?;
    let running = Duration::from(segment.to_running_time(sample.buffer()?.pts()?)?);
    // Read once, so the moments stay evenly spaced.
    let start = if let Some(start) = start.get() {
        *start
    } else {
        let started = Instant::now().checked_sub(sink.current_running_time()?.into())?;
        *start.get_or_init(|| started)
    };
    Some(start + running)
}

fn packet(
    sink: &gst_app::AppSink,
    sample: &gst::Sample,
    start: &OnceLock<Instant>,
    video: bool,
) -> Option<Packet> {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    let buffer = sample.buffer()?;
    let at = moment(sink, sample, start)?;
    let epoch = *EPOCH.get_or_init(|| *start.get().unwrap_or(&at));
    Some(Packet {
        data: buffer.map_readable().ok()?.as_slice().into(),
        video,
        complete: !buffer.flags().contains(gst::BufferFlags::DELTA_UNIT),
        at,
        // The other encoder may have started before the epoch was set.
        time: (at + Duration::from_hours(1)).duration_since(epoch),
    })
}

/// Sends a mix to a guest until dropped.
#[derive(Debug)]
pub(crate) struct Voice {
    _copy: Tap,
    _running: Running,
}

impl Voice {
    pub fn open(mix: &Mix, listener: &Listener) -> Result<Self, MediaError> {
        let encoder = make("opusenc")?;
        encoder.set_property("bitrate", AUDIO_BPS);
        let chain = [
            make("audioconvert")?,
            make("audioresample")?,
            make("audiorate")?,
            encoder,
        ];
        let sink = collector(listener.0.clone(), false, || {});
        let running = Running::start(&caps(), &chain, sink, 50).map_err(MediaError::Guests)?;
        Ok(Self {
            _copy: mix.tap(AudioFeed::new(running.source.clone()))?,
            _running: running,
        })
    }
}

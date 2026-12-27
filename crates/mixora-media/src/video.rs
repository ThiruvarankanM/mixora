use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;
use gstreamer_video::prelude::*;

use crate::audio::AudioFeed;
use crate::desktop::{self, Grabber};
use crate::guest::{self, Door, Guests};
use crate::{DesktopTarget, Frame, MediaError, SoundDevice, SoundPort, omt};

#[derive(Debug, Default)]
struct Shared {
    frame: Option<gst::Sample>,
    // Decoded file frames waiting for their running time.
    ahead: VecDeque<(gst::ClockTime, gst::Sample)>,
    // When running time zero happened, known only while playing.
    origin: Option<Instant>,
    // A segment finished while looping was off.
    ended: bool,
    // Whether the video and audio sinks still have part of the segment to play.
    playing_out: [bool; 2],
    late: u64,
    received: u64,
    replaced: u64,
    arrival: Option<Instant>,
    size: Option<(u32, u32)>,
    capture_activity: Option<Instant>,
    // A live source has delivered something.
    delivered: bool,
    // How long a live source may stay silent before it counts as lost.
    patience: Duration,
    error: Option<String>,
}

impl Shared {
    fn show(&mut self, sample: gst::Sample) {
        self.size = size(&sample).or(self.size);
        if self.frame.replace(sample).is_some() {
            self.replaced += 1;
        }
    }
}

fn size(sample: &gst::Sample) -> Option<(u32, u32)> {
    let caps = sample.caps()?.structure(0)?;
    let length = |name| u32::try_from(caps.get::<i32>(name).ok()?).ok();
    Some((length("width")?, length("height")?))
}

const AHEAD: usize = 4;
const LATE: gst::ClockTime = gst::ClockTime::from_nseconds(33_333_334);

/// Plays a video file on background threads. Every call returns without waiting on decoding.
#[derive(Debug)]
pub struct VideoPlayer {
    playbin: gst::Element,
    file_sink: Option<gst_app::AppSink>,
    shared: Arc<Mutex<Shared>>,
    looping: Arc<AtomicBool>,
    guest: Option<Arc<Door>>,
    receiver: Option<mixora_omt::Receiver>,
    /// Keeps the system sharing what the user chose.
    #[cfg(target_os = "linux")]
    portal: Option<desktop::Portal>,
}

impl VideoPlayer {
    /// Opens `path` paused on its first frame. Its audio goes to `audio`, or nowhere.
    pub fn open(path: &Path, audio: Option<AudioFeed>) -> Result<Self, MediaError> {
        let fail = |message: String| MediaError::Video {
            path: path.to_owned(),
            message,
        };
        let io = |source| MediaError::Io {
            path: path.to_owned(),
            source,
        };
        std::fs::metadata(path).map_err(io)?;
        crate::gst_init().map_err(|e| fail(e.to_string()))?;
        if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("gif"))
        {
            return Self::gif(path).map_err(fail);
        }
        let uri = std::path::absolute(path).map_err(io).and_then(|abs| {
            gst::glib::filename_to_uri(abs, None).map_err(|e| fail(e.to_string()))
        })?;
        Self::play(&uri, audio).map_err(fail)
    }

    /// Opens the numbered images that start with `first`, such as `frame-0001.png`, as a
    /// clip at `fps_num / fps_den` frames per second, paused on its first frame.
    pub fn image_sequence(first: &Path, fps_num: u32, fps_den: u32) -> Result<Self, MediaError> {
        let fail = |message: String| MediaError::Video {
            path: first.to_owned(),
            message,
        };
        let io = |source| MediaError::Io {
            path: first.to_owned(),
            source,
        };
        std::fs::metadata(first).map_err(io)?;
        let (pattern, start) = sequence_pattern(first)
            .ok_or_else(|| fail("the file name does not end in a frame number".into()))?;
        crate::gst_init().map_err(|e| fail(e.to_string()))?;
        let uri = std::path::absolute(pattern).map_err(io).and_then(|abs| {
            gst::glib::filename_to_uri(abs, None).map_err(|e| fail(e.to_string()))
        })?;
        let uri = format!(
            "imagesequence{}?framerate={fps_num}/{fps_den}&start-index={start}",
            uri.trim_start_matches("file")
        );
        Self::play(&uri, None).map_err(fail)
    }

    fn gif(path: &Path) -> Result<Self, String> {
        let source = crate::gif_source::source(path)?;
        let shared = Arc::new(Mutex::new(Shared::default()));
        let sink = appsink(&shared);
        let pipeline = gst::Pipeline::new();
        pipeline
            .add_many([source.upcast_ref::<gst::Element>(), sink.upcast_ref()])
            .and_then(|()| source.link(&sink))
            .map_err(|e| e.to_string())?;
        Self::start(pipeline.upcast(), shared, gst::State::Paused)
    }

    fn play(uri: &str, audio: Option<AudioFeed>) -> Result<Self, String> {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let audio = match audio {
            Some(feed) => feed.playback_sink().upcast(),
            None => gst::ElementFactory::make("fakesink")
                .property("sync", true)
                .build()
                .map_err(|e| e.to_string())?,
        };
        let video = file_sink(&shared)?;
        for (index, sink) in [video.upcast_ref(), &audio].into_iter().enumerate() {
            watch_end(sink, index, &shared)?;
        }
        let playbin = playbin(uri, video.upcast_ref(), &audio)?;
        let mut player = Self::start(playbin, shared, gst::State::Paused)?;
        player.file_sink = Some(video);
        // Loops are only gapless inside a segment seek, which needs a prerolled file.
        let timeout = gst::ClockTime::from_seconds(5);
        if let (Ok(gst::StateChangeSuccess::Success), ..) = player.playbin.state(timeout) {
            player.seek(Duration::ZERO);
            let _ = player.playbin.state(timeout);
        }
        Ok(player)
    }

    /// Plays a network stream: RTSP, RTMP, SRT, OMT or HLS. Its audio goes to `audio`, or nowhere.
    pub fn stream(url: &str, audio: Option<AudioFeed>) -> Result<Self, MediaError> {
        let fail = |message: String| MediaError::Stream { message };
        let starts_with = |scheme: &str| {
            url.get(..scheme.len())
                .is_some_and(|s| s.eq_ignore_ascii_case(scheme))
        };
        if !STREAMS.into_iter().any(starts_with) {
            return Err(fail(format!(
                "the address must start with one of {}",
                STREAMS.join(" ")
            )));
        }
        crate::gst_init().map_err(|e| fail(e.to_string()))?;
        if starts_with(omt::PREFIX) {
            return Self::omt(url, audio).map_err(fail);
        }
        let shared = Arc::new(Mutex::new(Shared::default()));
        let audio: gst::Element = match audio {
            Some(feed) => feed.playback_sink().upcast(),
            None => gst::ElementFactory::make("fakesink")
                .property("sync", true)
                .build()
                .map_err(|e| fail(e.to_string()))?,
        };
        let video = appsink(&shared).upcast::<gst::Element>();
        for sink in [&audio, &video] {
            watch_activity(sink, &shared, NETWORK_PATIENCE).map_err(fail)?;
        }
        let playbin = playbin(url, &video, &audio).map_err(fail)?;
        playbin.connect("source-setup", false, |values| {
            let source = values.get(1)?.get::<gst::Element>().ok()?;
            // The defaults are two seconds for RTSP and endless retries for SRT.
            if source.factory()?.name() == "rtspsrc" {
                source.set_property("latency", 200_u32);
            }
            if source.find_property("auto-reconnect").is_some() {
                source.set_property("auto-reconnect", false);
            }
            None
        });
        Self::start(playbin, shared, gst::State::Playing).map_err(fail)
    }

    fn omt(url: &str, audio: Option<AudioFeed>) -> Result<Self, String> {
        let shared = Arc::new(Mutex::new(Shared {
            patience: NETWORK_PATIENCE,
            ..Shared::default()
        }));
        let stage = omt::Stage::new(&appsink(&shared), audio)?;
        let (arrived, lost) = (shared.clone(), shared.clone());
        let pipeline = stage.pipeline.clone().upcast();
        let mut player = Self::start(pipeline, shared, gst::State::Playing)?;
        player.receiver = Some(omt::receive(
            url,
            stage,
            move || lock(&arrived).delivered = true,
            move |why| lock(&lost).error = Some(why),
        )?);
        Ok(player)
    }

    /// Tells an OMT source where it is shown. Never waits.
    pub fn set_tally(&self, preview: bool, program: bool) {
        if let Some(receiver) = &self.receiver {
            receiver.set_tally(mixora_omt::Tally { preview, program });
        }
    }

    /// Opens a capture device by name, or the default camera when `device` is empty.
    pub fn camera(device: &str) -> Result<Self, MediaError> {
        let fail = |message: String| MediaError::Camera {
            device: device.to_owned(),
            message,
        };
        crate::gst_init().map_err(|e| fail(e.to_string()))?;
        let source = device_element(CAMERAS, device).map_err(fail)?;
        let shared = Arc::new(Mutex::new(Shared::default()));
        let sink = appsink(&shared).upcast();
        let pipeline = gst::Pipeline::new();
        Self::capture(pipeline, &[source], &["videoconvert"], &sink, shared).map_err(fail)
    }

    /// Shows a screen or a window of another program. A desktop at rest sends nothing.
    pub fn desktop(target: &DesktopTarget) -> Result<Self, MediaError> {
        crate::gst_init().map_err(|e| MediaError::Desktop(e.to_string()))?;
        #[cfg(target_os = "linux")]
        if desktop::desktop_asks() {
            return Self::portal(target).map_err(MediaError::Desktop);
        }
        Grabber::open(target)
            .and_then(Self::grab)
            .map_err(MediaError::Desktop)
    }

    #[cfg(target_os = "linux")]
    fn portal(target: &DesktopTarget) -> Result<Self, String> {
        use std::os::fd::AsRawFd;

        let source = gst::ElementFactory::make("pipewiresrc")
            .build()
            .map_err(|_| "install GStreamer's PipeWire plugin, gstreamer1.0-pipewire")?;
        let portal = desktop::Portal::open(target)?;
        source.set_property("fd", portal.remote.as_raw_fd());
        source.set_property("path", portal.node.to_string());
        // A desktop at rest sends nothing, which would look like a lost connection.
        source.set_property("keepalive-time", 1000);
        let shared = Arc::new(Mutex::new(Shared::default()));
        let sink = appsink(&shared).upcast::<gst::Element>();
        // Pictures carry the computer's uptime, not the time since the start.
        sink.set_property("sync", false);
        // The first picture may carry no time, and the source would hold back the next for hours.
        let pipeline = gst::Pipeline::new();
        pipeline.use_clock(None::<&gst::Clock>);
        let mut player = Self::capture(pipeline, &[source], &["videoconvert"], &sink, shared)?;
        player.portal = Some(portal);
        Ok(player)
    }

    fn grab(grabber: Grabber) -> Result<Self, String> {
        let shared = Arc::new(Mutex::new(Shared {
            patience: DEVICE_PATIENCE,
            ..Shared::default()
        }));
        let source = desktop::source();
        let convert = gst::ElementFactory::make("videoconvert")
            .build()
            .map_err(|e| e.to_string())?;
        let chain = [source.clone().upcast(), convert, appsink(&shared).upcast()];
        let pipeline = gst::Pipeline::new();
        pipeline
            .add_many(&chain)
            .and_then(|()| gst::Element::link_many(&chain))
            .map_err(|e| e.to_string())?;
        let (arrived, lost) = (shared.clone(), shared.clone());
        let player = Self::start(pipeline.upcast(), shared, gst::State::Playing)?;
        desktop::feed(
            grabber,
            source,
            move || lock(&arrived).delivered = true,
            move |why| lock(&lost).error = Some(why),
        )?;
        Ok(player)
    }

    /// Shows whoever joins with `key`, and waits for them until then.
    pub fn guest(guests: &Guests, key: &str, audio: Option<AudioFeed>) -> Result<Self, MediaError> {
        let fail = |e: &dyn std::fmt::Display| MediaError::Guests(e.to_string());
        crate::gst_init().map_err(|e| fail(&e))?;
        let shared = Arc::new(Mutex::new(Shared {
            patience: NETWORK_PATIENCE,
            ..Shared::default()
        }));
        let pipeline = gst::Pipeline::new();
        pipeline.set_latency(guest::LATENCY);
        let video = guest_source();
        let sink = appsink(&shared).upcast();
        decode(&pipeline, &video, &["videoconvert"], &sink).map_err(|e| fail(&e))?;
        let audio = audio.map(|feed| {
            let source = guest_source();
            source.set_caps(Some(
                &gst::Caps::builder("audio/x-opus")
                    .field("channel-mapping-family", 0)
                    .field("rate", 48_000)
                    .field("channels", 2)
                    .build(),
            ));
            let sink = feed.playback_sink().upcast();
            let convert = ["audioconvert", "audioresample"];
            decode(&pipeline, &source, &convert, &sink).map(|()| source)
        });
        let audio = audio.transpose().map_err(|e| fail(&e))?;
        let (arrived, lost) = (shared.clone(), shared.clone());
        let door = Arc::new(Door {
            pipeline: pipeline.clone(),
            video,
            audio,
            codec: Mutex::default(),
            on_media: Box::new(move || lock(&arrived).delivered = true),
            on_lost: Box::new(move |why| lock(&lost).error = Some(why.to_owned())),
        });
        let mut player =
            Self::start(pipeline.upcast(), shared, gst::State::Playing).map_err(|e| fail(&e))?;
        guests.open(key, &door);
        player.guest = Some(door);
        Ok(player)
    }

    /// Opens an audio input device.
    pub fn audio_device(device: &SoundDevice, audio: AudioFeed) -> Result<Self, MediaError> {
        let fail = |message: String| MediaError::AudioDevice {
            device: device.name.clone(),
            message,
        };
        crate::gst_init().map_err(|e| fail(e.to_string()))?;
        let sources = if device.channels.is_empty() {
            device_element(MICROPHONES, &device.name).map(|source| vec![source])
        } else {
            crate::channels::source(device)
        };
        let sources = sources.map_err(fail)?;
        let sink = audio.sink().upcast();
        let shared = Arc::new(Mutex::new(Shared::default()));
        // PulseAudio moves the capture to another device when the chosen one is unplugged.
        if let [source] = &sources[..]
            && !device.name.is_empty()
            && source.find_property("current-device").is_some()
        {
            let chosen = source.property::<Option<String>>("device");
            let moved = shared.clone();
            source.connect_notify(Some("current-device"), move |source, _| {
                let current = source.property::<Option<String>>("current-device");
                if current.is_some() && current != chosen {
                    lock(&moved).error = Some("the device was disconnected".into());
                }
            });
        }
        let convert = ["audioconvert", "audioresample"];
        Self::capture(gst::Pipeline::new(), &sources, &convert, &sink, shared).map_err(fail)
    }

    /// Runs the linked `sources`, the `convert` elements and `sink` live in `pipeline`.
    fn capture(
        pipeline: gst::Pipeline,
        sources: &[gst::Element],
        convert: &[&str],
        sink: &gst::Element,
        shared: Arc<Mutex<Shared>>,
    ) -> Result<Self, String> {
        let mut chain = sources.to_vec();
        for factory in convert {
            chain.push(
                gst::ElementFactory::make(factory)
                    .build()
                    .map_err(|e| e.to_string())?,
            );
        }
        chain.push(sink.clone());
        pipeline
            .add_many(&chain)
            .and_then(|()| gst::Element::link_many(&chain))
            .map_err(|e| e.to_string())?;
        watch_activity(sink, &shared, DEVICE_PATIENCE)?;
        Self::start(pipeline.upcast(), shared, gst::State::Playing)
    }

    fn start(
        playbin: gst::Element,
        shared: Arc<Mutex<Shared>>,
        state: gst::State,
    ) -> Result<Self, String> {
        let looping = Arc::new(AtomicBool::new(false));
        watch_bus(
            &playbin,
            shared.clone(),
            Arc::downgrade(&looping),
            state == gst::State::Playing,
        );
        let player = Self {
            playbin,
            file_sink: None,
            shared,
            looping,
            guest: None,
            receiver: None,
            #[cfg(target_os = "linux")]
            portal: None,
        };
        player.playbin.set_state(state).map_err(|e| e.to_string())?;
        Ok(player)
    }

    /// Whether a live source has sent anything yet. Files are ready once open.
    pub fn is_delivering(&self) -> bool {
        let state = lock(&self.shared);
        state.delivered || state.patience.is_zero()
    }

    pub fn stats(&self) -> crate::VideoStats {
        let state = lock(&self.shared);
        crate::VideoStats {
            late: self.file_sink.is_some().then_some(state.late),
            received: state.received,
            replaced: state.replaced,
            age_ms: state.arrival.map(|at| at.elapsed().as_millis()),
            size: state.size,
        }
    }

    /// The newest decoded frame, once. `None` when no new frame arrived since the last call.
    pub fn take_frame(&self) -> Option<Frame> {
        self.with_latest_frame(Instant::now(), |width, height, rgba| Frame {
            width,
            height,
            rgba: rgba.to_vec(),
        })
    }

    /// Makes the newest file frame due by `at` the latest one.
    pub fn advance(&self, at: Instant) {
        if self.file_sink.is_none() {
            return;
        }
        let mut state = lock(&self.shared);
        if state.origin.is_none() {
            state.origin = self.origin();
        }
        let Some(running) = state.origin.and_then(|o| at.checked_duration_since(o)) else {
            return;
        };
        while state
            .ahead
            .front()
            .is_some_and(|(due, _)| Duration::from(*due) <= running)
        {
            if let Some((_, sample)) = state.ahead.pop_front() {
                state.show(sample);
            }
        }
    }

    fn origin(&self) -> Option<Instant> {
        let (Ok(_), gst::State::Playing, gst::State::VoidPending) =
            self.playbin.state(gst::ClockTime::ZERO)
        else {
            return None;
        };
        let before = Instant::now();
        let running = self.playbin.current_running_time()?;
        // Try again on the next frame if this thread was interrupted in between.
        if before.elapsed() > Duration::from_millis(1) {
            return None;
        }
        before.checked_sub(running.into())
    }

    /// Consumes the newest sample due by `at` once and borrows its pixels during upload.
    /// Release the mailbox lock before mapping or waiting on any GPU work.
    pub fn with_latest_frame<T>(
        &self,
        at: Instant,
        upload: impl FnOnce(u32, u32, &[u8]) -> T,
    ) -> Option<T> {
        self.advance(at);
        let sample = lock(&self.shared).frame.take()?;
        with_pixels(&sample, upload)
    }

    /// The playback error, if the file stopped playing because of one.
    pub fn error(&self) -> Option<String> {
        let mut state = lock(&self.shared);
        if state.error.is_none()
            && state
                .capture_activity
                .is_some_and(|last| last.elapsed() >= state.patience)
        {
            state.error = Some(format!(
                "nothing received for {} seconds",
                state.patience.as_secs()
            ));
        }
        state.error.clone()
    }

    /// Whether a file that does not loop has been shown and heard to its end.
    pub fn finished(&self) -> bool {
        let state = lock(&self.shared);
        state.ended && state.ahead.is_empty() && state.playing_out == [false; 2]
    }

    pub fn set_playing(&self, playing: bool) {
        let state = if playing {
            gst::State::Playing
        } else {
            gst::State::Paused
        };
        // Near the end of a file no buffer is left to preroll, so a settled player must not wait for one.
        let settled = matches!(
            self.playbin.state(gst::ClockTime::ZERO),
            (Ok(_), _, gst::State::VoidPending)
        );
        self.wait_for_preroll(!settled);
        let _ = self.playbin.set_state(state);
        self.wait_for_preroll(true);
        lock(&self.shared).origin = None;
    }

    fn wait_for_preroll(&self, wait: bool) {
        if self.file_sink.is_some() {
            for sink in ["video-sink", "audio-sink"] {
                if let Some(sink) = self.playbin.property::<Option<gst::Element>>(sink) {
                    sink.set_property("async", wait);
                }
            }
        }
    }

    pub fn set_looping(&self, looping: bool) {
        let resume = {
            let mut state = lock(&self.shared);
            self.looping.store(looping, Ordering::Release);
            looping && std::mem::take(&mut state.ended)
        };
        if resume {
            restart_segment(&self.playbin);
        }
    }

    pub fn seek(&self, position: Duration) {
        let position =
            gst::ClockTime::from_nseconds(u64::try_from(position.as_nanos()).unwrap_or(u64::MAX));
        let mut flags = gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE;
        if self.file_sink.is_some() {
            flags |= gst::SeekFlags::SEGMENT;
        }
        lock(&self.shared).ended = false;
        let _ = self.playbin.seek_simple(flags, position);
    }
}

impl Drop for VideoPlayer {
    fn drop(&mut self) {
        self.looping.store(false, Ordering::Release);
        self.guest = None;
        self.receiver = None;
        // Preroll delivers pixels before the asynchronous state change is
        // complete. Let pending pad setup finish before tearing it down.
        // The engine releases players on its loader thread.
        if self.file_sink.is_some() {
            let _ = self.playbin.state(gst::ClockTime::from_mseconds(500));
        }
        release_decoders(&self.playbin);
        let _ = self.playbin.set_state(gst::State::Null);
        #[cfg(target_os = "linux")]
        drop(self.portal.take());
    }
}

const STREAMS: [&str; 8] = [
    "rtsp://",
    "rtsps://",
    "rtmp://",
    "rtmps://",
    "srt://",
    omt::PREFIX,
    "http://",
    "https://",
];
const EARLY_END: Duration = Duration::from_millis(100);
const DEVICE_PATIENCE: Duration = Duration::from_secs(5);
const NETWORK_PATIENCE: Duration = Duration::from_secs(10);
const CAMERAS: &str = "Video/Source";
pub(crate) const MICROPHONES: &str = "Audio/Source";
pub(crate) const SPEAKERS: &str = "Audio/Sink";

/// Names of the connected cameras, for `VideoPlayer::camera`.
pub fn cameras() -> Vec<String> {
    let cameras = devices(CAMERAS);
    let names = cameras.iter().map(|d| d.display_name().to_string());
    names.collect()
}

/// The audio input devices, for `VideoPlayer::audio_device`.
pub fn audio_devices() -> Vec<SoundPort> {
    sound_ports(MICROPHONES)
}

/// The devices that play sound, for `AudioMixer::set_device`.
pub fn audio_outputs() -> Vec<SoundPort> {
    sound_ports(SPEAKERS)
}

/// A sink element for the sound device named `name`.
pub(crate) fn audio_sink(name: &str) -> Result<gst::Element, String> {
    device_element(SPEAKERS, name)
}

fn sound_ports(class: &str) -> Vec<SoundPort> {
    let mut ports = Vec::<SoundPort>::new();
    for device in devices(class) {
        let name = device.display_name().to_string();
        // Linux may list a device once for each of its sound systems.
        if ports.iter().all(|p| p.name != name) {
            let channels = channel_count(&device);
            ports.push(SoundPort { name, channels });
        }
    }
    ports
}

/// A device lists the way it really works first.
fn channel_count(device: &gst::Device) -> Option<u8> {
    let caps = device.caps()?;
    let count = caps.iter().find_map(|s| s.get::<i32>("channels").ok())?;
    u8::try_from(count).ok()
}

fn device_element(class: &str, name: &str) -> Result<gst::Element, String> {
    find_device(class, name)?
        .create_element(None)
        .map_err(|e| e.to_string())
}

/// The device named `name`, or the system's default one when `name` is empty.
pub(crate) fn find_device(class: &str, name: &str) -> Result<gst::Device, String> {
    let is_default = |d: &gst::Device| {
        d.properties()
            .is_some_and(|p| p.get("is-default") == Ok(true))
    };
    let mut devices = devices(class);
    let found = if name.is_empty() {
        devices.iter().position(is_default).unwrap_or(0)
    } else {
        let named = |d: &gst::Device| d.display_name() == name;
        devices.iter().position(named).unwrap_or(devices.len())
    };
    if found < devices.len() {
        Ok(devices.swap_remove(found))
    } else {
        Err("no such device".to_owned())
    }
}

fn devices(class: &str) -> Vec<gst::Device> {
    if crate::gst_init().is_err() {
        return Vec::new();
    }
    let monitor = gst::DeviceMonitor::new();
    monitor.add_filter(Some(class), None);
    if monitor.start().is_err() {
        return Vec::new();
    }
    let devices = monitor.devices().into_iter().collect();
    monitor.stop();
    devices
}

/// Notes when `sink` has played the last of a file, which is after the file has been read.
fn watch_end(sink: &gst::Element, index: usize, shared: &Arc<Mutex<Shared>>) -> Result<(), String> {
    let pad = sink.static_pad("sink").ok_or("missing sink pad")?;
    let shared = shared.clone();
    pad.add_probe(gst::PadProbeType::EVENT_DOWNSTREAM, move |_, info| {
        match info.event().map(|e| e.type_()) {
            Some(gst::EventType::Segment) => lock(&shared).playing_out[index] = true,
            Some(gst::EventType::SegmentDone) => lock(&shared).playing_out[index] = false,
            _ => {}
        }
        gst::PadProbeReturn::Ok
    });
    Ok(())
}

/// Notes every buffer reaching `sink`, because some live sources stop without an error.
fn watch_activity(
    sink: &gst::Element,
    shared: &Arc<Mutex<Shared>>,
    patience: Duration,
) -> Result<(), String> {
    let activity = shared.clone();
    sink.static_pad("sink")
        .ok_or("missing sink pad")?
        .add_probe(gst::PadProbeType::BUFFER, move |_, _| {
            let mut state = lock(&activity);
            state.capture_activity = Some(Instant::now());
            state.delivered = true;
            gst::PadProbeReturn::Ok
        });
    let mut state = lock(shared);
    state.capture_activity = Some(Instant::now());
    state.patience = patience;
    Ok(())
}

fn guest_source() -> gst_app::AppSrc {
    let source = gst_app::AppSrc::builder()
        .is_live(true)
        .format(gst::Format::Time)
        .build();
    // A computer too slow for a guest skips pictures instead of filling its memory.
    source.set_property_from_str("leaky-type", "downstream");
    source.set_property("max-buffers", 100_u64);
    source
}

/// Links `source` through whichever decoder fits it, then `convert`, to `sink`.
fn decode(
    pipeline: &gst::Pipeline,
    source: &gst_app::AppSrc,
    convert: &[&str],
    sink: &gst::Element,
) -> Result<(), String> {
    let make = |factory: &str| {
        gst::ElementFactory::make(factory)
            .build()
            .map_err(|e| e.to_string())
    };
    let decoder = make("decodebin")?;
    let mut chain = convert
        .iter()
        .map(|factory| make(factory))
        .collect::<Result<Vec<_>, _>>()?;
    chain.push(sink.clone());
    // The other half of the pipeline must not wait for this one.
    sink.set_property("async", false);
    pipeline
        .add_many([source.upcast_ref(), &decoder])
        .and_then(|()| pipeline.add_many(&chain))
        .and_then(|()| source.link(&decoder))
        .and_then(|()| gst::Element::link_many(&chain))
        .map_err(|e| e.to_string())?;
    let entry = chain[0].static_pad("sink").ok_or("missing sink pad")?;
    decoder.connect_pad_added(move |_, pad| {
        if !entry.is_linked() {
            let _ = pad.link(&entry);
        }
    });
    Ok(())
}

fn rgba_sink(sync: bool) -> gst_app::AppSink {
    gst_app::AppSink::builder()
        .caps(
            &gst_video::VideoCapsBuilder::new()
                .format(gst_video::VideoFormat::Rgba)
                .build(),
        )
        .sync(sync)
        .max_buffers(1)
        .drop(true)
        .build()
}

/// Keeps only the newest frame, converted to RGBA.
fn appsink(shared: &Arc<Mutex<Shared>>) -> gst_app::AppSink {
    let sink = rgba_sink(true);
    // The first buffer arrives twice: as preroll, then as a sample.
    let on_sample = |shared: Arc<Mutex<Shared>>, arrivals: u64| {
        move |sample: gst::Sample| {
            let mut state = lock(&shared);
            state.received += arrivals;
            state.arrival = Some(Instant::now());
            state.show(sample);
        }
    };
    let (preroll, sample) = (on_sample(shared.clone(), 0), on_sample(shared.clone(), 1));
    sink.set_callbacks(
        gst_app::AppSinkCallbacks::builder()
            .new_preroll(move |s| {
                preroll(s.pull_preroll().map_err(|_| gst::FlowError::Eos)?);
                Ok(gst::FlowSuccess::Ok)
            })
            .new_sample(move |s| {
                sample(s.pull_sample().map_err(|_| gst::FlowError::Eos)?);
                Ok(gst::FlowSuccess::Ok)
            })
            .build(),
    );
    sink
}

/// Decodes a few frames ahead and keeps each until the renderer reaches its running time.
fn file_sink(shared: &Arc<Mutex<Shared>>) -> Result<gst_app::AppSink, String> {
    let sink = rgba_sink(false);
    let pad = sink.static_pad("sink").ok_or("missing video sink pad")?;
    let events = shared.clone();
    pad.add_probe(
        gst::PadProbeType::EVENT_DOWNSTREAM | gst::PadProbeType::EVENT_FLUSH,
        move |pad, info| {
            match info.event().map(|e| e.type_()) {
                Some(gst::EventType::FlushStop) => {
                    let mut state = lock(&events);
                    state.ahead.clear();
                    state.origin = None;
                }
                // Finish showing the queue before the end of the file is reported.
                Some(gst::EventType::Eos) => {
                    while !lock(&events).ahead.is_empty()
                        && !pad.pad_flags().contains(gst::PadFlags::FLUSHING)
                    {
                        thread::sleep(Duration::from_millis(2));
                    }
                }
                _ => {}
            }
            gst::PadProbeReturn::Ok
        },
    );
    let (preroll, samples) = (shared.clone(), shared.clone());
    sink.set_callbacks(
        gst_app::AppSinkCallbacks::builder()
            .new_preroll(move |s| {
                let sample = s.pull_preroll().map_err(|_| gst::FlowError::Eos)?;
                let mut state = lock(&preroll);
                // Pausing prerolls a later frame than the ones still queued.
                if state.ahead.is_empty() {
                    state.arrival = Some(Instant::now());
                    state.show(sample);
                }
                Ok(gst::FlowSuccess::Ok)
            })
            .new_sample(move |s| {
                let sample = s.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                let due = running_time(&sample).unwrap_or(gst::ClockTime::ZERO);
                let late = report_lateness(s, due);
                wait_for_room(s, &samples);
                let mut state = lock(&samples);
                state.late += u64::from(late);
                state.received += 1;
                state.arrival = Some(Instant::now());
                state.ahead.push_back((due, sample));
                Ok(gst::FlowSuccess::Ok)
            })
            .build(),
    );
    Ok(sink)
}

fn running_time(sample: &gst::Sample) -> Option<gst::ClockTime> {
    sample
        .segment()?
        .downcast_ref::<gst::ClockTime>()?
        .to_running_time(sample.buffer()?.pts()?)
}

/// Asks a decoder that has fallen behind to skip ahead, so video catches up with its audio.
fn report_lateness(sink: &gst_app::AppSink, due: gst::ClockTime) -> bool {
    let Some(behind) = sink
        .current_running_time()
        .and_then(|now| now.checked_sub(due))
        .filter(|&behind| behind > LATE)
    else {
        return false;
    };
    if let Some(pad) = sink.static_pad("sink") {
        let diff = i64::try_from(behind.nseconds()).unwrap_or(i64::MAX);
        pad.push_event(gst::event::Qos::new(
            gst::QOSType::Underflow,
            1.0,
            diff,
            due,
        ));
    }
    true
}

// Never sleep with the queue locked, and let seeks and shutdown interrupt the wait.
fn wait_for_room(sink: &gst_app::AppSink, shared: &Mutex<Shared>) {
    let Some(pad) = sink.static_pad("sink") else {
        return;
    };
    while !pad.pad_flags().contains(gst::PadFlags::FLUSHING)
        && sink.pending_state() == gst::State::VoidPending
    {
        let now = sink.current_running_time();
        let mut state = lock(shared);
        if state.ahead.len() < AHEAD {
            return;
        }
        // Nothing is rendering, so keep up with the clock here.
        if sink.current_state() == gst::State::Playing
            && now.is_some_and(|now| state.ahead[1].0 + LATE < now)
        {
            if let Some((_, sample)) = state.ahead.pop_front() {
                state.show(sample);
            }
            continue;
        }
        drop(state);
        thread::sleep(Duration::from_millis(2));
    }
}

/// Continues from the start without flushing, so the last and first frames stay adjacent.
fn restart_segment(playbin: &gst::Element) {
    let _ = playbin.seek_simple(gst::SeekFlags::SEGMENT, gst::ClockTime::ZERO);
}

fn playbin(uri: &str, video: &gst::Element, audio: &gst::Element) -> Result<gst::Element, String> {
    let playbin = gst::ElementFactory::make("playbin")
        .property("uri", uri)
        .property("video-sink", video)
        .property("audio-sink", audio)
        .build()
        .map_err(|e| e.to_string())?;
    playbin.connect("deep-element-added", false, |values| {
        let element = values.get(2)?.get::<gst::Element>().ok()?;
        if element.factory()?.name() == "flvdemux" {
            // GStreamer 1.28 waits six seconds for more tracks even when it has both.
            element.connect("pad-added", true, |values| {
                let demux = values.first()?.get::<gst::Element>().ok()?;
                if demux.num_src_pads() == 2 {
                    demux.no_more_pads();
                }
                None
            });
        }
        if element.factory()?.name().starts_with("vtdec") {
            hold_early_end(&element);
        }
        if element.factory()?.name() == "uridecodebin" {
            element.connect("autoplug-select", false, |values| {
                let caps = values.get(2)?.get::<gst::Caps>().ok()?;
                let factory = values.get(3)?.get::<gst::ElementFactory>().ok()?;
                let skip = factory.name().starts_with("vtdec") && !vtdec_plays(&caps);
                let kind = gst::glib::Type::from_name("GstAutoplugSelectResult")?;
                gst::glib::EnumClass::with_type(kind)?.to_value_by_nick(if skip {
                    "skip"
                } else {
                    "try"
                })
            });
        }
        None
    });
    Ok(playbin)
}

/// Closing Apple's decoder while its queue is full waits forever unless it is flushed first.
fn release_decoders(pipeline: &gst::Element) {
    let Some(bin) = pipeline.downcast_ref::<gst::Bin>() else {
        return;
    };
    for element in bin.iterate_recurse().into_iter().flatten() {
        if element
            .factory()
            .is_some_and(|f| f.name().starts_with("vtdec"))
            && let Some(sink) = element.static_pad("sink")
        {
            sink.send_event(gst::event::FlushStart::new());
        }
    }
}

/// `GStreamer` 1.28 loses a lone picture when the file ends before Apple's decoder is running.
fn hold_early_end(decoder: &gst::Element) {
    let (Some(sink), Some(src)) = (decoder.static_pad("sink"), decoder.static_pad("src")) else {
        return;
    };
    let started = Arc::new(AtomicBool::new(false));
    let output = started.clone();
    src.add_probe(gst::PadProbeType::BUFFER, move |_, _| {
        output.store(true, Ordering::Release);
        gst::PadProbeReturn::Ok
    });
    sink.add_probe(
        gst::PadProbeType::EVENT_DOWNSTREAM | gst::PadProbeType::EVENT_FLUSH,
        move |pad, info| {
            match info.event().map(|e| e.type_()) {
                Some(gst::EventType::FlushStop) => started.store(false, Ordering::Release),
                Some(gst::EventType::Eos | gst::EventType::SegmentDone) => {
                    let deadline = Instant::now() + EARLY_END;
                    while !started.load(Ordering::Acquire)
                        && !pad.pad_flags().contains(gst::PadFlags::FLUSHING)
                        && Instant::now() < deadline
                    {
                        thread::sleep(Duration::from_millis(2));
                    }
                }
                _ => {}
            }
            gst::PadProbeReturn::Ok
        },
    );
}

/// Apple's decoder crashes on AV1 without codec data and refuses AV1 that is not 4:2:0.
fn vtdec_plays(caps: &gst::CapsRef) -> bool {
    caps.structure(0).is_none_or(|s| {
        s.name() != "video/x-av1"
            || (s.has_field("codec_data") && s.get::<&str>("profile") == Ok("main"))
    })
}

/// Restarts at the end when looping and records errors, on its own thread.
fn watch_bus(
    playbin: &gst::Element,
    shared: Arc<Mutex<Shared>>,
    owner: std::sync::Weak<AtomicBool>,
    capture: bool,
) {
    let Some(bus) = playbin.bus() else { return };
    let errors = shared.clone();
    // A message kept from an element inside playbin can free that element while playbin closes.
    bus.set_sync_handler(move |_, message| match message.view() {
        gst::MessageView::Eos(_) | gst::MessageView::SegmentDone(_) => gst::BusSyncReply::Pass,
        gst::MessageView::Error(e) => {
            lock(&errors).error = Some(e.error().to_string());
            gst::BusSyncReply::Drop
        }
        _ => gst::BusSyncReply::Drop,
    });
    let playbin = playbin.downgrade();
    thread::Builder::new()
        .name("mixora-video-bus".into())
        .spawn(move || {
            // A bus in NULL state flushes messages, including stop signals.
            while owner.strong_count() > 0 {
                let Some(message) = bus.timed_pop(gst::ClockTime::from_mseconds(250)) else {
                    continue;
                };
                match message.view() {
                    gst::MessageView::Eos(_) if capture => {
                        lock(&shared).error = Some("the source stopped".into());
                    }
                    gst::MessageView::Eos(_)
                        if owner
                            .upgrade()
                            .is_some_and(|flag| flag.load(Ordering::Acquire)) =>
                    {
                        if let Some(playbin) = playbin.upgrade() {
                            let _ =
                                playbin.seek_simple(gst::SeekFlags::FLUSH, gst::ClockTime::ZERO);
                        }
                    }
                    gst::MessageView::Eos(_) => {
                        let mut state = lock(&shared);
                        state.ended = true;
                        state.playing_out = [false; 2];
                    }
                    gst::MessageView::SegmentDone(_) => {
                        let looping = {
                            let mut state = lock(&shared);
                            let looping = owner
                                .upgrade()
                                .is_some_and(|flag| flag.load(Ordering::Acquire));
                            state.ended = !looping;
                            looping
                        };
                        if looping && let Some(playbin) = playbin.upgrade() {
                            restart_segment(&playbin);
                        }
                    }
                    _ => {}
                }
            }
        })
        .expect("spawning the video bus thread");
}

fn with_pixels<T>(sample: &gst::Sample, upload: impl FnOnce(u32, u32, &[u8]) -> T) -> Option<T> {
    let info = gst_video::VideoInfo::from_caps(sample.caps()?).ok()?;
    let buffer = sample.buffer()?;
    let frame = gst_video::VideoFrameRef::from_buffer_ref_readable(buffer, &info).ok()?;
    let (width, height) = (info.width(), info.height());
    let row = width as usize * 4;
    let stride = usize::try_from(frame.plane_stride()[0]).ok()?;
    let data = frame.plane_data(0).ok()?;
    let size = row.checked_mul(height as usize)?;
    if stride == row {
        return Some(upload(width, height, data.get(..size)?));
    }
    if stride < row {
        return None;
    }
    let mut rgba = Vec::with_capacity(size);
    for line in data.chunks(stride).take(height as usize) {
        rgba.extend_from_slice(line.get(..row)?);
    }
    (rgba.len() == size).then(|| upload(width, height, &rgba))
}

fn lock(shared: &Mutex<Shared>) -> std::sync::MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `frame-0007.png` becomes `frame-%04d.png` starting at 7.
fn sequence_pattern(first: &Path) -> Option<(std::path::PathBuf, u32)> {
    let stem = first.file_stem()?.to_str()?;
    let digits = stem.len() - stem.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    if digits == 0 {
        return None;
    }
    let (prefix, number) = stem.split_at(stem.len() - digits);
    let prefix = prefix.replace('%', "%%");
    let mut name = format!("{prefix}%0{digits}d");
    if let Some(ext) = first.extension().and_then(|e| e.to_str()) {
        name = format!("{name}.{ext}");
    }
    Some((first.with_file_name(name), number.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_streams_live_frames() {
        gst::init().unwrap();
        let source = gst::ElementFactory::make("videotestsrc")
            .property("is-live", true)
            .build()
            .unwrap();
        let shared = Arc::new(Mutex::new(Shared::default()));
        let sink = appsink(&shared).upcast();
        let player = VideoPlayer::capture(
            gst::Pipeline::new(),
            &[source],
            &["videoconvert"],
            &sink,
            shared,
        )
        .unwrap();
        let end = Instant::now() + Duration::from_secs(5);
        let mut frames = 0;
        while frames < 2 && Instant::now() < end {
            frames += usize::from(player.take_frame().is_some());
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(frames, 2);
    }

    #[test]
    fn a_stalled_source_shows_as_missing_arrivals_and_growing_age() {
        gst::init().unwrap();
        let caps = gst_video::VideoCapsBuilder::new()
            .format(gst_video::VideoFormat::Rgba)
            .width(16)
            .height(16)
            .framerate(gst::Fraction::new(30, 1))
            .build();
        let source = gst_app::AppSrc::builder()
            .caps(&caps)
            .is_live(true)
            .format(gst::Format::Time)
            .do_timestamp(true)
            .build();
        let shared = Arc::new(Mutex::new(Shared::default()));
        let sink = appsink(&shared).upcast();
        let player = VideoPlayer::capture(
            gst::Pipeline::new(),
            &[source.clone().upcast()],
            &[],
            &sink,
            shared,
        )
        .unwrap();
        let push = |count| {
            for _ in 0..count {
                source
                    .push_buffer(gst::Buffer::from_slice([0_u8; 16 * 16 * 4]))
                    .unwrap();
                thread::sleep(Duration::from_millis(33));
            }
            thread::sleep(Duration::from_millis(100));
        };
        push(10);
        let before = player.stats();
        assert_eq!(before.received, 10);
        thread::sleep(Duration::from_millis(500));
        let stalled = player.stats();
        assert_eq!(stalled.received, 10);
        assert!(stalled.age_ms.unwrap() >= before.age_ms.unwrap() + 500);
        push(5);
        let resumed = player.stats();
        assert_eq!(resumed.received, 15);
        assert!(resumed.age_ms.unwrap() < stalled.age_ms.unwrap());
        assert_eq!(player.error(), None);
    }

    #[test]
    fn stalled_microphone_is_reported_without_waiting_for_eos() {
        gst::init().unwrap();
        let source = gst::ElementFactory::make("appsrc")
            .property("is-live", true)
            .build()
            .unwrap();
        let sink = gst::ElementFactory::make("fakesink").build().unwrap();
        let shared = Arc::new(Mutex::new(Shared::default()));
        let player = VideoPlayer::capture(
            gst::Pipeline::new(),
            &[source],
            &["audioconvert"],
            &sink,
            shared.clone(),
        )
        .unwrap();
        assert_eq!(player.error(), None);
        lock(&shared).capture_activity =
            Some(Instant::now().checked_sub(Duration::from_secs(6)).unwrap());
        assert_eq!(
            player.error().as_deref(),
            Some("nothing received for 5 seconds")
        );
    }

    #[test]
    fn unknown_cameras_fail_to_open() {
        let result = VideoPlayer::camera("no camera has this name");
        assert!(
            matches!(result, Err(MediaError::Camera { .. })),
            "{result:?}"
        );
    }

    #[test]
    fn sequence_patterns_come_from_the_trailing_number() {
        assert_eq!(
            sequence_pattern(Path::new("shots/frame-0007.png")),
            Some((std::path::PathBuf::from("shots/frame-%04d.png"), 7))
        );
        assert_eq!(
            sequence_pattern(Path::new("50%_12.jpg")),
            Some((std::path::PathBuf::from("50%%_%02d.jpg"), 12))
        );
        assert_eq!(sequence_pattern(Path::new("logo.png")), None);
    }
}

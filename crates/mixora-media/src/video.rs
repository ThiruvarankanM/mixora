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
use crate::{Frame, MediaError};

#[derive(Debug, Default)]
struct Shared {
    frame: Option<gst::Sample>,
    scheduled: VecDeque<(Instant, gst::Sample)>,
    paused: Option<Instant>,
    received: u64,
    replaced: u64,
    arrival: Option<std::time::Instant>,
    capture_activity: Option<std::time::Instant>,
    error: Option<String>,
}

impl Shared {
    fn queue(&mut self, sample: gst::Sample, due: Option<Instant>) {
        self.received += 1;
        self.arrival = Some(Instant::now());
        if let Some(due) = due {
            if self.scheduled.len() == 4 {
                self.scheduled.pop_front();
                self.replaced += 1;
            }
            self.scheduled.push_back((due, sample));
        } else {
            // Preroll after a flush establishes a new playback timeline.
            self.scheduled.clear();
            if self.frame.replace(sample).is_some() {
                self.replaced += 1;
            }
        }
    }

    fn at(&mut self, deadline: Instant) -> Option<gst::Sample> {
        let mut selected = self.frame.take();
        let cutoff = self.paused.map_or(deadline, |at| at.min(deadline));
        while self
            .scheduled
            .front()
            .is_some_and(|(due, _)| *due <= cutoff)
        {
            if selected.is_some() {
                self.replaced += 1;
            }
            selected = self.scheduled.pop_front().map(|(_, sample)| sample);
        }
        selected
    }
}

/// Plays a video file on background threads. Every call returns without waiting on decoding.
#[derive(Debug)]
pub struct VideoPlayer {
    playbin: gst::Element,
    file_sink: Option<gst_app::AppSink>,
    shared: Arc<Mutex<Shared>>,
    looping: Arc<AtomicBool>,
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
        // Send timing feedback upstream so a slow decoder can catch up
        // instead of playing old pictures long after the corresponding audio.
        // Keep this local to file playback. Cameras have their own latency.
        let paced = cfg!(target_os = "macos");
        let video = video_sink(&shared, paced);
        if !paced {
            video.set_property("qos", true);
            video.set_property("max-lateness", 33_333_334_i64);
        }
        let playbin = gst::ElementFactory::make("playbin")
            .property("uri", uri)
            .property("video-sink", &video)
            .property("audio-sink", &audio)
            .build()
            .map_err(|e| e.to_string())?;
        let mut player = Self::start(playbin, shared, gst::State::Paused)?;
        player.file_sink = Some(video);
        Ok(player)
    }

    /// Opens a capture device by name, or the default camera when `device` is empty.
    pub fn camera(device: &str) -> Result<Self, MediaError> {
        let fail = |message: String| MediaError::Camera {
            device: device.to_owned(),
            message,
        };
        crate::gst_init().map_err(|e| fail(e.to_string()))?;
        let source = device_source(CAMERAS, device).map_err(fail)?;
        let shared = Arc::new(Mutex::new(Shared::default()));
        let sink = appsink(&shared).upcast();
        Self::capture(&source, &["videoconvert"], &sink, shared).map_err(fail)
    }

    /// Opens an audio input device by name, or the default one when `device` is empty.
    pub fn audio_device(device: &str, audio: AudioFeed) -> Result<Self, MediaError> {
        let fail = |message: String| MediaError::AudioDevice {
            device: device.to_owned(),
            message,
        };
        crate::gst_init().map_err(|e| fail(e.to_string()))?;
        let source = device_source(MICROPHONES, device).map_err(fail)?;
        let sink = audio.sink().upcast();
        let shared = Arc::new(Mutex::new(Shared::default()));
        Self::capture(&source, &["audioconvert", "audioresample"], &sink, shared).map_err(fail)
    }

    /// Runs `source`, the `convert` elements and `sink` as one live pipeline.
    fn capture(
        source: &gst::Element,
        convert: &[&str],
        sink: &gst::Element,
        shared: Arc<Mutex<Shared>>,
    ) -> Result<Self, String> {
        let mut chain = vec![source.clone()];
        for factory in convert {
            chain.push(
                gst::ElementFactory::make(factory)
                    .build()
                    .map_err(|e| e.to_string())?,
            );
        }
        chain.push(sink.clone());
        let pipeline = gst::Pipeline::new();
        pipeline
            .add_many(&chain)
            .and_then(|()| gst::Element::link_many(&chain))
            .map_err(|e| e.to_string())?;
        // Some drivers stop sending buffers without posting EOS or an error.
        // Track capture buffers only, including silence from a live microphone.
        let activity = shared.clone();
        sink.static_pad("sink")
            .ok_or("missing capture sink pad")?
            .add_probe(gst::PadProbeType::BUFFER, move |_, _| {
                lock(&activity).capture_activity = Some(std::time::Instant::now());
                gst::PadProbeReturn::Ok
            });
        lock(&shared).capture_activity = Some(std::time::Instant::now());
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
        };
        player.playbin.set_state(state).map_err(|e| e.to_string())?;
        Ok(player)
    }

    pub fn stats(&self) -> crate::VideoStats {
        // Never query a sink while holding the callback's mailbox lock.
        let late = self.file_sink.as_ref().and_then(|sink| {
            sink.property::<gst::Structure>("stats")
                .get::<u64>("dropped")
                .ok()
        });
        let state = lock(&self.shared);
        crate::VideoStats {
            late,
            received: state.received,
            replaced: state.replaced,
            age_ms: state.arrival.map(|at| at.elapsed().as_millis()),
        }
    }

    /// The newest decoded frame, once. `None` when no new frame arrived since the last call.
    pub fn take_frame(&self) -> Option<Frame> {
        self.with_latest_frame(|width, height, rgba| Frame {
            width,
            height,
            rgba: rgba.to_vec(),
        })
    }

    /// Consumes the newest sample once and borrows its pixels during upload.
    /// Release the mailbox lock before mapping or waiting on any GPU work.
    pub fn with_latest_frame<T>(&self, upload: impl FnOnce(u32, u32, &[u8]) -> T) -> Option<T> {
        self.with_frame_at(Instant::now(), upload)
    }

    /// Use the intended Program deadline rather than a late thread wake-up.
    pub fn with_frame_at<T>(
        &self,
        deadline: Instant,
        upload: impl FnOnce(u32, u32, &[u8]) -> T,
    ) -> Option<T> {
        let sample = lock(&self.shared).at(deadline)?;
        with_pixels(&sample, upload)
    }

    /// The playback error, if the file stopped playing because of one.
    pub fn error(&self) -> Option<String> {
        let mut state = lock(&self.shared);
        if state.error.is_none()
            && state
                .capture_activity
                .is_some_and(|last| last.elapsed() >= Duration::from_secs(5))
        {
            state.error = Some("no device buffers for five seconds".into());
        }
        state.error.clone()
    }

    pub fn set_playing(&self, playing: bool) {
        {
            let mut shared = lock(&self.shared);
            if playing {
                if let Some(at) = shared.paused.take() {
                    let shift = at.elapsed();
                    for (due, _) in &mut shared.scheduled {
                        *due += shift;
                    }
                }
            } else {
                shared.paused.get_or_insert_with(Instant::now);
            }
        }
        let state = if playing {
            gst::State::Playing
        } else {
            gst::State::Paused
        };
        let _ = self.playbin.set_state(state);
    }

    pub fn set_looping(&self, looping: bool) {
        self.looping.store(looping, Ordering::Relaxed);
    }

    pub fn seek(&self, position: Duration) {
        lock(&self.shared).scheduled.clear();
        let position =
            gst::ClockTime::from_nseconds(u64::try_from(position.as_nanos()).unwrap_or(u64::MAX));
        let _ = self
            .playbin
            .seek_simple(gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE, position);
    }
}

impl Drop for VideoPlayer {
    fn drop(&mut self) {
        self.looping.store(false, Ordering::Release);
        // Preroll delivers pixels before the asynchronous state change is
        // complete. Let pending pad setup finish before tearing it down.
        // The engine releases players on its loader thread.
        if self.file_sink.is_some() {
            let _ = self.playbin.state(gst::ClockTime::from_mseconds(500));
        }
        let _ = self.playbin.set_state(gst::State::Null);
    }
}

const CAMERAS: &str = "Video/Source";
const MICROPHONES: &str = "Audio/Source";

/// Names of the connected cameras, for `VideoPlayer::camera`.
pub fn cameras() -> Vec<String> {
    device_names(CAMERAS)
}

/// Names of the audio input devices, for `VideoPlayer::audio_device`.
pub fn audio_devices() -> Vec<String> {
    device_names(MICROPHONES)
}

fn device_names(class: &str) -> Vec<String> {
    if crate::gst_init().is_err() {
        return Vec::new();
    }
    devices(class)
        .iter()
        .map(|d| d.display_name().to_string())
        .collect()
}

/// A source element for the device named `name`, or the first device when `name` is empty.
fn device_source(class: &str, name: &str) -> Result<gst::Element, String> {
    devices(class)
        .into_iter()
        .find(|d| name.is_empty() || d.display_name() == name)
        .ok_or_else(|| "no such device".to_owned())?
        .create_element(None)
        .map_err(|e| e.to_string())
}

fn devices(class: &str) -> Vec<gst::Device> {
    let monitor = gst::DeviceMonitor::new();
    monitor.add_filter(Some(class), None);
    if monitor.start().is_err() {
        return Vec::new();
    }
    let devices = monitor.devices().into_iter().collect();
    monitor.stop();
    devices
}

/// Keeps only the newest frame, converted to RGBA.
fn appsink(shared: &Arc<Mutex<Shared>>) -> gst_app::AppSink {
    video_sink(shared, false)
}

// Only on the file decoder callback thread. Never sleep with the
// frame mailbox locked, and let seeks and shutdown interrupt the wait.
fn pace_file(sink: &gst_app::AppSink, sample: &gst::Sample) -> Option<Instant> {
    let segment = sample.segment()?.downcast_ref::<gst::ClockTime>()?;
    let target = segment.to_running_time(sample.buffer()?.pts()?)?;
    let now = sink.current_running_time()?;
    let clock = Instant::now();
    let due = if target >= now {
        clock.checked_add(Duration::from_nanos((target - now).nseconds()))?
    } else {
        clock.checked_sub(Duration::from_nanos((now - target).nseconds()))?
    };
    // Retain at most two source periods of look-ahead, even at high rates.
    let period = sample
        .buffer()?
        .duration()
        .map_or(0, gst::ClockTime::nseconds);
    let lead = Duration::from_nanos(period.saturating_mul(2).min(33_333_333));
    let pad = sink.static_pad("sink")?;
    while let Some(remaining) = due
        .saturating_duration_since(Instant::now())
        .checked_sub(lead)
    {
        if remaining.is_zero()
            || pad.pad_flags().contains(gst::PadFlags::FLUSHING)
            || sink.pending_state() != gst::State::VoidPending
        {
            break;
        }
        thread::sleep(remaining.min(Duration::from_millis(2)));
    }
    Some(due)
}

fn video_sink(shared: &Arc<Mutex<Shared>>, paced: bool) -> gst_app::AppSink {
    let sink = gst_app::AppSink::builder()
        .caps(
            &gst_video::VideoCapsBuilder::new()
                .format(gst_video::VideoFormat::Rgba)
                .build(),
        )
        .sync(!paced)
        .max_buffers(1)
        .drop(true)
        .build();
    let (preroll, sample) = (shared.clone(), shared.clone());
    sink.set_callbacks(
        gst_app::AppSinkCallbacks::builder()
            .new_preroll(move |s| {
                let picture = s.pull_preroll().map_err(|_| gst::FlowError::Eos)?;
                lock(&preroll).queue(picture, None);
                Ok(gst::FlowSuccess::Ok)
            })
            .new_sample(move |s| {
                let picture = s.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                let due = if paced { pace_file(s, &picture) } else { None };
                lock(&sample).queue(picture, due);
                Ok(gst::FlowSuccess::Ok)
            })
            .build(),
    );
    sink
}

/// Restarts at the end when looping and records errors, on its own thread.
fn watch_bus(
    playbin: &gst::Element,
    shared: Arc<Mutex<Shared>>,
    owner: std::sync::Weak<AtomicBool>,
    capture: bool,
) {
    let Some(bus) = playbin.bus() else { return };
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
                        lock(&shared).error = Some("device stopped delivering media".into());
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
                    gst::MessageView::Error(e) => {
                        lock(&shared).error = Some(e.error().to_string());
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
    use std::time::Instant;

    use super::*;

    fn picture(index: u64) -> gst::Sample {
        let mut buffer = gst::Buffer::new();
        buffer.get_mut().unwrap().set_offset(index);
        gst::Sample::builder().buffer(&buffer).build()
    }

    #[test]
    fn scheduled_frames_wait_for_their_slot_and_pause() {
        gst::init().unwrap();
        let mut state = Shared::default();
        let start = Instant::now();
        let slot = |i| start + Duration::from_millis(i);
        let number = |s: gst::Sample| s.buffer().unwrap().offset();
        state.queue(picture(1), Some(slot(10)));
        state.queue(picture(2), Some(slot(20)));
        assert!(state.at(slot(9)).is_none());
        assert_eq!(state.at(slot(10)).map(number), Some(1));
        state.paused = Some(slot(15));
        assert!(state.at(slot(100)).is_none());
        state.paused = None;
        assert_eq!(state.at(slot(20)).map(number), Some(2));
        assert!(state.at(slot(20)).is_none());
        assert_eq!(state.replaced, 0);
    }

    #[test]
    fn prefetch_is_bounded_and_preroll_resets_it() {
        gst::init().unwrap();
        let mut state = Shared::default();
        let start = Instant::now();
        for index in 1..=6 {
            state.queue(picture(index), Some(start + Duration::from_millis(index)));
        }
        assert_eq!(state.scheduled.len(), 4);
        assert_eq!(state.replaced, 2);
        let selected = state.at(start + Duration::from_millis(5)).unwrap();
        assert_eq!(selected.buffer().unwrap().offset(), 5);
        assert_eq!(state.replaced, 4);
        state.queue(picture(7), None);
        assert_eq!(state.at(start).unwrap().buffer().unwrap().offset(), 7);
        assert!(state.at(start + Duration::from_secs(1)).is_none());
    }

    #[test]
    fn capture_streams_live_frames() {
        gst::init().unwrap();
        let source = gst::ElementFactory::make("videotestsrc")
            .property("is-live", true)
            .build()
            .unwrap();
        let shared = Arc::new(Mutex::new(Shared::default()));
        let sink = appsink(&shared).upcast();
        let player = VideoPlayer::capture(&source, &["videoconvert"], &sink, shared).unwrap();
        let end = Instant::now() + Duration::from_secs(5);
        let mut frames = 0;
        while frames < 2 && Instant::now() < end {
            frames += usize::from(player.take_frame().is_some());
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(frames, 2);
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
        let player =
            VideoPlayer::capture(&source, &["audioconvert"], &sink, shared.clone()).unwrap();
        assert_eq!(player.error(), None);
        lock(&shared).capture_activity =
            Some(Instant::now().checked_sub(Duration::from_secs(6)).unwrap());
        assert_eq!(
            player.error().as_deref(),
            Some("no device buffers for five seconds")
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

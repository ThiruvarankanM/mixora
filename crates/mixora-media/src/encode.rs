use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;

use crate::audio::caps as audio_caps;
use crate::buses::MixTap;
use crate::replay::Replay;
use crate::tracks::play_only_the_first;
use crate::whip::{self, Feed, Whip};
use crate::{AudioFeed, Codec, MediaError, SoundOf, VideoSpec, hls};

// Hardware first, then software.
const VIDEO_ENCODERS: &[&str] = &[
    "vtenc_h264",
    "mfh264enc",
    "nvh264enc",
    "vah264enc",
    "x264enc",
    "openh264enc",
];
const PRORES_ENCODERS: &[&str] = &["vtenc_prores", "avenc_prores_ks"];
const AAC_ENCODERS: &[&str] = &["avenc_aac", "fdkaacenc", "voaacenc"];
const VIDEO_KBPS: u32 = 6000;
const AUDIO_BPS: u32 = 192_000;
const KEYFRAME_SECONDS: u32 = 2;
const LOST_AFTER: gst::ClockTime = gst::ClockTime::from_mseconds(250);
#[derive(Clone, Copy)]
enum Ingress {
    Rgba,
    Nv12Recording,
    Nv12Stream,
}

// Only file output can tolerate a longer burst. Bound retained pixels
// by 96 MiB per output and leave the live interleave window at 200 ms.
fn queue_capacity(spec: VideoSpec, input: Ingress) -> u64 {
    let pixels = u64::from(spec.width) * u64::from(spec.height);
    let (bytes, periods, limit) = match input {
        Ingress::Rgba => (pixels.saturating_mul(4), 5, 12),
        Ingress::Nv12Recording => (pixels.saturating_add(pixels / 2), 2, 30),
        Ingress::Nv12Stream => (pixels.saturating_add(pixels / 2), 5, 12),
    };
    let frames = u64::from(spec.fps_num).div_ceil(periods * u64::from(spec.fps_den.max(1)));
    frames
        .min((96 * 1024 * 1024) / bytes.max(1))
        .clamp(1, limit)
}
const FINISH_TIMEOUT: Duration = Duration::from_secs(10);

/// Encodes program frames, and the program mix when given one, to a file or streaming servers.
#[derive(Debug)]
pub struct Encoder {
    video_factory: &'static str,
    capacity: u64,
    nv12: bool,
    pipeline: gst::Pipeline,
    video: gst_app::AppSrc,
    audio: Vec<(gst_app::AppSrc, MixTap)>,
    duration: gst::ClockTime,
    error: Mutex<Option<String>>,
    destinations: Option<Arc<Mutex<Destinations>>>,
    cleanup: Option<DestinationCleanup>,
    /// The destinations reached over WHIP, by index.
    whips: Vec<(usize, Whip)>,
    replay: Option<Replay>,
    /// An MP4 or MOV with several audio tracks.
    many_tracks: Option<PathBuf>,
    finishing: bool,
    timing: Arc<Timing>,
}

#[derive(Debug, Default)]
struct Timing {
    submitted: AtomicU64,
    skipped: AtomicU64,
    encoded: AtomicU64,
    video: AtomicU64,
    audio: AtomicU64,
}

impl Timing {
    fn observe(self: &Arc<Self>, source: &gst_app::AppSrc, video: bool) {
        let timing = self.clone();
        let expected = AtomicU64::new(0);
        source.static_pad("src").expect("appsrc pad").add_probe(
            gst::PadProbeType::BUFFER,
            move |_, info| {
                if let Some(buffer) = info.buffer() {
                    if video {
                        let sequence = buffer.offset();
                        let next = expected.swap(sequence.saturating_add(1), Ordering::Relaxed);
                        timing
                            .skipped
                            .fetch_add(sequence.saturating_sub(next), Ordering::Relaxed);
                    }
                    if let Some(pts) = buffer.pts() {
                        let stamp = if video { &timing.video } else { &timing.audio };
                        stamp.store(pts.mseconds() + 1, Ordering::Relaxed);
                    }
                }
                gst::PadProbeReturn::Ok
            },
        );
    }

    /// Counts pictures an encoder takes in and never hands out, as Apple's does when it is busy.
    fn observe_encoder(self: &Arc<Self>, encoder: &gst::Element) {
        let inside = Arc::new(Mutex::new(VecDeque::new()));
        let entering = inside.clone();
        let sink = encoder.static_pad("sink").expect("encoder sink pad");
        sink.add_probe(gst::PadProbeType::BUFFER, move |pad, info| {
            lock(&entering).extend(running_time(pad, info));
            gst::PadProbeReturn::Ok
        });
        let timing = self.clone();
        let source = encoder.static_pad("src").expect("encoder source pad");
        source.add_probe(gst::PadProbeType::BUFFER, move |pad, info| {
            timing.encoded.fetch_add(1, Ordering::Relaxed);
            if let Some(at) = running_time(pad, info) {
                let mut inside = lock(&inside);
                let same = |t: &gst::ClockTime| t.absdiff(at) < gst::ClockTime::MSECOND;
                if let Some(index) = inside.iter().position(same) {
                    inside.remove(index);
                }
                // Encoders may reorder pictures, but never this far.
                while inside.front().is_some_and(|t| *t + LOST_AFTER < at) {
                    inside.pop_front();
                    timing.skipped.fetch_add(1, Ordering::Relaxed);
                }
            }
            gst::PadProbeReturn::Ok
        });
    }
}

/// Encoders shift timestamps, so only running time compares across one.
fn running_time(pad: &gst::Pad, info: &gst::PadProbeInfo) -> Option<gst::ClockTime> {
    let segment = pad.sticky_event::<gst::event::Segment>(0)?;
    let segment = segment.segment().downcast_ref::<gst::ClockTime>()?;
    segment.to_running_time(info.buffer()?.pts()?)
}

#[derive(Debug, Default)]
struct Destinations {
    alive: Vec<bool>,
    lost: Vec<(usize, String)>,
    /// Why the latest one failed.
    reason: String,
    /// The destinations with a finished HLS segment.
    written: Vec<usize>,
}

impl Destinations {
    fn lose(&mut self, index: usize, reason: String) {
        if self.alive[index] {
            self.alive[index] = false;
            self.reason.clone_from(&reason);
            self.lost.push((index, reason));
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Carrier {
    Rtmp,
    Srt,
    Whip,
    Hls,
}

impl Carrier {
    fn of(url: &str) -> Self {
        let is = |scheme: &str| {
            url.get(..scheme.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(scheme))
        };
        if is("srt://") {
            Self::Srt
        } else if is("https://") || is("http://") {
            Self::Whip
        } else if hls::is_playlist(url) {
            Self::Hls
        } else {
            Self::Rtmp
        }
    }
}

/// Muxers write a file without any picture and call it a success.
const NO_PICTURE: &str = "no picture was recorded";

impl Encoder {
    /// Records into `path`; its extension picks MP4, MOV or Matroska. ProRes needs MOV.
    pub fn record(
        path: &Path,
        spec: VideoSpec,
        codec: Codec,
        audio: Option<SoundOf<'_>>,
    ) -> Result<Self, MediaError> {
        Self::record_with_input(path, spec, codec, audio, false)
    }

    /// Select packed NV12 instead of RGBA only for a compatible H.264 producer.
    pub fn record_with_input(
        path: &Path,
        spec: VideoSpec,
        codec: Codec,
        audio: Option<SoundOf<'_>>,
        nv12: bool,
    ) -> Result<Self, MediaError> {
        let fail = |e: &dyn std::fmt::Display| MediaError::Encode(e.to_string());
        let muxer = muxer(path)?;
        if codec == Codec::ProRes && muxer != "qtmux" {
            return Err(fail(&"ProRes recordings end in .mov"));
        }
        let mux = make(muxer)?;
        let sink = gst::ElementFactory::make("filesink")
            .property("location", path.to_string_lossy().as_ref())
            .build()
            .map_err(|e| fail(&e))?;
        let pipeline = gst::Pipeline::new();
        pipeline.add_many([&mux, &sink]).map_err(|e| fail(&e))?;
        mux.link(&sink).map_err(|e| fail(&e))?;
        let mux = vec![mux];
        let sound = vec![mux.clone(); tracks(audio.as_ref())];
        let many_tracks = sound.len() > 1 && muxer != "matroskamux";
        let mut encoder = Self::build(
            pipeline,
            (&mux, &sound),
            spec,
            codec,
            audio,
            if nv12 {
                Ingress::Nv12Recording
            } else {
                Ingress::Rgba
            },
        )?;
        encoder.many_tracks = many_tracks.then(|| path.to_owned());
        Ok(encoder)
    }

    /// Streams H.264 and AAC to every `rtmp://`, `rtmps://` or `srt://` destination, and H.264
    /// and Opus to every `https://` or `http://` one, which are WHIP servers. A path that ends in
    /// `.m3u8` becomes HLS files.
    pub fn stream(
        destinations: &[String],
        spec: VideoSpec,
        audio: Option<SoundOf<'_>>,
    ) -> Result<Self, MediaError> {
        Self::stream_with_input(destinations, spec, audio, false)
    }

    /// Select packed NV12 instead of RGBA only for a compatible H.264 producer.
    pub fn stream_with_input(
        destinations: &[String],
        spec: VideoSpec,
        audio: Option<SoundOf<'_>>,
        nv12: bool,
    ) -> Result<Self, MediaError> {
        let fail = |e: &dyn std::fmt::Display| MediaError::Encode(e.to_string());
        crate::gst_init().map_err(|e| fail(&e))?;
        let pipeline = gst::Pipeline::new();
        // RTMP carries FLV, SRT and HLS carry MPEG-TS, each made only when a destination needs it.
        let mut muxes = Vec::new();
        let mut sound = vec![Vec::new(); tracks(audio.as_ref())];
        let mut outlet = |ts, carriers: &[_]| -> Result<Option<gst::Element>, MediaError> {
            if !destinations
                .iter()
                .any(|d| carriers.contains(&Carrier::of(d)))
            {
                return Ok(None);
            }
            let (mux, tee) = live_mux(&pipeline, ts, !sound.is_empty())?;
            // FLV has room for one track.
            let room = if ts { sound.len() } else { 1 };
            for track in sound.iter_mut().take(room) {
                track.push(mux.clone());
            }
            muxes.push(mux);
            Ok(Some(tee))
        };
        let flv = outlet(false, &[Carrier::Rtmp])?;
        let ts = outlet(true, &[Carrier::Srt, Carrier::Hls])?;
        let mut whips = destinations
            .iter()
            .enumerate()
            .filter(|(_, d)| Carrier::of(d) == Carrier::Whip)
            .peekable();
        let feed = whips.peek().map(|_| Feed::new(&pipeline)).transpose()?;
        muxes.extend(feed.as_ref().map(Feed::video));
        let mut opus = None;
        if let (Some(feed), Some((mixer, sounds))) = (&feed, &audio)
            && let Some(&sound) = sounds.first()
        {
            opus = Some((feed.sound(&pipeline)?, *mixer, sound));
        }
        let state = Arc::new(Mutex::new(Destinations {
            alive: vec![true; destinations.len()],
            ..Destinations::default()
        }));
        for (index, destination) in destinations.iter().enumerate() {
            let tee = match Carrier::of(destination) {
                Carrier::Rtmp => &flv,
                Carrier::Srt | Carrier::Hls => &ts,
                Carrier::Whip => continue,
            };
            let tee = tee.as_ref().expect("made for this destination's protocol");
            add_destination(&pipeline, tee, (index, destination), &state)?;
        }
        let shared = state.clone();
        pipeline
            .bus()
            .expect("pipelines have a bus")
            .set_sync_handler(move |_, message| {
                let gst::MessageView::Error(_) = message.view() else {
                    return gst::BusSyncReply::Pass;
                };
                let Some(index) = message.src().and_then(|s| destination_of(&s.name())) else {
                    return gst::BusSyncReply::Pass;
                };
                let mut state = lock(&shared);
                state.lose(index, "the connection failed".into());
                // The stream fails only once every destination has.
                if state.alive.contains(&true) {
                    gst::BusSyncReply::Drop
                } else {
                    gst::BusSyncReply::Pass
                }
            });
        let mut encoder = Self::build(
            pipeline,
            (&muxes, &sound),
            spec,
            Codec::H264,
            audio,
            if nv12 {
                Ingress::Nv12Stream
            } else {
                Ingress::Rgba
            },
        )?;
        if let Some((source, mixer, sound)) = opus {
            let tap = mixer.tap(sound, AudioFeed::new(source.clone()))?;
            encoder.audio.push((source, tap));
        }
        if let Some(feed) = feed {
            for (index, destination) in whips {
                let state = state.clone();
                let on_lost = move |reason| lock(&state).lose(index, reason);
                let whip = Whip::start(destination, feed.clone(), on_lost)?;
                encoder.whips.push((index, whip));
            }
        }
        encoder.cleanup = Some(DestinationCleanup::start(encoder.pipeline.clone())?);
        encoder.destinations = Some(state);
        Ok(encoder)
    }

    /// Encodes H.264 and AAC into memory, keeping the last `length` for [`Encoder::save_clip`].
    pub fn replay(
        length: Duration,
        spec: VideoSpec,
        audio: Option<SoundOf<'_>>,
        nv12: bool,
    ) -> Result<Self, MediaError> {
        let fail = |e: &dyn std::fmt::Display| MediaError::Encode(e.to_string());
        crate::gst_init().map_err(|e| fail(&e))?;
        let replay = Replay::new(length, tracks(audio.as_ref()));
        let (video, sound) = replay.sinks();
        let pipeline = gst::Pipeline::new();
        pipeline
            .add_many(std::iter::once(&video).chain(&sound))
            .map_err(|e| fail(&e))?;
        let input = if nv12 {
            Ingress::Nv12Recording
        } else {
            Ingress::Rgba
        };
        let sound: Vec<_> = sound.into_iter().map(|sink| vec![sink]).collect();
        let outlets = (&[video][..], &sound[..]);
        let mut encoder = Self::build(pipeline, outlets, spec, Codec::H264, audio, input)?;
        encoder.replay = Some(replay);
        Ok(encoder)
    }

    /// Writes the last `length` kept by a replay encoder to `path`, in the background.
    pub fn save_clip(&self, path: &Path, length: Duration) -> JoinHandle<Result<(), MediaError>> {
        let (replay, path) = (self.replay.clone(), path.to_owned());
        thread::spawn(move || match replay {
            Some(replay) => replay.save(&path, length),
            None => Err(MediaError::Encode("this output keeps no replay".into())),
        })
    }

    /// `outlets` take the encoded video and each encoded audio track.
    fn build(
        pipeline: gst::Pipeline,
        outlets: (&[gst::Element], &[Vec<gst::Element>]),
        spec: VideoSpec,
        codec: Codec,
        audio: Option<SoundOf<'_>>,
        input: Ingress,
    ) -> Result<Self, MediaError> {
        let fail = |e: &dyn std::fmt::Display| MediaError::Encode(e.to_string());
        let (video_factory, compressor) = match codec {
            Codec::H264 => video_encoder(spec)?,
            Codec::ProRes => first(PRORES_ENCODERS)?,
        };
        // GStreamer 1.28 cannot hand planar pictures to Apple's encoder on recent macOS.
        let input = if video_factory == "vtenc_h264" {
            Ingress::Rgba
        } else {
            input
        };
        let nv12 = !matches!(input, Ingress::Rgba);
        let caps = input_caps(spec, codec, nv12)?;
        let video = live_src(&caps);
        let timing = Arc::new(Timing::default());
        timing.observe(&video, true);
        // Bound the queue in frames. A single HD frame exceeds appsrc's default byte limit.
        video.set_property("max-bytes", 0_u64);
        let capacity = queue_capacity(spec, input);
        video.set_property("max-buffers", capacity);
        video.set_property_from_str("leaky-type", "downstream");
        let convert = make("videoconvert")?;
        if video_factory.starts_with("vtenc") {
            convert.set_property("n-threads", 4_u32);
        }
        let mut chain = vec![video.clone().upcast(), convert, make("queue")?];
        chain.extend(plain_colors(video_factory, spec, nv12)?);
        timing.observe_encoder(&compressor);
        chain.push(compressor);
        let h264 = codec == Codec::H264;
        link_into(&pipeline, &chain, h264.then_some("h264parse"), outlets.0)?;

        let mut sources = Vec::new();
        for muxes in outlets.1.iter().filter(|muxes| !muxes.is_empty()) {
            let src = sound_track(&pipeline, h264, muxes)?;
            if sources.is_empty() {
                timing.observe(&src, false);
            }
            sources.push(src);
        }

        pipeline
            .set_state(gst::State::Playing)
            .map_err(|e| fail(&e))?;
        let mut taps = Vec::new();
        if let Some((mixer, sounds)) = audio {
            for (src, sound) in sources.into_iter().zip(sounds) {
                taps.push((src.clone(), mixer.tap(sound, AudioFeed::new(src))?));
            }
        }
        Ok(Self {
            video_factory,
            capacity,
            nv12,
            pipeline,
            video,
            audio: taps,
            duration: gst::ClockTime::SECOND
                .mul_div_floor(u64::from(spec.fps_den), u64::from(spec.fps_num))
                .unwrap_or(gst::ClockTime::ZERO),
            error: Mutex::new(None),
            destinations: None,
            cleanup: None,
            whips: Vec::new(),
            replay: None,
            many_tracks: None,
            finishing: false,
            timing,
        })
    }

    pub fn uses_nv12(&self) -> bool {
        self.nv12
    }

    /// Queues one frame in the configured input format. Never blocks: the oldest frames drop when encoding lags.
    pub fn push_frame(&self, rgba: impl AsRef<[u8]> + Send + 'static) {
        self.push_captured_frame(rgba, Instant::now());
    }

    /// Translate capture time to this output's clock, excluding GPU queue delay.
    pub fn push_captured_frame(&self, rgba: impl AsRef<[u8]> + Send + 'static, captured: Instant) {
        let age = gst::ClockTime::try_from(captured.elapsed()).unwrap_or(gst::ClockTime::MAX);
        let time = self.video.current_running_time();
        let pts = time.and_then(|now| now.checked_sub(age));
        // Encoders refuse pictures that share a time, as those from before the start would.
        if time.is_some() && pts.is_none() {
            return;
        }
        let mut buffer = gst::Buffer::from_slice(rgba);
        let writable = buffer.get_mut().expect("new buffer");
        writable.set_offset(self.timing.submitted.fetch_add(1, Ordering::Relaxed));
        writable.set_duration(self.duration);
        writable.set_pts(pts);
        writable.set_dts(pts);
        if self.video.push_buffer(buffer).is_err() {
            lock(&self.error).get_or_insert_with(|| "Video encoder rejected a frame".into());
        }
    }

    /// The first error the pipeline reported, such as a refused connection or a full disk.
    pub fn error(&self) -> Option<String> {
        let mut error = lock(&self.error);
        if error.is_none()
            && let Some(state) = &self.destinations
        {
            let state = lock(state);
            if !state.alive.is_empty() && !state.alive.contains(&true) {
                *error = Some(format!("the stream could not be sent: {}", state.reason));
            }
        }
        if error.is_none()
            && let Some(bus) = self.pipeline.bus()
            && let Some(message) = bus.pop_filtered(&[gst::MessageType::Error])
            && let gst::MessageView::Error(e) = message.view()
        {
            *error = Some(if self.destinations.is_some() {
                "the stream could not be sent".into()
            } else {
                e.error().to_string()
            });
        }
        error.clone()
    }

    pub fn stats(&self) -> crate::EncoderStats {
        crate::EncoderStats {
            input_format: if self.nv12 { "NV12" } else { "RGBA" },
            video_factory: self.video_factory,
            submitted: self.timing.submitted.load(Ordering::Relaxed),
            skipped: self.timing.skipped.load(Ordering::Relaxed),
            video_ms: self.timing.video.load(Ordering::Relaxed).checked_sub(1),
            audio_ms: self.timing.audio.load(Ordering::Relaxed).checked_sub(1),
        }
    }

    /// Video frames awaiting encoding and the configured queue capacity.
    pub fn queue_depth(&self) -> (u64, u64) {
        (
            self.video.property::<u64>("current-level-buffers"),
            self.capacity,
        )
    }

    /// Require both outbound bytes and a rendered sample. A handshake alone
    /// is insufficient to indicate transmission.
    pub fn sending(&self, index: usize) -> bool {
        if let Some(state) = &self.destinations {
            let state = lock(state);
            if state.alive.get(index) != Some(&true) {
                return false;
            }
            if state.written.contains(&index) {
                return true;
            }
        }
        if let Some((_, whip)) = self.whips.iter().find(|(at, _)| *at == index) {
            return whip.is_sending();
        }
        self.pipeline
            .by_name(&format!("destination-{index}-sink"))
            .filter(|sink| !sink.is::<gst_app::AppSink>())
            .is_some_and(|sink| {
                let stats = sink.property::<gst::Structure>("stats");
                ["out-bytes-total", "bytes-sent-total"]
                    .iter()
                    .any(|&total| stats.get::<u64>(total).is_ok_and(|bytes| bytes > 0))
                    && sink
                        .property::<Option<gst::Sample>>("last-sample")
                        .is_some()
            })
    }

    /// Destinations that failed since the last call, by index.
    pub fn lost_destinations(&self) -> Vec<(usize, String)> {
        let Some(state) = &self.destinations else {
            return Vec::new();
        };
        let lost = std::mem::take(&mut lock(state).lost);
        for (index, _) in &lost {
            if let Some(cleanup) = &self.cleanup {
                let _ = cleanup.tx.send(*index);
            }
        }
        lost
    }

    // Removed so that finishing waits only for the destinations still live.
    fn remove_destination(pipeline: &gst::Pipeline, index: usize) {
        let elements =
            ["queue", "sink"].map(|part| pipeline.by_name(&format!("destination-{index}-{part}")));
        let [Some(queue), Some(sink)] = elements else {
            return;
        };
        if let Some(pad) = queue.static_pad("sink").and_then(|p| p.peer())
            && let Some(tee) = pad.parent_element()
        {
            tee.release_request_pad(&pad);
        }
        for element in [&queue, &sink] {
            let _ = element.set_state(gst::State::Null);
        }
        let _ = pipeline.remove_many([&queue, &sink]);
    }

    /// Ends the output and finalizes it in the background; join the handle to wait.
    pub fn finish(mut self) -> JoinHandle<Result<(), MediaError>> {
        // Filtering the bus for errors after EOS can discard a queued EOS.
        let failed = self.error();
        let _ = self.lost_destinations();
        let cleanup = self.cleanup.take();
        let mut sources = vec![self.video.clone()];
        for (src, tap) in std::mem::take(&mut self.audio) {
            drop(tap);
            sources.push(src);
        }
        let pipeline = self.pipeline.clone();
        let whips = std::mem::take(&mut self.whips);
        let many_tracks = self.many_tracks.take();
        self.finishing = true;
        let timing = self.timing.clone();
        thread::spawn(move || {
            // Detach failed sinks before EOS so they cannot hold up the live sinks.
            let drained = cleanup.map_or(Ok(()), DestinationCleanup::drain);
            for src in sources.into_iter().rev() {
                let _ = src.end_of_stream();
            }
            let result = match failed {
                Some(e) => Err(MediaError::Encode(e)),
                None => wait_for_eos(&pipeline, FINISH_TIMEOUT),
            };
            let closed = pipeline
                .set_state(gst::State::Null)
                .map_err(|e| MediaError::Encode(e.to_string()));
            for (_, whip) in &whips {
                whip.stop();
            }
            for (_, whip) in whips {
                whip.finish();
            }
            result?;
            drained?;
            closed?;
            if timing.encoded.load(Ordering::Relaxed) == 0 {
                return Err(MediaError::Encode(NO_PICTURE.into()));
            }
            many_tracks.map_or(Ok(()), |path| {
                play_only_the_first(&path).map_err(|e| MediaError::Encode(e.to_string()))
            })
        })
    }
}

// One worker serializes changes to the tee. At most one item per
// destination can be queued, since Destinations::lose is idempotent.
#[derive(Debug)]
struct DestinationCleanup {
    tx: mpsc::Sender<usize>,
    worker: JoinHandle<()>,
}

impl DestinationCleanup {
    fn start(pipeline: gst::Pipeline) -> Result<Self, MediaError> {
        let (tx, rx) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("mixora-destination-cleanup".into())
            .spawn(move || {
                for index in rx {
                    Encoder::remove_destination(&pipeline, index);
                }
            })
            .map_err(|e| MediaError::Encode(e.to_string()))?;
        Ok(Self { tx, worker })
    }

    fn drain(self) -> Result<(), MediaError> {
        drop(self.tx);
        self.worker
            .join()
            .map_err(|_| MediaError::Encode("destination cleanup failed".into()))
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        self.audio.clear();
        if !self.finishing {
            if let Some(cleanup) = self.cleanup.take() {
                let _ = cleanup.drain();
            }
            let _ = self.pipeline.set_state(gst::State::Null);
        }
    }
}

pub(crate) fn wait_for_eos(pipeline: &gst::Pipeline, timeout: Duration) -> Result<(), MediaError> {
    let bus = pipeline
        .bus()
        .ok_or_else(|| MediaError::Encode("the pipeline has no bus".into()))?;
    let message = bus.timed_pop_filtered(
        gst::ClockTime::from_nseconds(u64::try_from(timeout.as_nanos()).unwrap_or(u64::MAX)),
        &[gst::MessageType::Eos, gst::MessageType::Error],
    );
    match message.as_deref().map(gst::MessageRef::view) {
        Some(gst::MessageView::Eos(_)) => Ok(()),
        Some(gst::MessageView::Error(e)) => Err(MediaError::Encode(e.error().to_string())),
        _ => Err(MediaError::Encode("timed out finishing the output".into())),
    }
}

fn tracks(audio: Option<&SoundOf<'_>>) -> usize {
    audio.map_or(0, |(_, sounds)| sounds.len())
}

/// Encodes the sound pushed into the returned source for every one of `muxes`.
fn sound_track(
    pipeline: &gst::Pipeline,
    aac: bool,
    muxes: &[gst::Element],
) -> Result<gst_app::AppSrc, MediaError> {
    let src = live_src(&audio_caps());
    // Mixer taps cross pipeline clocks. Normalize jitter before encoding
    // so AAC and PCM both receive contiguous sample timestamps.
    let mut chain = vec![
        src.clone().upcast(),
        make("audioconvert")?,
        make("audioresample")?,
        make("queue")?,
        make("audiorate")?,
    ];
    if aac {
        let (_, encoder) = first(AAC_ENCODERS)?;
        set(&encoder, "bitrate", &AUDIO_BPS.to_string());
        chain.push(encoder);
    }
    link_into(pipeline, &chain, aac.then_some("aacparse"), muxes)?;
    Ok(src)
}

/// Links `chain` to every muxer, each behind its own `parser` because they want different framing.
pub(crate) fn link_into(
    pipeline: &gst::Pipeline,
    chain: &[gst::Element],
    parser: Option<&str>,
    muxes: &[gst::Element],
) -> Result<(), MediaError> {
    let fail = |e: &dyn std::fmt::Display| MediaError::Encode(e.to_string());
    let mut chain = chain.to_vec();
    if muxes.len() > 1 {
        chain.push(make("tee")?);
    }
    pipeline.add_many(&chain).map_err(|e| fail(&e))?;
    gst::Element::link_many(&chain).map_err(|e| fail(&e))?;
    for mux in muxes {
        let mut branch = Vec::new();
        if muxes.len() > 1 {
            branch.push(make("queue")?);
        }
        if let Some(parser) = parser {
            let parser = make(parser)?;
            // Receivers may join an MPEG-TS or WebRTC stream at any key frame.
            if mux.factory().is_some_and(|f| f.name() == "mpegtsmux") || mux.name() == whip::VIDEO {
                set(&parser, "config-interval", "-1");
            }
            branch.push(parser);
        }
        pipeline.add_many(&branch).map_err(|e| fail(&e))?;
        branch.insert(0, chain[chain.len() - 1].clone());
        branch.push(mux.clone());
        gst::Element::link_many(&branch).map_err(|e| fail(&e))?;
    }
    Ok(())
}

/// Hangs an RTMP or SRT server or HLS files from the `tee` of its container.
fn add_destination(
    pipeline: &gst::Pipeline,
    tee: &gst::Element,
    (index, url): (usize, &str),
    state: &Arc<Mutex<Destinations>>,
) -> Result<(), MediaError> {
    let fail = |e: &dyn std::fmt::Display| MediaError::Encode(e.to_string());
    let queue = gst::ElementFactory::make("queue")
        .name(format!("destination-{index}-queue"))
        .property_from_str("leaky", "downstream")
        .build()
        .map_err(|e| fail(&e))?;
    let carrier = Carrier::of(url);
    if carrier == Carrier::Hls {
        // Room for a slow disk.
        queue.set_property("max-size-buffers", 0_u32);
        queue.set_property("max-size-bytes", 16_u32 << 20);
        queue.set_property("max-size-time", 5 * gst::ClockTime::SECOND);
    }
    let sink = if carrier == Carrier::Srt {
        // Without reconnecting, a lost receiver is reported like a lost RTMP server.
        gst::ElementFactory::make("srtsink")
            .property("uri", url)
            .property("wait-for-connection", false)
            .property("auto-reconnect", false)
    } else if carrier == Carrier::Hls {
        gst::ElementFactory::make("appsink").property("sync", false)
    } else {
        gst::ElementFactory::make("rtmp2sink").property("location", url)
    };
    let sink = sink
        .name(format!("destination-{index}-sink"))
        .property("async", false)
        .build()
        .map_err(|e| fail(&e))?;
    if let Some(sink) = sink.downcast_ref::<gst_app::AppSink>() {
        write_files(sink, (index, url), state);
    }
    pipeline.add_many([&queue, &sink]).map_err(|e| fail(&e))?;
    gst::Element::link_many([tee, &queue, &sink]).map_err(|e| fail(&e))?;
    // Buffers for a dead destination never reach it, so its error can't stop the tee.
    let shared = state.clone();
    queue
        .static_pad("sink")
        .expect("queues have a sink pad")
        .add_probe(gst::PadProbeType::BUFFER, move |_, _| {
            if lock(&shared).alive[index] {
                gst::PadProbeReturn::Ok
            } else {
                gst::PadProbeReturn::Drop
            }
        });
    Ok(())
}

/// Writes HLS files on the thread of the queue before `sink`.
fn write_files(
    sink: &gst_app::AppSink,
    (index, playlist): (usize, &str),
    state: &Arc<Mutex<Destinations>>,
) {
    let writer = Arc::new(Mutex::new(hls::Writer::new(playlist)));
    let failed = |e: &std::io::Error| format!("the files could not be written: {e}");
    let (last, shared, ended) = (writer.clone(), state.clone(), state.clone());
    let callbacks = gst_app::AppSinkCallbacks::builder()
        .new_sample(move |sink| {
            let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
            let Some(data) = sample.buffer().and_then(|b| b.map_readable().ok()) else {
                return Ok(gst::FlowSuccess::Ok);
            };
            let result = lock(&writer).push(&data);
            let mut state = lock(&shared);
            match result {
                Ok(true) if !state.written.contains(&index) => state.written.push(index),
                Ok(_) => {}
                Err(e) => state.lose(index, failed(&e)),
            }
            Ok(gst::FlowSuccess::Ok)
        })
        .eos(move |_| {
            if let Err(e) = lock(&last).finish() {
                lock(&ended).lose(index, failed(&e));
            }
        })
        .build();
    sink.set_callbacks(callbacks);
}

/// Adds a muxer for MPEG-TS or RTMP to `pipeline`, and the tee its destinations hang from.
fn live_mux(
    pipeline: &gst::Pipeline,
    ts: bool,
    with_audio: bool,
) -> Result<(gst::Element, gst::Element), MediaError> {
    let fail = |e: &dyn std::fmt::Display| MediaError::Encode(e.to_string());
    let mux = if ts {
        let mux = make("mpegtsmux")?;
        // SRT sends seven 188-byte packets at a time.
        mux.set_property("alignment", 7);
        mux
    } else {
        let mux = make("flvmux")?;
        mux.set_property("streamable", true);
        mux
    };
    // Encoders complete at different times. Give the live aggregator
    // time to interleave delayed video before emitting newer audio.
    if with_audio {
        mux.set_property("latency", 200_000_000_u64);
    }
    let tee = make("tee")?;
    tee.set_property("allow-not-linked", true);
    pipeline.add_many([&mux, &tee]).map_err(|e| fail(&e))?;
    mux.link(&tee).map_err(|e| fail(&e))?;
    Ok((mux, tee))
}

/// The muxer for the container that a file name asks for.
pub(crate) fn muxer(path: &Path) -> Result<&'static str, MediaError> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    match ext.as_deref() {
        Some("mp4") => Ok("mp4mux"),
        Some("mov") => Ok("qtmux"),
        Some("mkv") => Ok("matroskamux"),
        _ => Err(MediaError::Encode(
            "recordings end in .mp4, .mov or .mkv".into(),
        )),
    }
}

fn destination_of(name: &str) -> Option<usize> {
    name.strip_prefix("destination-")?
        .split('-')
        .next()?
        .parse()
        .ok()
}

pub(crate) fn lock<T>(state: &Mutex<T>) -> MutexGuard<'_, T> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Constrains H.264 software output to broadly supported 4:2:0, and gives Apple's encoders YUV:
/// left to choose they get 16-bit RGB, which macOS now and then fails to convert.
pub(crate) fn plain_colors(
    factory: &str,
    spec: VideoSpec,
    nv12: bool,
) -> Result<Option<gst::Element>, MediaError> {
    let even = spec.width.is_multiple_of(2) && spec.height.is_multiple_of(2);
    let format = match factory {
        "vtenc_h264" => "UYVY",
        "vtenc_prores" => "AYUV64",
        "x264enc" if nv12 => "NV12",
        "x264enc" if even => "I420",
        _ => return Ok(None),
    };
    let filter = make("capsfilter")?;
    let caps = gst::Caps::builder("video/x-raw")
        .field("format", format)
        .field_if_some(
            "colorimetry",
            factory.starts_with("vtenc").then_some("bt709"),
        );
    filter.set_property("caps", caps.build());
    Ok(Some(filter))
}

pub(crate) fn input_caps(
    spec: VideoSpec,
    codec: Codec,
    nv12: bool,
) -> Result<gst::Caps, MediaError> {
    let fail = |e: &dyn std::fmt::Display| MediaError::Encode(e.to_string());
    if nv12
        && (codec != Codec::H264 || !spec.width.is_multiple_of(4) || !spec.height.is_multiple_of(2))
    {
        return Err(fail(&"incompatible NV12 input"));
    }
    Ok(gst::Caps::builder("video/x-raw")
        .field("format", if nv12 { "NV12" } else { "RGBA" })
        .field_if_some("colorimetry", nv12.then_some("bt709"))
        .field_if_some("chroma-site", nv12.then_some("jpeg"))
        .field("width", i32::try_from(spec.width).map_err(|e| fail(&e))?)
        .field("height", i32::try_from(spec.height).map_err(|e| fail(&e))?)
        .field(
            "framerate",
            gst::Fraction::new(
                i32::try_from(spec.fps_num).map_err(|e| fail(&e))?,
                i32::try_from(spec.fps_den).map_err(|e| fail(&e))?,
            ),
        )
        .build())
}

pub(crate) fn live_src(caps: &gst::Caps) -> gst_app::AppSrc {
    gst_app::AppSrc::builder()
        .caps(caps)
        .is_live(true)
        .format(gst::Format::Time)
        .do_timestamp(true)
        .build()
}

fn h264_factories(mode: &str) -> Result<&'static [&'static str], MediaError> {
    match mode {
        "auto" | "" => Ok(VIDEO_ENCODERS),
        "x264-live" => Ok(&["x264enc"]),
        _ => Err(MediaError::Encode(
            "MIXORA_H264_MODE must be auto or x264-live".into(),
        )),
    }
}

pub(crate) fn video_encoder(spec: VideoSpec) -> Result<(&'static str, gst::Element), MediaError> {
    let mode = std::env::var("MIXORA_H264_MODE").unwrap_or_default();
    let (name, encoder) = first(h264_factories(&mode)?)?;
    let bitrate = if name == "openh264enc" {
        VIDEO_KBPS * 1000
    } else {
        VIDEO_KBPS
    };
    set(&encoder, "bitrate", &bitrate.to_string());
    let keyframes = (KEYFRAME_SECONDS * spec.fps_num / spec.fps_den.max(1)).max(1);
    for property in ["key-int-max", "max-keyframe-interval", "gop-size"] {
        set(&encoder, property, &keyframes.to_string());
    }
    set(&encoder, "tune", "zerolatency");
    if mode == "x264-live" {
        set(&encoder, "speed-preset", "ultrafast");
        set(&encoder, "threads", "2");
    } else {
        set(&encoder, "speed-preset", "veryfast");
    }
    set(&encoder, "realtime", "true");
    set(&encoder, "allow-frame-reordering", "false");
    Ok((name, encoder))
}

/// The first of `factories` installed on this system.
fn first(factories: &[&'static str]) -> Result<(&'static str, gst::Element), MediaError> {
    crate::gst_init().map_err(|e| MediaError::Encode(e.to_string()))?;
    factories
        .iter()
        .find_map(|&f| gst::ElementFactory::make(f).build().ok().map(|e| (f, e)))
        .ok_or_else(|| MediaError::Encode(format!("no encoder installed among {factories:?}")))
}

pub(crate) fn make(factory: &str) -> Result<gst::Element, MediaError> {
    crate::gst_init().map_err(|e| MediaError::Encode(e.to_string()))?;
    gst::ElementFactory::make(factory)
        .build()
        .map_err(|e| MediaError::Encode(format!("{factory}: {e}")))
}

fn set(element: &gst::Element, property: &str, value: &str) {
    if element.find_property(property).is_some() {
        element.set_property_from_str(property, value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_software_mode_never_silently_falls_back() {
        assert_eq!(h264_factories("").unwrap(), VIDEO_ENCODERS);
        assert_eq!(h264_factories("auto").unwrap(), VIDEO_ENCODERS);
        assert_eq!(h264_factories("x264-live").unwrap(), ["x264enc"]);
        assert!(h264_factories("unknown").is_err());
    }

    #[test]
    fn pictures_lost_inside_the_encoder_are_counted() {
        crate::gst_init().unwrap();
        let pipeline = gst::parse::launch(
            "videotestsrc num-buffers=300 ! video/x-raw,framerate=30/1
             ! identity name=encoder drop-probability=0.5 ! fakesink name=out",
        )
        .unwrap()
        .downcast::<gst::Pipeline>()
        .unwrap();
        let timing = Arc::new(Timing::default());
        timing.observe_encoder(&pipeline.by_name("encoder").unwrap());
        let written = Arc::new(AtomicU64::new(0));
        let count = written.clone();
        let out = pipeline.by_name("out").unwrap().static_pad("sink").unwrap();
        out.add_probe(gst::PadProbeType::BUFFER, move |_, _| {
            count.fetch_add(1, Ordering::Relaxed);
            gst::PadProbeReturn::Ok
        });
        pipeline.set_state(gst::State::Playing).unwrap();
        wait_for_eos(&pipeline, Duration::from_secs(10)).unwrap();
        pipeline.set_state(gst::State::Null).unwrap();
        let lost = 300 - written.load(Ordering::Relaxed);
        let skipped = timing.skipped.load(Ordering::Relaxed);
        // The last quarter second is not known to be lost yet.
        assert!(
            (lost.saturating_sub(12)..=lost).contains(&skipped),
            "{skipped} of {lost}"
        );
        assert!(skipped > 50, "{skipped}");
    }

    #[test]
    fn queue_limits_time_and_rgba_memory() {
        let mut spec = VideoSpec {
            width: 1920,
            height: 1080,
            fps_num: 60_000,
            fps_den: 1001,
        };
        assert_eq!(queue_capacity(spec, Ingress::Rgba), 12);
        assert_eq!(queue_capacity(spec, Ingress::Nv12Recording), 30);
        assert_eq!(queue_capacity(spec, Ingress::Nv12Stream), 12);
        spec.fps_num = 30_000;
        assert_eq!(queue_capacity(spec, Ingress::Rgba), 6);
        spec.width = 3840;
        spec.height = 2160;
        assert_eq!(queue_capacity(spec, Ingress::Rgba), 3);
        assert_eq!(queue_capacity(spec, Ingress::Nv12Recording), 8);
        assert_eq!(queue_capacity(spec, Ingress::Nv12Stream), 6);
        spec.width = 7680;
        spec.height = 4320;
        assert_eq!(queue_capacity(spec, Ingress::Rgba), 1);
    }
}

use std::path::Path;
use std::sync::{Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;

use crate::audio::{Tap, caps as audio_caps};
use crate::{AudioFeed, AudioMixer, MediaError, VideoSpec};

// Hardware first, then software.
const VIDEO_ENCODERS: &[&str] = &[
    "vtenc_h264",
    "mfh264enc",
    "nvh264enc",
    "vah264enc",
    "x264enc",
    "openh264enc",
];
const AAC_ENCODERS: &[&str] = &["avenc_aac", "fdkaacenc", "voaacenc"];
const VIDEO_KBPS: u32 = 6000;
const AUDIO_BPS: u32 = 192_000;
const KEYFRAME_SECONDS: u32 = 2;
const QUEUED_FRAMES: u64 = 4;
const FINISH_TIMEOUT: Duration = Duration::from_secs(10);

/// Encodes program frames, and the program mix when given one, to a file or RTMP servers.
#[derive(Debug)]
pub struct Encoder {
    pipeline: gst::Pipeline,
    video: gst_app::AppSrc,
    audio: Option<(gst_app::AppSrc, Tap)>,
    duration: gst::ClockTime,
    error: Mutex<Option<String>>,
    finishing: bool,
}

impl Encoder {
    /// Records H.264 and AAC into `path`; its extension picks MP4, MOV or Matroska.
    pub fn record(
        path: &Path,
        spec: VideoSpec,
        audio: Option<&AudioMixer>,
    ) -> Result<Self, MediaError> {
        let fail = |e: &dyn std::fmt::Display| MediaError::Encode(e.to_string());
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase);
        let muxer = match ext.as_deref() {
            Some("mp4") => "mp4mux",
            Some("mov") => "qtmux",
            Some("mkv") => "matroskamux",
            _ => return Err(fail(&"recordings end in .mp4, .mov or .mkv")),
        };
        let mux = make(muxer)?;
        let sink = gst::ElementFactory::make("filesink")
            .property("location", path.to_string_lossy().as_ref())
            .build()
            .map_err(|e| fail(&e))?;
        let pipeline = gst::Pipeline::new();
        pipeline.add_many([&mux, &sink]).map_err(|e| fail(&e))?;
        mux.link(&sink).map_err(|e| fail(&e))?;
        Self::build(pipeline, &mux, spec, audio)
    }

    /// Streams H.264 and AAC as FLV to every `rtmp://` or `rtmps://` destination.
    pub fn stream(
        destinations: &[String],
        spec: VideoSpec,
        audio: Option<&AudioMixer>,
    ) -> Result<Self, MediaError> {
        let fail = |e: &dyn std::fmt::Display| MediaError::Encode(e.to_string());
        let mux = make("flvmux")?;
        mux.set_property("streamable", true);
        let tee = make("tee")?;
        let pipeline = gst::Pipeline::new();
        pipeline.add_many([&mux, &tee]).map_err(|e| fail(&e))?;
        mux.link(&tee).map_err(|e| fail(&e))?;
        for destination in destinations {
            let queue = make("queue")?;
            let sink = gst::ElementFactory::make("rtmp2sink")
                .property("location", destination)
                .property("async", false)
                .build()
                .map_err(|e| fail(&e))?;
            pipeline.add_many([&queue, &sink]).map_err(|e| fail(&e))?;
            gst::Element::link_many([&tee, &queue, &sink]).map_err(|e| fail(&e))?;
        }
        Self::build(pipeline, &mux, spec, audio)
    }

    fn build(
        pipeline: gst::Pipeline,
        mux: &gst::Element,
        spec: VideoSpec,
        mixer: Option<&AudioMixer>,
    ) -> Result<Self, MediaError> {
        let fail = |e: &dyn std::fmt::Display| MediaError::Encode(e.to_string());
        let caps = gst::Caps::builder("video/x-raw")
            .field("format", "RGBA")
            .field("width", i32::try_from(spec.width).map_err(|e| fail(&e))?)
            .field("height", i32::try_from(spec.height).map_err(|e| fail(&e))?)
            .field(
                "framerate",
                gst::Fraction::new(
                    i32::try_from(spec.fps_num).map_err(|e| fail(&e))?,
                    i32::try_from(spec.fps_den).map_err(|e| fail(&e))?,
                ),
            )
            .build();
        let video = live_src(&caps);
        video.set_property("max-buffers", QUEUED_FRAMES);
        video.set_property_from_str("leaky-type", "downstream");
        let encoder = video_encoder(spec)?;
        let chain = [
            video.clone().upcast(),
            make("videoconvert")?,
            make("queue")?,
            encoder,
            make("h264parse")?,
        ];
        pipeline.add_many(&chain).map_err(|e| fail(&e))?;
        gst::Element::link_many(&chain)
            .and_then(|()| chain[4].link(mux))
            .map_err(|e| fail(&e))?;

        let audio = match mixer {
            Some(_) => {
                let src = live_src(&audio_caps());
                let encoder = first(AAC_ENCODERS)?;
                set(&encoder, "bitrate", &AUDIO_BPS.to_string());
                let chain = [
                    src.clone().upcast(),
                    make("audioconvert")?,
                    make("audioresample")?,
                    make("queue")?,
                    encoder,
                    make("aacparse")?,
                ];
                pipeline.add_many(&chain).map_err(|e| fail(&e))?;
                gst::Element::link_many(&chain)
                    .and_then(|()| chain[5].link(mux))
                    .map_err(|e| fail(&e))?;
                Some(src)
            }
            None => None,
        };

        pipeline
            .set_state(gst::State::Playing)
            .map_err(|e| fail(&e))?;
        let audio = match (audio, mixer) {
            (Some(src), Some(mixer)) => Some((src.clone(), mixer.tap(AudioFeed::new(src))?)),
            _ => None,
        };
        Ok(Self {
            pipeline,
            video,
            audio,
            duration: gst::ClockTime::SECOND
                .mul_div_floor(u64::from(spec.fps_den), u64::from(spec.fps_num))
                .unwrap_or(gst::ClockTime::ZERO),
            error: Mutex::new(None),
            finishing: false,
        })
    }

    /// Queues one tightly packed RGBA frame. Never blocks: the oldest frames drop when encoding lags.
    pub fn push_frame(&self, rgba: Vec<u8>) {
        let mut buffer = gst::Buffer::from_mut_slice(rgba);
        buffer
            .get_mut()
            .expect("a new buffer is writable")
            .set_duration(self.duration);
        let _ = self.video.push_buffer(buffer);
    }

    /// The first error the pipeline reported, such as a refused connection or a full disk.
    pub fn error(&self) -> Option<String> {
        let mut error = self.error.lock().unwrap_or_else(PoisonError::into_inner);
        if error.is_none()
            && let Some(bus) = self.pipeline.bus()
            && let Some(message) = bus.pop_filtered(&[gst::MessageType::Error])
            && let gst::MessageView::Error(e) = message.view()
        {
            *error = Some(e.error().to_string());
        }
        error.clone()
    }

    /// Ends the output and finalizes it in the background; join the handle to wait.
    pub fn finish(mut self) -> JoinHandle<Result<(), MediaError>> {
        if let Some((src, tap)) = self.audio.take() {
            drop(tap);
            let _ = src.end_of_stream();
        }
        let _ = self.video.end_of_stream();
        let pipeline = self.pipeline.clone();
        let failed = self.error();
        self.finishing = true;
        thread::spawn(move || {
            let result = match failed {
                Some(e) => Err(MediaError::Encode(e)),
                None => wait_for_eos(&pipeline),
            };
            let _ = pipeline.set_state(gst::State::Null);
            result
        })
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        self.audio.take();
        if !self.finishing {
            let _ = self.pipeline.set_state(gst::State::Null);
        }
    }
}

fn wait_for_eos(pipeline: &gst::Pipeline) -> Result<(), MediaError> {
    let bus = pipeline
        .bus()
        .ok_or_else(|| MediaError::Encode("the pipeline has no bus".into()))?;
    let message = bus.timed_pop_filtered(
        gst::ClockTime::from_nseconds(u64::try_from(FINISH_TIMEOUT.as_nanos()).unwrap_or(u64::MAX)),
        &[gst::MessageType::Eos, gst::MessageType::Error],
    );
    match message.as_deref().map(gst::MessageRef::view) {
        Some(gst::MessageView::Eos(_)) => Ok(()),
        Some(gst::MessageView::Error(e)) => Err(MediaError::Encode(e.error().to_string())),
        _ => Err(MediaError::Encode("timed out finishing the output".into())),
    }
}

fn live_src(caps: &gst::Caps) -> gst_app::AppSrc {
    gst_app::AppSrc::builder()
        .caps(caps)
        .is_live(true)
        .format(gst::Format::Time)
        .do_timestamp(true)
        .build()
}

fn video_encoder(spec: VideoSpec) -> Result<gst::Element, MediaError> {
    let encoder = first(VIDEO_ENCODERS)?;
    let name = encoder.factory().map(|f| f.name().to_string());
    let bitrate = if name.as_deref() == Some("openh264enc") {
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
    set(&encoder, "speed-preset", "veryfast");
    set(&encoder, "realtime", "true");
    set(&encoder, "allow-frame-reordering", "false");
    Ok(encoder)
}

/// The first of `factories` installed on this system.
fn first(factories: &[&str]) -> Result<gst::Element, MediaError> {
    gst::init().map_err(|e| MediaError::Encode(e.to_string()))?;
    factories
        .iter()
        .find_map(|f| gst::ElementFactory::make(f).build().ok())
        .ok_or_else(|| MediaError::Encode(format!("no encoder installed among {factories:?}")))
}

fn make(factory: &str) -> Result<gst::Element, MediaError> {
    gst::init().map_err(|e| MediaError::Encode(e.to_string()))?;
    gst::ElementFactory::make(factory)
        .build()
        .map_err(|e| MediaError::Encode(format!("{factory}: {e}")))
}

fn set(element: &gst::Element, property: &str, value: &str) {
    if element.find_property(property).is_some() {
        element.set_property_from_str(property, value);
    }
}

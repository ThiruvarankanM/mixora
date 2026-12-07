use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;
use gstreamer_video::prelude::*;

use crate::{Frame, MediaError};

#[derive(Debug, Default)]
struct Shared {
    frame: Option<Frame>,
    error: Option<String>,
}

/// Plays a video file on background threads. Every call returns without waiting on decoding.
#[derive(Debug)]
pub struct VideoPlayer {
    playbin: gst::Element,
    shared: Arc<Mutex<Shared>>,
    looping: Arc<AtomicBool>,
}

impl VideoPlayer {
    /// Opens `path` paused on its first frame.
    pub fn open(path: &Path) -> Result<Self, MediaError> {
        let fail = |message: String| MediaError::Video {
            path: path.to_owned(),
            message,
        };
        let io = |source| MediaError::Io {
            path: path.to_owned(),
            source,
        };
        std::fs::metadata(path).map_err(io)?;
        gst::init().map_err(|e| fail(e.to_string()))?;
        let uri = std::path::absolute(path).map_err(io).and_then(|abs| {
            gst::glib::filename_to_uri(abs, None).map_err(|e| fail(e.to_string()))
        })?;

        let shared = Arc::new(Mutex::new(Shared::default()));
        let sink = gst_app::AppSink::builder()
            .caps(
                &gst_video::VideoCapsBuilder::new()
                    .format(gst_video::VideoFormat::Rgba)
                    .build(),
            )
            .max_buffers(1)
            .drop(true)
            .build();
        let on_sample = |shared: Arc<Mutex<Shared>>| {
            move |sample: gst::Sample| {
                if let Some(frame) = to_frame(&sample) {
                    lock(&shared).frame = Some(frame);
                }
            }
        };
        let (preroll, sample) = (on_sample(shared.clone()), on_sample(shared.clone()));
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
        let audio = gst::ElementFactory::make("fakesink")
            .property("sync", true)
            .build()
            .map_err(|e| fail(e.to_string()))?;
        let playbin = gst::ElementFactory::make("playbin")
            .property("uri", uri.as_str())
            .property("video-sink", &sink)
            .property("audio-sink", &audio)
            .build()
            .map_err(|e| fail(e.to_string()))?;

        let looping = Arc::new(AtomicBool::new(false));
        watch_bus(&playbin, shared.clone(), looping.clone());
        playbin
            .set_state(gst::State::Paused)
            .map_err(|e| fail(e.to_string()))?;
        Ok(Self {
            playbin,
            shared,
            looping,
        })
    }

    /// The newest decoded frame, once. `None` when no new frame arrived since the last call.
    pub fn take_frame(&self) -> Option<Frame> {
        lock(&self.shared).frame.take()
    }

    /// The playback error, if the file stopped playing because of one.
    pub fn error(&self) -> Option<String> {
        lock(&self.shared).error.clone()
    }

    pub fn set_playing(&self, playing: bool) {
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
        let position =
            gst::ClockTime::from_nseconds(u64::try_from(position.as_nanos()).unwrap_or(u64::MAX));
        let _ = self
            .playbin
            .seek_simple(gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE, position);
    }
}

impl Drop for VideoPlayer {
    fn drop(&mut self) {
        let _ = self.playbin.set_state(gst::State::Null);
        if let Some(bus) = self.playbin.bus() {
            let _ = bus.post(gst::message::Application::new(gst::Structure::new_empty(
                STOP,
            )));
        }
    }
}

const STOP: &str = "mixora-stop";

/// Restarts at the end when looping and records errors, on its own thread.
fn watch_bus(playbin: &gst::Element, shared: Arc<Mutex<Shared>>, looping: Arc<AtomicBool>) {
    let Some(bus) = playbin.bus() else { return };
    let playbin = playbin.downgrade();
    thread::Builder::new()
        .name("mixora-video-bus".into())
        .spawn(move || {
            for message in bus.iter_timed(gst::ClockTime::NONE) {
                match message.view() {
                    gst::MessageView::Eos(_) if looping.load(Ordering::Relaxed) => {
                        if let Some(playbin) = playbin.upgrade() {
                            let _ =
                                playbin.seek_simple(gst::SeekFlags::FLUSH, gst::ClockTime::ZERO);
                        }
                    }
                    gst::MessageView::Error(e) => {
                        lock(&shared).error = Some(e.error().to_string());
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
        .expect("spawning the video bus thread");
}

fn to_frame(sample: &gst::Sample) -> Option<Frame> {
    let info = gst_video::VideoInfo::from_caps(sample.caps()?).ok()?;
    let buffer = sample.buffer()?;
    let frame = gst_video::VideoFrameRef::from_buffer_ref_readable(buffer, &info).ok()?;
    let (width, height) = (info.width(), info.height());
    let row = width as usize * 4;
    let stride = usize::try_from(frame.plane_stride()[0]).ok()?;
    let data = frame.plane_data(0).ok()?;
    let mut rgba = Vec::with_capacity(row * height as usize);
    for line in data.chunks(stride).take(height as usize) {
        rgba.extend_from_slice(line.get(..row)?);
    }
    Some(Frame {
        width,
        height,
        rgba,
    })
}

fn lock(shared: &Mutex<Shared>) -> std::sync::MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

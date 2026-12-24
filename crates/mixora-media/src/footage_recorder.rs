use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;

use crate::encode::{lock, make, wait_for_eos};
use crate::{Footage, MediaError, VideoSpec};

/// Pictures that may wait for the disk before new ones are left out.
const MAX_WAITING: usize = 8;
const QUALITY: i32 = 90;
const FINISH_TIMEOUT: Duration = Duration::from_secs(10);

/// Compresses the pictures of one camera and writes them down, away from the render loop.
#[derive(Debug)]
pub struct FootageRecorder {
    pipeline: gst::Pipeline,
    source: gst_app::AppSrc,
    footage: Footage,
    waiting: Arc<AtomicUsize>,
    error: Arc<Mutex<Option<String>>>,
}

impl FootageRecorder {
    pub fn create(folder: &Path, camera: usize, spec: VideoSpec) -> Result<Self, MediaError> {
        let fail = |e: &dyn std::fmt::Display| MediaError::Encode(e.to_string());
        let convert = make("videoconvert")?;
        let encoder = make("jpegenc")?;
        encoder.set_property("quality", QUALITY);
        let mut writer = Footage::create(folder, camera)?;
        let footage = writer.footage();
        let rate = |spec: VideoSpec| {
            let part = |n: u32| i32::try_from(n).unwrap_or(i32::MAX);
            gst::Fraction::new(part(spec.fps_num), part(spec.fps_den))
        };
        let caps = gst::Caps::builder("video/x-raw")
            .field("format", "RGBA")
            .field("width", i32::try_from(spec.width).map_err(|e| fail(&e))?)
            .field("height", i32::try_from(spec.height).map_err(|e| fail(&e))?)
            .field("framerate", rate(spec))
            .build();
        // JPEG files use the full range of values, or black turns grey.
        let full_range = gst::Caps::builder("video/x-raw")
            .field("format", "I420")
            .field("colorimetry", "1:4:0:0")
            .build();
        let source = gst_app::AppSrc::builder()
            .caps(&caps)
            .format(gst::Format::Time)
            .max_bytes(0)
            .build();
        let waiting = Arc::new(AtomicUsize::new(0));
        let error = Arc::new(Mutex::new(None));
        let (done, failed) = (waiting.clone(), error.clone());
        let sink = gst_app::AppSink::builder()
            .sync(false)
            .callbacks(
                gst_app::AppSinkCallbacks::builder()
                    .new_sample(move |sink| {
                        let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                        let buffer = sample.buffer().ok_or(gst::FlowError::Error)?;
                        let frame = buffer.pts().map_or(0, gst::ClockTime::mseconds);
                        let jpeg = buffer.map_readable().map_err(|_| gst::FlowError::Error)?;
                        let written = writer.add(frame, &jpeg);
                        done.fetch_sub(1, Ordering::Relaxed);
                        written.map_err(|e| {
                            lock(&failed).get_or_insert_with(|| e.to_string());
                            gst::FlowError::Error
                        })?;
                        Ok(gst::FlowSuccess::Ok)
                    })
                    .build(),
            )
            .build();
        let pipeline = gst::Pipeline::new();
        let elements = [source.upcast_ref(), &convert, &encoder, sink.upcast_ref()];
        pipeline.add_many(elements).map_err(|e| fail(&e))?;
        source.link(&convert).map_err(|e| fail(&e))?;
        convert
            .link_filtered(&encoder, &full_range)
            .map_err(|e| fail(&e))?;
        encoder.link(&sink).map_err(|e| fail(&e))?;
        let recorder = Self {
            pipeline,
            source,
            footage,
            waiting,
            error,
        };
        let playing = recorder.pipeline.set_state(gst::State::Playing);
        playing.map_err(|e| fail(&e))?;
        Ok(recorder)
    }

    pub fn footage(&self) -> Footage {
        self.footage.clone()
    }

    /// Whether another picture would be taken, or left out because the disk is behind.
    pub fn has_room(&self) -> bool {
        self.waiting.load(Ordering::Relaxed) < MAX_WAITING
    }

    /// Adds the picture of a frame as tightly packed RGBA rows.
    pub fn push(&self, frame: u64, rgba: impl AsRef<[u8]> + Send + 'static) {
        let mut buffer = gst::Buffer::from_slice(rgba);
        let writable = buffer.get_mut().expect("new buffer");
        // The time only carries the number of the frame.
        writable.set_pts(gst::ClockTime::from_mseconds(frame));
        self.waiting.fetch_add(1, Ordering::Relaxed);
        if self.source.push_buffer(buffer).is_err() {
            let stopped = || "the pictures are no longer taken".to_owned();
            lock(&self.error).get_or_insert_with(stopped);
        }
    }

    /// The first thing that went wrong, such as a full disk.
    pub fn error(&self) -> Option<String> {
        let mut error = lock(&self.error);
        if error.is_none()
            && let Some(bus) = self.pipeline.bus()
            && let Some(message) = bus.pop_filtered(&[gst::MessageType::Error])
            && let gst::MessageView::Error(e) = message.view()
        {
            *error = Some(e.error().to_string());
        }
        error.clone()
    }

    /// Writes down what is still waiting, on another thread.
    pub fn finish(self) -> JoinHandle<Result<(), MediaError>> {
        thread::spawn(move || {
            let _ = self.source.end_of_stream();
            let written = wait_for_eos(&self.pipeline, FINISH_TIMEOUT);
            match lock(&self.error).clone() {
                Some(e) => Err(MediaError::Encode(e)),
                None => written,
            }
        })
    }
}

impl Drop for FootageRecorder {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

use std::collections::VecDeque;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;

use crate::MediaError;
use crate::encode::{lock, make, muxer, wait_for_eos};

const WRITE_TIMEOUT: Duration = Duration::from_secs(60);

/// The latest encoded program, kept in memory. It always starts at a key frame.
#[derive(Debug)]
struct Kept {
    length: gst::ClockTime,
    video: VecDeque<gst::Sample>,
    audio: VecDeque<gst::Sample>,
}

#[derive(Debug, Clone)]
pub(crate) struct Replay(Arc<Mutex<Kept>>);

impl Replay {
    pub fn new(length: Duration) -> Self {
        Self(Arc::new(Mutex::new(Kept {
            length: clock_time(length),
            video: VecDeque::new(),
            audio: VecDeque::new(),
        })))
    }

    /// Sinks for the encoded video and audio.
    pub fn sinks(&self) -> [gst::Element; 2] {
        let video = gst::Caps::builder("video/x-h264")
            .field("stream-format", "avc")
            .field("alignment", "au")
            .build();
        let audio = gst::Caps::builder("audio/mpeg")
            .field("mpegversion", 4)
            .field("stream-format", "raw")
            .build();
        [(video, true), (audio, false)].map(|(caps, video)| {
            let kept = self.0.clone();
            gst_app::AppSink::builder()
                .caps(&caps)
                .sync(false)
                .async_(false)
                .callbacks(
                    gst_app::AppSinkCallbacks::builder()
                        .new_sample(move |sink| {
                            let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                            if let Some(sample) = in_running_time(&sample) {
                                lock(&kept).push(sample, video);
                            }
                            Ok(gst::FlowSuccess::Ok)
                        })
                        .build(),
                )
                .build()
                .upcast()
        })
    }

    /// Writes the last `length` to `path`, from the key frame before it. Blocks until done.
    pub fn save(&self, path: &Path, length: Duration) -> Result<(), MediaError> {
        let (video, audio) = lock(&self.0).last(clock_time(length));
        let partial = crate::partial(path);
        let saved = write(path, &partial, &video, &audio).and_then(|()| {
            std::fs::rename(&partial, path).map_err(|e| MediaError::Encode(e.to_string()))
        });
        if saved.is_err() {
            let _ = std::fs::remove_file(&partial);
        }
        saved
    }
}

impl Kept {
    fn push(&mut self, sample: gst::Sample, video: bool) {
        if !video {
            self.audio.push_back(sample);
            return;
        }
        self.video.push_back(sample);
        let start = self.start_of(self.length);
        self.video.drain(..start);
        let first = self.video.front().and_then(pts);
        while self.audio.front().is_some_and(|s| pts(s) < first) {
            self.audio.pop_front();
        }
    }

    /// Index of the last key frame at least `length` before the newest picture, or the first one.
    fn start_of(&self, length: gst::ClockTime) -> usize {
        let newest = self.video.back().and_then(pts).unwrap_or_default();
        let from = newest.saturating_sub(length);
        self.video
            .iter()
            .rposition(|s| is_key(s) && pts(s).is_some_and(|at| at <= from))
            .or_else(|| self.video.iter().position(is_key))
            .unwrap_or(0)
    }

    fn last(&self, length: gst::ClockTime) -> (Vec<gst::Sample>, Vec<gst::Sample>) {
        let video: Vec<_> = self.video.range(self.start_of(length)..).cloned().collect();
        let first = video.first().and_then(pts);
        let audio = self.audio.iter().filter(|s| pts(s) >= first);
        (video, audio.cloned().collect())
    }
}

fn write(
    path: &Path,
    partial: &Path,
    video: &[gst::Sample],
    audio: &[gst::Sample],
) -> Result<(), MediaError> {
    let fail = |e: &dyn std::fmt::Display| MediaError::Encode(e.to_string());
    let Some(first) = video.first().filter(|s| is_key(s)) else {
        return Err(fail(&"nothing has been kept yet"));
    };
    let buffer = first.buffer().expect("kept samples have a buffer");
    let start = buffer.dts().min(buffer.pts()).or(buffer.pts());
    let start = start.unwrap_or_default();
    let mux = make(muxer(path)?)?;
    let sink = gst::ElementFactory::make("filesink")
        .property("location", partial.to_string_lossy().as_ref())
        .build()
        .map_err(|e| fail(&e))?;
    let pipeline = gst::Pipeline::new();
    pipeline.add_many([&mux, &sink]).map_err(|e| fail(&e))?;
    mux.link(&sink).map_err(|e| fail(&e))?;
    let mut feeds = Vec::new();
    for samples in [video, audio] {
        let Some(caps) = samples.first().and_then(|s| s.caps()) else {
            continue;
        };
        let caps = caps.to_owned();
        let source = gst_app::AppSrc::builder()
            .caps(&caps)
            .format(gst::Format::Time)
            .max_bytes(0)
            .build();
        pipeline.add(&source).map_err(|e| fail(&e))?;
        source.link_filtered(&mux, &caps).map_err(|e| fail(&e))?;
        feeds.push((source, samples));
    }
    let written = pipeline
        .set_state(gst::State::Playing)
        .map_err(|e| fail(&e))
        .and_then(|_| {
            for (source, samples) in feeds {
                for sample in samples {
                    let mut buffer = sample.buffer_owned().expect("kept samples have a buffer");
                    let shifted = buffer.make_mut();
                    shifted.set_pts(shifted.pts().map(|t| t.saturating_sub(start)));
                    shifted.set_dts(shifted.dts().map(|t| t.saturating_sub(start)));
                    source.push_buffer(buffer).map_err(|e| fail(&e))?;
                }
                source.end_of_stream().map_err(|e| fail(&e))?;
            }
            wait_for_eos(&pipeline, WRITE_TIMEOUT)
        });
    let _ = pipeline.set_state(gst::State::Null);
    written
}

/// Encoders start their timestamps differently, so audio and video compare only in running time.
fn in_running_time(sample: &gst::Sample) -> Option<gst::Sample> {
    let mut buffer = sample.buffer_owned()?;
    let segment = sample.segment()?.downcast_ref::<gst::ClockTime>()?;
    let pts = buffer.pts()?;
    let shift = pts.checked_sub(segment.to_running_time(pts)?)?;
    let dts = buffer.dts().map(|dts| dts.saturating_sub(shift));
    let stamped = buffer.make_mut();
    stamped.set_pts(pts - shift);
    stamped.set_dts(dts);
    let caps = sample.caps_owned()?;
    Some(gst::Sample::builder().buffer(&buffer).caps(&caps).build())
}

fn is_key(sample: &gst::Sample) -> bool {
    sample
        .buffer()
        .is_some_and(|b| !b.flags().contains(gst::BufferFlags::DELTA_UNIT))
}

fn pts(sample: &gst::Sample) -> Option<gst::ClockTime> {
    sample.buffer().and_then(gst::BufferRef::pts)
}

fn clock_time(length: Duration) -> gst::ClockTime {
    gst::ClockTime::try_from(length).unwrap_or(gst::ClockTime::MAX)
}

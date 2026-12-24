use std::collections::VecDeque;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;

use crate::MediaError;
use crate::encode::{lock, make, muxer, wait_for_eos};
use crate::tracks::play_only_the_first;

const WRITE_TIMEOUT: Duration = Duration::from_secs(60);

/// The latest encoded program, kept in memory. It always starts at a key frame.
#[derive(Debug)]
struct Kept {
    length: gst::ClockTime,
    video: VecDeque<gst::Sample>,
    /// One for every track.
    audio: Vec<VecDeque<gst::Sample>>,
}

#[derive(Debug, Clone)]
pub(crate) struct Replay(Arc<Mutex<Kept>>);

impl Replay {
    pub fn new(length: Duration, tracks: usize) -> Self {
        Self(Arc::new(Mutex::new(Kept {
            length: clock_time(length),
            video: VecDeque::new(),
            audio: vec![VecDeque::new(); tracks],
        })))
    }

    /// Sinks for the encoded video and each audio track.
    pub fn sinks(&self) -> (gst::Element, Vec<gst::Element>) {
        let video = gst::Caps::builder("video/x-h264")
            .field("stream-format", "avc")
            .field("alignment", "au")
            .build();
        let audio = gst::Caps::builder("audio/mpeg")
            .field("mpegversion", 4)
            .field("stream-format", "raw")
            .build();
        let tracks = lock(&self.0).audio.len();
        let sounds = (0..tracks).map(|track| self.sink(&audio, Some(track)));
        (self.sink(&video, None), sounds.collect())
    }

    fn sink(&self, caps: &gst::Caps, track: Option<usize>) -> gst::Element {
        let kept = self.0.clone();
        gst_app::AppSink::builder()
            .caps(caps)
            .sync(false)
            .async_(false)
            .callbacks(
                gst_app::AppSinkCallbacks::builder()
                    .new_sample(move |sink| {
                        let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                        if let Some(sample) = in_running_time(&sample) {
                            lock(&kept).push(sample, track);
                        }
                        Ok(gst::FlowSuccess::Ok)
                    })
                    .build(),
            )
            .build()
            .upcast()
    }

    /// Writes the last `length` to `path`, from the key frame before it. Blocks until done.
    pub fn save(&self, path: &Path, length: Duration) -> Result<(), MediaError> {
        let streams = lock(&self.0).last(clock_time(length));
        let partial = crate::partial(path);
        let saved = write(path, &partial, &streams).and_then(|()| {
            if streams.len() > 2 && muxer(path)? != "matroskamux" {
                play_only_the_first(&partial).map_err(|e| MediaError::Encode(e.to_string()))?;
            }
            std::fs::rename(&partial, path).map_err(|e| MediaError::Encode(e.to_string()))
        });
        if saved.is_err() {
            let _ = std::fs::remove_file(&partial);
        }
        saved
    }
}

impl Kept {
    /// Keeps a picture, or a piece of the sound of `track`.
    fn push(&mut self, sample: gst::Sample, track: Option<usize>) {
        if let Some(track) = track {
            self.audio[track].push_back(sample);
            return;
        }
        self.video.push_back(sample);
        let start = self.start_of(self.length);
        self.video.drain(..start);
        let first = self.video.front().and_then(pts);
        for track in &mut self.audio {
            while track.front().is_some_and(|s| pts(s) < first) {
                track.pop_front();
            }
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

    /// The pictures, then the sound of each track.
    fn last(&self, length: gst::ClockTime) -> Vec<Vec<gst::Sample>> {
        let video: Vec<_> = self.video.range(self.start_of(length)..).cloned().collect();
        let first = video.first().and_then(pts);
        let sound = self.audio.iter().map(|track| {
            let wanted = track.iter().filter(|s| pts(s) >= first);
            wanted.cloned().collect()
        });
        std::iter::once(video).chain(sound).collect()
    }
}

/// The first of `streams` is the video.
fn write(path: &Path, partial: &Path, streams: &[Vec<gst::Sample>]) -> Result<(), MediaError> {
    let fail = |e: &dyn std::fmt::Display| MediaError::Encode(e.to_string());
    let Some(first) = streams[0].first().filter(|s| is_key(s)) else {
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
    for samples in streams {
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

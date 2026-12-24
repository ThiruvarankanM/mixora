use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;

use crate::encode::{
    input_caps, link_into, make, muxer, plain_colors, video_encoder, wait_for_eos,
};
use crate::footage::{self, Footage};
use crate::{Codec, MediaError, VideoSpec};

/// Pictures that may wait for the encoder.
const MAX_WAITING: u64 = 4;
const FINISH_TIMEOUT: Duration = Duration::from_secs(60);
/// How long the newest pictures may take to get from the recorder to the disk.
const PATIENCE: Duration = Duration::from_secs(1);

/// Writes pictures of recorded cameras to a video file without sound, which appears only once it
/// is complete. Blocks until then, or until `stop`.
pub fn write_reel(
    path: &Path,
    spec: VideoSpec,
    pictures: impl Iterator<Item = (Arc<[Option<Footage>]>, u64)>,
    stop: &AtomicBool,
) -> Result<(), MediaError> {
    let partial = crate::partial(path);
    let written = write(path, &partial, spec, pictures, stop).and_then(|()| {
        std::fs::rename(&partial, path).map_err(|source| MediaError::Io {
            path: path.to_owned(),
            source,
        })
    });
    if written.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    written
}

fn fail(e: &dyn std::fmt::Display) -> MediaError {
    MediaError::Encode(e.to_string())
}

fn write(
    path: &Path,
    partial: &Path,
    spec: VideoSpec,
    pictures: impl Iterator<Item = (Arc<[Option<Footage>]>, u64)>,
    stop: &AtomicBool,
) -> Result<(), MediaError> {
    let mux = make(muxer(path)?)?;
    let sink = make("filesink")?;
    sink.set_property("location", partial.to_string_lossy().as_ref());
    let source = gst_app::AppSrc::builder()
        .caps(&input_caps(spec, Codec::H264, false)?)
        .format(gst::Format::Time)
        .max_bytes(0)
        .build();
    let (factory, encoder) = video_encoder(spec)?;
    let mut chain = vec![source.clone().upcast(), make("videoconvert")?];
    chain.extend(plain_colors(factory, spec, false)?);
    chain.push(encoder);
    let pipeline = gst::Pipeline::new();
    pipeline.add_many([&mux, &sink]).map_err(|e| fail(&e))?;
    mux.link(&sink).map_err(|e| fail(&e))?;
    link_into(&pipeline, &chain, Some("h264parse"), &[mux])?;
    let playing = pipeline.set_state(gst::State::Playing);
    let written = playing
        .map_err(|e| fail(&e))
        .and_then(|_| feed(&pipeline, &source, spec, pictures, stop))
        .and_then(|()| wait_for_eos(&pipeline, FINISH_TIMEOUT));
    let _ = pipeline.set_state(gst::State::Null);
    written
}

fn feed(
    pipeline: &gst::Pipeline,
    source: &gst_app::AppSrc,
    spec: VideoSpec,
    pictures: impl Iterator<Item = (Arc<[Option<Footage>]>, u64)>,
    stop: &AtomicBool,
) -> Result<(), MediaError> {
    let bus = pipeline.bus().expect("pipelines have a bus");
    let time = |number: u64| {
        gst::ClockTime::SECOND
            .mul_div_floor(number * u64::from(spec.fps_den), u64::from(spec.fps_num))
    };
    let started = Instant::now();
    let mut shown = None;
    for (number, (angles, frame)) in (0..).zip(pictures) {
        while !footage::have(&angles, frame) && started.elapsed() < PATIENCE {
            thread::sleep(Duration::from_millis(5));
        }
        let shots = footage::find(&angles, frame);
        // Slow motion shows a picture several times.
        let mut buffer = match shown.take() {
            Some((last, buffer)) if last == shots => buffer,
            _ => {
                let picture = footage::compose(&shots, spec.width, spec.height);
                gst::Buffer::from_slice(picture.map_err(|e| fail(&e))?.rgba)
            }
        };
        shown = Some((shots, buffer.clone()));
        let stamped = buffer.make_mut();
        stamped.set_pts(time(number));
        stamped.set_duration(time(1));
        while source.property::<u64>("current-level-buffers") >= MAX_WAITING
            && !stop.load(Ordering::Relaxed)
        {
            if let Some(message) = bus.pop_filtered(&[gst::MessageType::Error])
                && let gst::MessageView::Error(e) = message.view()
            {
                return Err(fail(&e.error()));
            }
            thread::sleep(Duration::from_millis(2));
        }
        if stop.load(Ordering::Relaxed) {
            return Err(fail(&"stopped"));
        }
        source.push_buffer(buffer).map_err(|e| fail(&e))?;
    }
    source.end_of_stream().map_err(|e| fail(&e))?;
    Ok(())
}

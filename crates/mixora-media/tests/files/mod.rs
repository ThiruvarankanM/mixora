use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use gstreamer as gst;
use gstreamer::prelude::*;
use mixora_media::VideoSpec;

pub const SPEC: VideoSpec = VideoSpec {
    width: 320,
    height: 180,
    fps_num: 30,
    fps_den: 1,
};

pub fn out(name: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_file(&path);
    path
}

/// The media types in `path` and the timestamp of every decoded video frame.
pub fn decode(path: &Path) -> (Vec<String>, Vec<gst::ClockTime>) {
    let pipeline = gst::Pipeline::new();
    // Validate the encoded bitstream independently of hardware playback.
    // Headless macOS tests have no NSApplication to service GL decoder setup.
    let decode = gst::ElementFactory::make("uridecodebin")
        .property("force-sw-decoders", true)
        .property("uri", gst::glib::filename_to_uri(path, None).unwrap())
        .build()
        .unwrap();
    pipeline.add(&decode).unwrap();
    let found = Arc::new(Mutex::new(Vec::new()));
    let seen = found.clone();
    let frames = Arc::new(Mutex::new(Vec::new()));
    let decoded = frames.clone();
    let bin = pipeline.downgrade();
    decode.connect_pad_added(move |_, pad| {
        let bin = bin.upgrade().unwrap();
        let caps = pad.current_caps().unwrap();
        if caps.structure(0).unwrap().name() == "video/x-raw" {
            let decoded = decoded.clone();
            pad.add_probe(gst::PadProbeType::BUFFER, move |_, info| {
                decoded
                    .lock()
                    .unwrap()
                    .extend(info.buffer().and_then(|b| b.pts()));
                gst::PadProbeReturn::Ok
            });
        }
        seen.lock().unwrap().push(
            caps.structure(0)
                .unwrap()
                .name()
                .split('/')
                .next()
                .unwrap()
                .to_owned(),
        );
        let sink = gst::ElementFactory::make("fakesink").build().unwrap();
        bin.add(&sink).unwrap();
        sink.sync_state_with_parent().unwrap();
        pad.link(&sink.static_pad("sink").unwrap()).unwrap();
    });
    play(&pipeline);
    let message = pipeline.bus().unwrap().timed_pop_filtered(
        gst::ClockTime::from_seconds(10),
        &[gst::MessageType::Eos, gst::MessageType::Error],
    );
    pipeline.set_state(gst::State::Null).unwrap();
    assert!(
        matches!(
            message.as_deref().map(gst::MessageRef::view),
            Some(gst::MessageView::Eos(_))
        ),
        "{message:?}"
    );
    let mut found = found.lock().unwrap().clone();
    found.sort();
    let frames = frames.lock().unwrap().clone();
    (found, frames)
}

/// Plays once every track is connected, or a short file could end before its last one is.
pub fn play(pipeline: &gst::Pipeline) {
    let started = pipeline.set_state(gst::State::Paused);
    let (ready, ..) = pipeline.state(gst::ClockTime::from_seconds(10));
    if started.is_err() || ready.is_err() {
        let error = pipeline
            .bus()
            .unwrap()
            .pop_filtered(&[gst::MessageType::Error]);
        panic!("{error:?}");
    }
    pipeline.set_state(gst::State::Playing).unwrap();
}

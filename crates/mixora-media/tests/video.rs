#![cfg(feature = "gstreamer")]

use std::path::PathBuf;
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

use gstreamer as gst;
use gstreamer::prelude::*;
use mixora_media::{Frame, MediaError, VideoPlayer};

/// A one second, 10 fps, solid red 64x36 clip.
fn clip() -> &'static PathBuf {
    static CLIP: OnceLock<PathBuf> = OnceLock::new();
    CLIP.get_or_init(|| red("red.avi", 64, 36, "jpegenc ! avimux"))
}

/// Encodes a one second, 10 fps, solid red clip through `encode`, which ends in a muxer.
fn red(name: &str, width: u32, height: u32, encode: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    gst::init().unwrap();
    let pipeline = gst::parse::launch(&format!(
        "videotestsrc num-buffers=10 pattern=solid-color foreground-color=0xffff0000 \
         ! video/x-raw,width={width},height={height},framerate=10/1 ! videoconvert ! {encode} \
         ! filesink location=\"{}\"",
        // The pipeline parser reads backslashes as escapes.
        path.display().to_string().replace('\\', "/")
    ))
    .unwrap();
    pipeline.set_state(gst::State::Playing).unwrap();
    let bus = pipeline.bus().unwrap();
    let done = bus.timed_pop_filtered(
        gst::ClockTime::from_seconds(10),
        &[gst::MessageType::Eos, gst::MessageType::Error],
    );
    assert!(matches!(done.unwrap().view(), gst::MessageView::Eos(_)));
    pipeline.set_state(gst::State::Null).unwrap();
    path
}

fn assert_red(frame: &Frame) {
    let [r, g, b, a] = frame.rgba[..4] else {
        unreachable!()
    };
    assert!(
        r > 200 && g < 60 && b < 60 && a == 255,
        "{:?}",
        &frame.rgba[..4]
    );
}

fn next_frame(player: &VideoPlayer, within: Duration) -> Option<Frame> {
    let end = Instant::now() + within;
    while Instant::now() < end {
        if let Some(frame) = player.take_frame() {
            return Some(frame);
        }
        thread::sleep(Duration::from_millis(5));
    }
    None
}

#[test]
fn shows_the_first_frame_while_paused() {
    let player = VideoPlayer::open(clip(), None).unwrap();
    let frame = next_frame(&player, Duration::from_secs(5)).expect("first frame");
    assert_eq!((frame.width, frame.height), (64, 36));
    assert_red(&frame);
}

#[test]
fn plays_editing_and_modern_codecs() {
    gst::init().unwrap();
    let clips = [
        ("prores.mov", 64, 36, "avenc_prores_ks ! qtmux"),
        (
            "dnxhd.mxf",
            1280,
            720,
            "video/x-raw,format=Y42B ! avenc_dnxhd profile=dnxhr_lb ! mxfmux",
        ),
        ("hevc.mkv", 64, 36, "x265enc ! h265parse ! matroskamux"),
        ("av1.mkv", 64, 36, "av1enc ! av1parse ! matroskamux"),
    ];
    for (name, width, height, encode) in clips {
        let missing = encode
            .split(" ! ")
            .map(|e| e.split(' ').next().unwrap())
            .find(|e| !e.contains('/') && gst::ElementFactory::find(e).is_none());
        if let Some(element) = missing {
            eprintln!("skipping {name}: {element} is not installed");
            continue;
        }
        let player = VideoPlayer::open(&red(name, width, height, encode), None).unwrap();
        let frame = next_frame(&player, Duration::from_secs(5))
            .unwrap_or_else(|| panic!("{name} shows no frame"));
        assert_eq!((frame.width, frame.height), (width, height), "{name}");
        assert_red(&frame);
    }
}

#[test]
fn stops_at_the_end_unless_looping() {
    let player = VideoPlayer::open(clip(), None).unwrap();
    player.set_playing(true);
    thread::sleep(Duration::from_millis(1600));
    while player.take_frame().is_some() {}
    assert!(next_frame(&player, Duration::from_millis(400)).is_none());

    player.seek(Duration::ZERO);
    assert!(
        next_frame(&player, Duration::from_secs(2)).is_some(),
        "seek restarts"
    );

    player.set_looping(true);
    thread::sleep(Duration::from_millis(1600));
    assert!(
        next_frame(&player, Duration::from_millis(400)).is_some(),
        "loops"
    );
    assert_eq!(player.error(), None);
}

#[test]
fn missing_files_fail_to_open() {
    let result = VideoPlayer::open(&PathBuf::from("does/not/exist.mp4"), None);
    assert!(matches!(result, Err(MediaError::Io { .. })), "{result:?}");
}

#[test]
fn undecodable_files_report_an_error() {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("garbage.mp4");
    std::fs::write(&path, b"not a video").unwrap();
    let player = match VideoPlayer::open(&path, None) {
        Err(MediaError::Video { .. }) => return,
        result => result.unwrap(),
    };
    let end = Instant::now() + Duration::from_secs(5);
    while player.error().is_none() && Instant::now() < end {
        thread::sleep(Duration::from_millis(10));
    }
    assert!(player.error().is_some());
}

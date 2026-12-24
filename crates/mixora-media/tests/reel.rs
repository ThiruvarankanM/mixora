#![cfg(feature = "gstreamer")]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use mixora_media::{Footage, FootageRecorder, VideoSpec, write_reel};

const SPEC: VideoSpec = VideoSpec {
    width: 320,
    height: 180,
    fps_num: 30,
    fps_den: 1,
};
const RED: [u8; 4] = [220, 20, 20, 255];
const GREEN: [u8; 4] = [20, 200, 40, 255];
const BLUE: [u8; 4] = [30, 30, 210, 255];
const BLACK: [u8; 4] = [0, 0, 0, 255];

fn folder(name: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("reel-{name}"));
    let _ = std::fs::remove_dir_all(&folder);
    folder
}

/// Ten pictures of each colour.
fn record(folder: &Path, camera: usize, colors: &[[u8; 4]]) -> Footage {
    let recorder = FootageRecorder::create(folder, camera, SPEC).unwrap();
    for (frame, color) in (0..).zip(colors.iter().flat_map(|color| [color; 10])) {
        while !recorder.has_room() {
            std::thread::sleep(Duration::from_millis(1));
        }
        recorder.push(frame, color.repeat((SPEC.width * SPEC.height) as usize));
    }
    let footage = recorder.footage();
    recorder.finish().join().unwrap().unwrap();
    footage
}

/// When each picture is shown and its colours at a quarter and three quarters of its width.
fn pictures(path: &Path) -> Vec<(gst::ClockTime, [[u8; 4]; 2])> {
    gst::init().unwrap();
    let uri = gst::glib::filename_to_uri(path, None).unwrap();
    let pipeline = gst::parse::launch(&format!(
        "uridecodebin uri=\"{uri}\" force-sw-decoders=true ! videoconvert \
         ! video/x-raw,format=RGBA ! appsink name=out sync=false"
    ));
    let pipeline = pipeline.unwrap().downcast::<gst::Pipeline>().unwrap();
    let out = pipeline.by_name("out").unwrap();
    let out = out.downcast::<gst_app::AppSink>().unwrap();
    pipeline.set_state(gst::State::Playing).unwrap();
    let mut found = Vec::new();
    while let Some(sample) = out.try_pull_sample(gst::ClockTime::from_seconds(20)) {
        let buffer = sample.buffer().unwrap();
        let pixels = buffer.map_readable().unwrap();
        let at = |x: u32| {
            let start = ((SPEC.height / 2 * SPEC.width + x) * 4) as usize;
            pixels[start..start + 4].try_into().unwrap()
        };
        let sides = [at(SPEC.width / 4), at(SPEC.width * 3 / 4)];
        found.push((buffer.pts().unwrap(), sides));
    }
    assert!(out.is_eos(), "the file could not be read to its end");
    pipeline.set_state(gst::State::Null).unwrap();
    found
}

fn near(found: [u8; 4], expected: [u8; 4]) -> bool {
    found.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 25)
}

#[test]
fn moments_follow_each_other_in_one_file() {
    let folder = folder("order");
    let first: Arc<[_]> = [Some(record(&folder, 1, &[RED, GREEN]))].into();
    let second = record(&folder, 2, &[BLUE]);
    let both: Arc<[_]> = [first[0].clone(), Some(second)].into();
    // Green backwards, red in slow motion, then both cameras.
    let shots = [
        (&first, (10..20).rev().collect::<Vec<_>>()),
        (&first, vec![0, 0, 1, 1, 2, 2, 3, 3, 4, 4]),
        (&both, (0..10).collect()),
    ];
    let shots = shots
        .into_iter()
        .flat_map(|(angles, frames)| frames.into_iter().map(move |frame| (angles.clone(), frame)));
    for name in ["reel.mp4", "reel.mov", "reel.mkv"] {
        let path = folder.join(name);
        write_reel(&path, SPEC, shots.clone(), &AtomicBool::new(false)).unwrap();
        let found = pictures(&path);
        assert_eq!(found.len(), 30, "{name}");
        for (number, (time, sides)) in (0..).zip(&found) {
            let expected = match number / 10 {
                0 => [GREEN, GREEN],
                1 => [RED, RED],
                _ => [RED, BLUE],
            };
            let right = sides.iter().zip(expected).all(|(&a, b)| near(a, b));
            assert!(right, "{name} {number}: {sides:?} instead of {expected:?}");
            let millis = time.mseconds() - found[0].0.mseconds();
            assert!(millis.abs_diff(number * 1000 / 30) <= 1, "{number}: {time}");
        }
    }
}

#[test]
fn a_reel_that_fails_or_is_stopped_leaves_no_file() {
    let folder = folder("none");
    let angles: Arc<[_]> = [Some(record(&folder, 1, &[BLACK]))].into();
    let before = std::fs::read_dir(&folder).unwrap().count();
    let path = folder.join("reel.mp4");
    let stop = AtomicBool::new(false);
    let endless = (0..).map(|frame| {
        stop.store(frame == 100, Ordering::Relaxed);
        (angles.clone(), 0)
    });
    assert!(write_reel(&path, SPEC, endless, &stop).is_err());

    let go = AtomicBool::new(false);
    let one = || std::iter::once((angles.clone(), 0));
    let nowhere = folder.join("missing").join("reel.mp4");
    assert!(write_reel(&nowhere, SPEC, one(), &go).is_err());
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), before);

    std::fs::remove_file(folder.join("camera-1.mjpeg")).unwrap();
    let lost = write_reel(&path, SPEC, one(), &go).unwrap_err();
    assert!(lost.to_string().contains("camera-1.mjpeg"), "{lost}");
    assert!(!path.exists());
}

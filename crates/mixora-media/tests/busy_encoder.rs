//! Alone in its file, because other tests would keep the same encoder busy.
#![cfg(feature = "gstreamer")]

mod files;

use std::thread;
use std::time::{Duration, Instant};

use files::{SPEC, decode, out};
use mixora_media::{Codec, Encoder};

#[test]
fn a_saturated_encoder_reports_every_frame_missing_from_the_file() {
    let path = out("saturated.mov");
    let encoder = Encoder::record(&path, SPEC, Codec::H264, None).unwrap();
    let frame = vec![128_u8; (SPEC.width * SPEC.height * 4) as usize];
    let paced = |count| {
        for _ in 0..count {
            encoder.push_frame(frame.clone());
            thread::sleep(Duration::from_millis(33));
        }
    };
    paced(10);
    let before = encoder.stats().skipped;
    thread::sleep(Duration::from_secs(1));
    let start = Instant::now().checked_sub(Duration::from_secs(1)).unwrap();
    for index in 0..200 {
        encoder.push_captured_frame(frame.clone(), start + index * Duration::from_millis(5));
    }
    thread::sleep(Duration::from_millis(500));
    paced(10);
    thread::sleep(Duration::from_millis(500));
    let stats = encoder.stats();
    assert_eq!(encoder.error(), None);
    encoder.finish().join().unwrap().unwrap();

    assert_eq!(stats.submitted, 220);
    assert!(stats.skipped > before, "{stats:?}");
    let (_, frames) = decode(&path);
    assert_eq!(frames.len() as u64, stats.submitted - stats.skipped);
    assert!(frames.is_sorted_by(|a, b| a < b), "{frames:?}");
}

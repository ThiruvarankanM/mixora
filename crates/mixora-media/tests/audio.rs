#![cfg(feature = "gstreamer")]

use std::path::PathBuf;
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

use gstreamer as gst;
use gstreamer::prelude::*;
use mixora_media::{AudioMixer, Level, VideoPlayer};

/// A ten second sine tone.
fn tone() -> &'static PathBuf {
    static TONE: OnceLock<PathBuf> = OnceLock::new();
    TONE.get_or_init(|| {
        let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("tone.wav");
        gst::init().unwrap();
        let pipeline = gst::parse::launch(&format!(
            "audiotestsrc num-buffers=480 samplesperbuffer=1000 ! audio/x-raw,rate=48000,channels=2 \
             ! wavenc ! filesink location=\"{}\"",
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
    })
}

fn wait_for(within: Duration, mut done: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + within;
    while Instant::now() < end {
        if done() {
            return true;
        }
        thread::sleep(Duration::from_millis(20));
    }
    false
}

const LOUD: f32 = -20.0;

#[test]
fn playing_input_moves_its_meter_and_the_master() {
    let mixer = AudioMixer::new(false).unwrap();
    // Silent video inputs can have mixer strips that never supply an audio buffer.
    let _idle: Vec<_> = (2..=5).map(|id| mixer.add(id).unwrap()).collect();
    let player = VideoPlayer::open(tone(), Some(mixer.add(1).unwrap())).unwrap();
    thread::sleep(Duration::from_millis(300));
    assert_eq!(mixer.level(1), Level::SILENT, "paused inputs are silent");

    player.set_playing(true);
    assert!(
        wait_for(Duration::from_secs(3), || mixer.level(1).peak_db > LOUD
            && mixer.master_level().peak_db > LOUD),
        "{:?} {:?}",
        mixer.level(1),
        mixer.master_level()
    );

    mixer.set_gain(1, 0.0);
    assert!(
        wait_for(Duration::from_secs(2), || mixer.level(1).peak_db
            <= Level::FLOOR_DB),
        "{:?}",
        mixer.level(1)
    );

    mixer.remove(1);
    assert_eq!(mixer.level(1), Level::SILENT);
    assert_eq!(player.error(), None);
}

#[test]
fn unknown_audio_devices_fail_to_open() {
    let mixer = AudioMixer::new(false).unwrap();
    let result = VideoPlayer::audio_device("no device has this name", mixer.add(1).unwrap());
    assert!(result.is_err());
}

#[test]
fn delay_moves_audio_later_and_back() {
    let mixer = AudioMixer::new(false).unwrap();
    let feed = mixer.add(1).unwrap();
    mixer.set_delay(1, 800);
    let player = VideoPlayer::open(tone(), Some(feed)).unwrap();
    thread::sleep(Duration::from_millis(300));
    let started = Instant::now();
    player.set_playing(true);
    assert!(wait_for(Duration::from_secs(3), || mixer.level(1).peak_db > LOUD));
    let heard = Instant::now();
    assert!(wait_for(Duration::from_secs(3), || {
        mixer.master_level().peak_db > LOUD
    }));
    // A stalled machine can notice the input late, so the shortest delay counts from play.
    let (lag, total) = (heard.elapsed(), started.elapsed());
    assert!(
        total >= Duration::from_millis(600) && lag < Duration::from_millis(1100),
        "{lag:?} {total:?}"
    );
    // The delayed tone must be whole, not a stream of gaps.
    for _ in 0..20 {
        thread::sleep(Duration::from_millis(50));
        assert!(mixer.master_level().peak_db > LOUD);
    }

    mixer.set_delay(1, 0);
    thread::sleep(Duration::from_millis(500));
    mixer.set_gain(1, 0.0);
    let muted = Instant::now();
    assert!(wait_for(Duration::from_secs(2), || {
        mixer.master_level().peak_db <= Level::FLOOR_DB
    }));
    assert!(
        muted.elapsed() < Duration::from_millis(500),
        "{:?}",
        muted.elapsed()
    );
}

#![cfg(feature = "gstreamer")]

use std::path::PathBuf;
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

use gstreamer as gst;
use gstreamer::prelude::*;
use mixora_media::{AudioMixer, Level, SoundDevice, VideoPlayer};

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

/// Listens for a second. A stalled machine may cause one or two gaps, but not a stream of them.
fn assert_whole(level: impl Fn() -> Level) {
    let heard: Vec<_> = (0..20)
        .map(|_| {
            thread::sleep(Duration::from_millis(50));
            level().peak_db
        })
        .collect();
    let gaps = heard.iter().filter(|&&peak| peak <= LOUD).count();
    assert!(gaps <= 2, "{heard:?}");
}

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
    let result = VideoPlayer::audio_device(
        &SoundDevice::named("no device has this name"),
        mixer.add(1).unwrap(),
    );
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
    assert_whole(|| mixer.master_level());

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

const MASTER: u32 = AudioMixer::MASTER;
const A: u32 = 1;
const B: u32 = 2;

fn silent(level: Level) -> bool {
    level.peak_db <= Level::FLOOR_DB
}

#[test]
fn an_input_is_heard_only_on_its_buses() {
    let mixer = AudioMixer::new(false).unwrap();
    let player = VideoPlayer::open(tone(), Some(mixer.add(1).unwrap())).unwrap();
    let quiet = mixer.add(2).unwrap();
    mixer.set_buses(1, 1 << A);
    mixer.set_buses(2, 1 << MASTER | 1 << B);
    player.set_playing(true);
    assert!(wait_for(Duration::from_secs(3), || {
        mixer.bus_level(A).peak_db > LOUD
    }));
    // The copy must be whole, not a stream of gaps.
    assert_whole(|| {
        assert!(silent(mixer.master_level()) && silent(mixer.bus_level(B)));
        mixer.bus_level(A)
    });

    mixer.set_buses(1, 1 << MASTER | 1 << B);
    assert!(wait_for(Duration::from_secs(3), || {
        silent(mixer.bus_level(A))
            && mixer.master_level().peak_db > LOUD
            && mixer.bus_level(B).peak_db > LOUD
    }));
    drop(quiet);
}

#[test]
fn a_bus_fader_leaves_the_other_buses_alone() {
    let mixer = AudioMixer::new(false).unwrap();
    let player = VideoPlayer::open(tone(), Some(mixer.add(1).unwrap())).unwrap();
    mixer.set_bus_gain(A, 0.1);
    mixer.set_buses(1, 1 << MASTER | 1 << A);
    player.set_playing(true);
    let twenty_down = |low: f32, high: f32| (high - low - 20.0).abs() < 2.0;
    assert!(
        wait_for(Duration::from_secs(3), || {
            mixer.master_level().peak_db > LOUD
                && twenty_down(mixer.bus_level(A).peak_db, mixer.master_level().peak_db)
        }),
        "{:?} {:?}",
        mixer.bus_level(A),
        mixer.master_level()
    );
    mixer.set_bus_gain(A, 1.0);
    mixer.set_bus_gain(MASTER, 0.0);
    assert!(wait_for(Duration::from_secs(3), || {
        silent(mixer.master_level()) && mixer.bus_level(A).peak_db > LOUD
    }));
}

#[test]
fn an_input_opened_again_stays_on_its_buses() {
    let mixer = AudioMixer::new(false).unwrap();
    mixer.set_buses(1, 1 << A);
    let first = VideoPlayer::open(tone(), Some(mixer.add(1).unwrap())).unwrap();
    first.set_playing(true);
    assert!(wait_for(Duration::from_secs(3), || {
        mixer.bus_level(A).peak_db > LOUD
    }));
    drop(first);
    let feed = mixer.add(1).unwrap();
    assert!(wait_for(Duration::from_secs(3), || {
        silent(mixer.bus_level(A))
    }));
    let second = VideoPlayer::open(tone(), Some(feed)).unwrap();
    second.set_playing(true);
    assert!(wait_for(Duration::from_secs(3), || {
        mixer.bus_level(A).peak_db > LOUD
    }));
}

#[test]
fn a_missing_sound_device_is_reported_and_the_mix_carries_on() {
    let mixer = AudioMixer::new(true).unwrap();
    mixer.set_device(MASTER, Some(SoundDevice::named("no device has this name")));
    let player = VideoPlayer::open(tone(), Some(mixer.add(1).unwrap())).unwrap();
    player.set_playing(true);
    assert!(wait_for(Duration::from_secs(5), || {
        mixer.device_errors().contains_key(&MASTER) && mixer.master_level().peak_db > LOUD
    }));
    mixer.set_device(MASTER, None);
    assert!(wait_for(Duration::from_secs(5), || {
        mixer.device_errors().is_empty()
    }));
    assert!(mixer.master_level().peak_db > LOUD);
}

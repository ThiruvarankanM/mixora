#![cfg(feature = "gstreamer")]

use std::thread;
use std::time::{Duration, Instant};

use mixora_media::{AudioMixer, OmtOutput, Sound, VideoPlayer, VideoSpec};
use mixora_omt::{Outgoing, Reach, Sender, Tally};

const RATE: u32 = 48_000;

/// Sends a red picture and a loud square wave until `done`.
fn send_until(what: &str, sender: &Sender, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    let wave: Vec<f32> = (0..RATE / 25)
        .flat_map(|i| [if i / 50 % 2 == 0 { 0.5 } else { -0.5 }; 2])
        .collect();
    let mut at = Duration::ZERO;
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(20), "{what}");
        sender.show(Outgoing {
            width: 64,
            height: 48,
            rate: (25, 1),
            at,
            rgba: Box::new([230, 20, 20, 255].repeat(64 * 48)),
        });
        sender.play(at, RATE, 2, &wave);
        at += Duration::from_millis(40);
        thread::sleep(at.saturating_sub(start.elapsed()));
    }
}

#[test]
fn a_source_is_seen_and_heard_and_knows_where_it_is_shown() {
    let sender = Sender::open("Camera", Reach::ThisComputer).unwrap();
    let mixer = AudioMixer::new(false).unwrap();
    let url = format!("OMT://127.0.0.1:{}", sender.port());
    let player = VideoPlayer::stream(&url, Some(mixer.add(1).unwrap())).unwrap();
    let mut frame = None;
    send_until("no picture", &sender, || {
        frame = player.take_frame().or(frame.take());
        frame.is_some()
    });
    let frame = frame.unwrap();
    assert_eq!((frame.width, frame.height), (64, 48));
    let [r, g, b, a] = frame.rgba[..4] else {
        unreachable!()
    };
    assert!(r > 200 && g < 60 && b < 60 && a == 255, "{r} {g} {b} {a}");
    send_until("no sound", &sender, || mixer.level(1).peak_db > -10.0);

    player.set_tally(false, true);
    let program = Tally {
        preview: false,
        program: true,
    };
    send_until("no tally", &sender, || sender.tally() == program);
    assert_eq!(player.error(), None);

    drop(sender);
    let start = Instant::now();
    while player.error().is_none() {
        assert!(start.elapsed() < Duration::from_secs(20), "not missed");
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_program_that_connects_gets_the_picture_and_the_mix() {
    let camera = Sender::open("Camera", Reach::ThisComputer).unwrap();
    let mixer = AudioMixer::new(false).unwrap();
    let url = |port| format!("omt://127.0.0.1:{port}");
    let sound = Some(mixer.add(1).unwrap());
    let _player = VideoPlayer::stream(&url(camera.port()), sound).unwrap();
    let output = OmtOutput::open("Program", Some((&mixer, Sound::Bus(0))), false).unwrap();
    assert!(!output.is_watched());

    let theirs = AudioMixer::new(false).unwrap();
    let sound = Some(theirs.add(1).unwrap());
    let viewer = VideoPlayer::stream(&url(output.stats().port), sound).unwrap();
    let spec = VideoSpec {
        width: 64,
        height: 32,
        fps_num: 25,
        fps_den: 1,
    };
    let mut frame = None;
    send_until("no picture", &camera, || {
        output.show([20, 20, 230, 255].repeat(64 * 32), spec, Instant::now());
        frame = viewer.take_frame().or(frame.take());
        frame.is_some()
    });
    let frame = frame.unwrap();
    assert_eq!((frame.width, frame.height), (64, 32));
    assert!(frame.rgba[0] < 60 && frame.rgba[2] > 200);
    send_until("no sound", &camera, || theirs.level(1).peak_db > -10.0);

    viewer.set_tally(true, false);
    send_until("no tally", &camera, || output.stats().preview);
    let stats = output.stats();
    assert_eq!((stats.viewers, stats.program), (1, false));
}

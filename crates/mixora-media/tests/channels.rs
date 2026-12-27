//! Run by scripts/check-channels.sh, which starts a sound server with a device of eight channels.
#![cfg(all(target_os = "linux", feature = "gstreamer"))]

use std::io::{Read, Write};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::Duration;

use mixora_media::{AudioFeed, AudioMixer, SoundDevice, VideoPlayer};

const RATE: usize = 48_000;
const CHANNELS: usize = 8;
const MAP: &str = "--channel-map=aux0,aux1,aux2,aux3,aux4,aux5,aux6,aux7";

fn device(name: &str, channels: &[u8]) -> SoundDevice {
    SoundDevice {
        name: name.into(),
        channels: channels.to_vec(),
    }
}

/// The server's own tool, playing or recording all channels of the device as they are.
fn pacat(way: &str, device: &str) -> Child {
    Command::new("pacat")
        .args([way, "--device", device, "--raw", "--format=float32le"])
        .args(["--rate=48000", "--channels=8", MAP])
        .args(["--no-remap", "--no-remix", "--latency-msec=50"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap()
}

/// Which channels of the device carry sound during two seconds.
fn heard() -> Vec<usize> {
    let mut recorder = pacat("--record", "eight.monitor");
    let mut sound = vec![0; 2 * RATE * CHANNELS * 4];
    recorder
        .stdout
        .take()
        .unwrap()
        .read_exact(&mut sound)
        .unwrap();
    recorder.kill().unwrap();
    recorder.wait().unwrap();
    let mut peaks = [0_f32; CHANNELS];
    for (i, sample) in sound.as_chunks::<4>().0.iter().enumerate() {
        let peak = &mut peaks[i % CHANNELS];
        *peak = peak.max(f32::from_le_bytes(*sample).abs());
    }
    (1..=CHANNELS).filter(|c| peaks[c - 1] > 0.05).collect()
}

/// Plays a square wave on one channel until it is killed.
fn play_on(channel: usize) -> Child {
    let mut player = pacat("--playback", "eight");
    let mut input = player.stdin.take().unwrap();
    let frame = |i: usize| {
        let mut frame = [0_f32; CHANNELS];
        frame[channel - 1] = if (i / 50).is_multiple_of(2) {
            0.5
        } else {
            -0.5
        };
        frame.map(f32::to_le_bytes)
    };
    let second = (0..RATE).flat_map(frame).flatten().collect::<Vec<_>>();
    thread::spawn(move || while input.write_all(&second).is_ok() {});
    player
}

fn tone(feed: AudioFeed) -> VideoPlayer {
    let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("channels.wav");
    let half = u32::try_from(20 * RATE * 2 * 2).unwrap();
    let mut wav = Vec::new();
    wav.extend(b"RIFF");
    wav.extend((36 + half).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16_u32.to_le_bytes());
    wav.extend([1, 0, 2, 0]);
    wav.extend(48_000_u32.to_le_bytes());
    wav.extend(192_000_u32.to_le_bytes());
    wav.extend([4, 0, 16, 0]);
    wav.extend(b"data");
    wav.extend(half.to_le_bytes());
    for i in 0..20 * RATE * 2 {
        let sample = if (i / 100).is_multiple_of(2) {
            12_000_i16
        } else {
            -12_000
        };
        wav.extend(sample.to_le_bytes());
    }
    std::fs::write(&path, wav).unwrap();
    VideoPlayer::open(&path, Some(feed)).unwrap()
}

// One test, because every part uses the same device.
#[test]
#[ignore = "needs the sound server of scripts/check-channels.sh"]
fn sound_uses_only_the_picked_channels() {
    let mixer = AudioMixer::new(true).unwrap();
    mixer.set_device(AudioMixer::MASTER, None);
    let player = tone(mixer.add(1).unwrap());
    player.set_playing(true);
    for picked in [&[3, 4][..], &[8, 1], &[6]] {
        mixer.set_device(AudioMixer::MASTER, Some(device("Eight", picked)));
        thread::sleep(Duration::from_secs(1));
        assert_eq!(mixer.device_errors(), [].into());
        let mut expected = picked.iter().map(|&c| usize::from(c)).collect::<Vec<_>>();
        expected.sort_unstable();
        assert_eq!(heard(), expected);
    }
    mixer.set_device(AudioMixer::MASTER, Some(device("Eight", &[9])));
    thread::sleep(Duration::from_secs(1));
    let errors = mixer.device_errors();
    assert!(errors[&0].contains("no channel 9"), "{errors:?}");
    mixer.set_device(AudioMixer::MASTER, None);
    drop(player);
    thread::sleep(Duration::from_secs(1));
    assert_eq!(heard(), Vec::<usize>::new());

    let mut source = play_on(5);
    for (id, picked, loud) in [(2, &[5][..], true), (3, &[4, 5], true), (4, &[4, 6], false)] {
        let feed = mixer.add(id).unwrap();
        let player = VideoPlayer::audio_device(&device("Monitor of Eight", picked), feed).unwrap();
        thread::sleep(Duration::from_secs(1));
        assert_eq!(player.error(), None);
        let level = mixer.level(id).peak_db;
        assert_eq!(level > -20.0, loud, "{picked:?} {level}");
        assert!(loud || level < -80.0, "{picked:?} {level}");
    }
    source.kill().unwrap();
    source.wait().unwrap();
}

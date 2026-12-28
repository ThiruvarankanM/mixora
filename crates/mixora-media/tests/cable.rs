//! Needs a virtual sound cable: what is played into it comes back as a microphone.
#![cfg(feature = "gstreamer")]

use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use mixora_media::{AudioMixer, SoundDevice, SoundPort, VideoPlayer, audio_devices, audio_outputs};

fn cable(ports: &[SoundPort]) -> &SoundPort {
    let name = std::env::var("MIXORA_CABLE").unwrap();
    let cable = ports.iter().find(|p| p.name.contains(&name));
    cable.unwrap_or_else(|| panic!("no {name} in {ports:?}"))
}

fn device(port: &SoundPort, channels: &[u8]) -> SoundDevice {
    SoundDevice {
        name: port.name.clone(),
        channels: channels.to_vec(),
    }
}

/// Whether the microphone gets loud within a few seconds.
fn hears(port: &SoundPort, channels: &[u8]) -> bool {
    let mixer = AudioMixer::new(false).unwrap();
    let microphone = VideoPlayer::audio_device(&device(port, channels), mixer.add(1).unwrap());
    let microphone = microphone.unwrap();
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(4) {
        thread::sleep(Duration::from_millis(50));
        assert_eq!(microphone.error(), None);
        if mixer.level(1).peak_db > -30.0 {
            return true;
        }
    }
    assert!(microphone.is_delivering(), "not even silence arrived");
    false
}

// One test, because every part uses the same cable.
#[test]
#[ignore = "needs a virtual sound cable named by MIXORA_CABLE"]
fn what_is_played_on_a_device_is_heard_from_it() {
    let (outputs, inputs) = (audio_outputs(), audio_devices());
    println!("plays on {outputs:?}\nhears from {inputs:?}");
    let (output, input) = (cable(&outputs), cable(&inputs));
    let mixer = AudioMixer::new(true).unwrap();
    let tone = Path::new(env!("CARGO_MANIFEST_DIR"));
    let tone = tone.join("../mixora-engine/tests/fixtures/tone.wav");
    let tone = VideoPlayer::open(&tone, Some(mixer.add(1).unwrap())).unwrap();
    tone.set_looping(true);
    tone.set_playing(true);

    mixer.set_device(AudioMixer::MASTER, Some(device(output, &[])));
    assert!(hears(input, &[]), "{:?}", mixer.device_errors());
    let [one, other]: [&[u8]; 2] = match output.channels {
        Some(6..) => [&[3, 4], &[6, 5]],
        _ => [&[1], &[2]],
    };
    for (played, silent) in [(one, other), (other, one)] {
        mixer.set_device(AudioMixer::MASTER, Some(device(output, played)));
        assert!(hears(input, played), "{:?}", mixer.device_errors());
        assert!(!hears(input, silent), "{played:?} is heard on {silent:?}");
    }
    mixer.set_device(AudioMixer::MASTER, None);
    assert!(!hears(input, &[]));
    assert_eq!(mixer.device_errors(), [].into());
}

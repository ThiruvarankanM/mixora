//! Plugs a virtual pad into the MIDI system of this computer. Windows has no virtual ones.
#![cfg(unix)]

use std::sync::mpsc;
use std::time::{Duration, Instant};

use midir::ext::{VirtualInput, VirtualOutput};
use midir::{MidiInput, MidiOutput};
use mixora_control::{Midi, MidiMap};
use mixora_core::{Action, InputId, InputSource, Rgba};

mod common;

fn within(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(20), "no {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pad_plugged_in_later_switches_and_lights_up() {
    let Ok(pad) = MidiOutput::new("Pad") else {
        assert!(
            std::env::var_os("CI").is_none() || std::env::var_os("MIXORA_NO_MIDI").is_some(),
            "tests must not be skipped in CI"
        );
        eprintln!("skipping MIDI test: this computer has no MIDI system");
        return;
    };
    let Some((engine, _)) = common::start().await else {
        return;
    };
    let show = engine.controller();
    for name in ["One", "Two"] {
        let source = InputSource::Color { color: Rgba::BLACK };
        let name = name.into();
        show.apply(Action::AddInput { name, source }).unwrap();
    }
    let name = format!("Test pad {}", std::process::id());
    let map = serde_json::json!([
        {"device": name, "note": 36, "action": {"action": "set_program", "input": 2}},
        {"device": name, "control": 7, "fader": {"input": 1}},
    ]);
    let map = MidiMap::parse(&map.to_string()).unwrap();
    let midi = Midi::start(map, engine.controller()).unwrap();

    let (lit, lights) = mpsc::channel();
    let lamp = MidiInput::new("Pad").unwrap();
    let receive = move |_, bytes: &[u8], (): &mut ()| {
        let _ = lit.send(bytes.to_vec());
    };
    let lamp = lamp.create_virtual(&name, receive, ()).unwrap();
    let mut pad = pad.create_virtual(&name).unwrap();
    let connected = || midi.status().devices.iter().any(|d| d.contains(&name));
    within("new pad", connected);

    pad.send(&[0x90, 36, 100]).unwrap();
    within("switch", || {
        show.show().unwrap().program() == Some(InputId(2))
    });
    within("light", || lights.try_iter().any(|m| m == [0x90, 36, 127]));
    for level in 0..=64 {
        pad.send(&[0xB0, 7, level]).unwrap();
    }
    within("fader", || {
        let show = show.show().unwrap();
        (show.input(InputId(1)).unwrap().audio.gain_db + 23.8).abs() < 0.2
    });
    within("name of the fader", || {
        let last = midi.status().last;
        last.is_some_and(|l| l.ends_with("control 7 on channel 1, at 50%"))
    });

    pad.close();
    lamp.close();
    within("unplugging", || !connected());
}

use mixora_control::{Midi, MidiMap};

mod common;

#[tokio::test(flavor = "multi_thread")]
async fn midi_runs_without_a_controller_plugged_in() {
    let Some((engine, _)) = common::start().await else {
        return;
    };
    match Midi::start(MidiMap::default(), engine.controller()) {
        Ok(midi) => assert!(midi.status().last.is_none()),
        Err(e) => assert!(
            std::env::var_os("CI").is_none() || std::env::var_os("MIXORA_NO_MIDI").is_some(),
            "{e}"
        ),
    }
}

use std::collections::BTreeMap;

use mixora_core::{AudioBus, Show, Tally};

use super::functions::mixes;
use super::state::{gain, playback};

/// Overlay channels that report their state.
const CHANNELS: usize = 8;

/// The state of every light a controller can show, by name and input number.
pub(super) type Acts = BTreeMap<(String, Option<usize>), String>;

pub(super) fn acts(show: &Show) -> Acts {
    let mut acts = Acts::new();
    let bit = |on: bool| u8::from(on).to_string();
    for (input, n) in show.inputs().iter().zip(1..) {
        let audio = &input.audio;
        let buses = show.buses_of(input);
        let mut set = |name: &str, value| acts.insert((name.to_owned(), Some(n)), value);
        set("Input", bit(show.program() == Some(input.id)));
        set("InputPreview", bit(show.preview() == Some(input.id)));
        let playing = playback(&input.source).is_none_or(|p| p.playing);
        set("InputPlaying", bit(playing));
        set("InputVolume", amplitude(audio.gain_db));
        set("InputAudio", bit(!audio.muted));
        set("InputAudioAuto", bit(audio.follow_video));
        set("InputSolo", bit(audio.solo));
        for ((_, mix), number) in mixes(show).zip(2..) {
            let on = [("InputMix", mix.program), ("InputPreviewMix", mix.preview)];
            for (name, shown) in on {
                set(&format!("{name}{number}"), bit(shown == Some(input.id)));
            }
        }
        for bus in AudioBus::ALL {
            let on = bit(buses.contains(bus));
            set(&format!("Input{}Audio", bus_name(bus)), on);
        }
        for channel in 1..=CHANNELS {
            let shown = show.overlays().get(channel - 1).copied().flatten();
            set(&format!("Overlay{channel}"), bit(shown == Some(input.id)));
        }
    }
    let mut set = |name: &str, value| acts.insert((name.to_owned(), None), value);
    for bus in AudioBus::ALL {
        let settings = show.bus(bus);
        let name = bus_name(bus);
        set(&format!("{name}Volume"), amplitude(settings.gain_db));
        set(&format!("{name}Audio"), bit(!settings.muted));
        if bus != AudioBus::Master {
            set(&format!("{name}Solo"), bit(false));
        }
    }
    let outputs = show.outputs();
    set("Recording", bit(outputs.recording.is_some()));
    set("Streaming", bit(!outputs.streaming.is_empty()));
    set("MultiCorder", bit(!outputs.inputs.is_empty()));
    for name in ["FadeToBlack", "External", "Fullscreen"] {
        set(name, bit(false));
    }
    acts
}

fn bus_name(bus: AudioBus) -> String {
    match bus {
        AudioBus::Master => "Master".into(),
        bus => format!("Bus{}", bus.name()),
    }
}

fn amplitude(gain_db: f32) -> String {
    gain(gain_db).min(1.0).to_string()
}

pub(super) fn line((name, input): &(String, Option<usize>), value: &str) -> String {
    match input {
        Some(n) => format!("ACTS OK {name} {n} {value}\r\n"),
        None => format!("ACTS OK {name} {value}\r\n"),
    }
}

/// Answers `ACTS InputVolume 2`.
pub(super) fn answer(show: &Show, query: &str) -> String {
    let mut words = query.split_whitespace();
    let name = words.next().unwrap_or_default();
    let input = words.next().and_then(|n| n.parse().ok());
    let acts = acts(show);
    let mut named = acts
        .iter()
        .filter(|((n, _), _)| n.eq_ignore_ascii_case(name))
        .peekable();
    if named.peek().is_none() {
        return "ACTS ER Unknown Activator\r\n".into();
    }
    named
        .find(|((_, n), _)| *n == input || n.is_none())
        .map_or("ACTS ER No Input\r\n".into(), |(k, v)| line(k, v))
}

/// One digit per input: 0 is off, 1 on program and 2 in preview.
pub(super) fn tally(show: &Show) -> String {
    let tallies = show.tallies();
    let digits = show.inputs().iter().map(|i| match tallies.of(i.id) {
        Some(Tally::Program) => '1',
        Some(Tally::Preview) => '2',
        None => '0',
    });
    format!("TALLY OK {}\r\n", digits.collect::<String>())
}

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{ActionError, AudioChannel, Event, Input, InputId, Show};

/// A separate mix of the inputs. Every input is on the master bus unless told otherwise.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum AudioBus {
    #[default]
    Master,
    A,
    B,
    C,
    D,
    E,
    F,
    G,
}

impl AudioBus {
    pub const ALL: [Self; 8] = [
        Self::Master,
        Self::A,
        Self::B,
        Self::C,
        Self::D,
        Self::E,
        Self::F,
        Self::G,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Master => "Master",
            Self::A => "A",
            Self::B => "B",
            Self::C => "C",
            Self::D => "D",
            Self::E => "E",
            Self::F => "F",
            Self::G => "G",
        }
    }
}

/// Some of the buses, written as a list such as `["master", "a"]`. One name is read as well.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "OneOrMore", into = "Vec<AudioBus>")]
pub struct BusSet(u8);

#[derive(Deserialize)]
#[serde(untagged)]
enum OneOrMore {
    One(AudioBus),
    More(Vec<AudioBus>),
}

impl BusSet {
    pub const NONE: Self = Self(0);
    pub const MASTER: Self = Self(1);

    pub fn contains(self, bus: AudioBus) -> bool {
        self.0 & (1 << bus as u8) != 0
    }

    #[must_use]
    pub fn with(self, bus: AudioBus, on: bool) -> Self {
        let bit = 1 << bus as u8;
        Self(if on { self.0 | bit } else { self.0 & !bit })
    }

    pub fn iter(self) -> impl Iterator<Item = AudioBus> {
        AudioBus::ALL.into_iter().filter(move |b| self.contains(*b))
    }
}

impl Default for BusSet {
    fn default() -> Self {
        Self::MASTER
    }
}

impl From<OneOrMore> for BusSet {
    fn from(buses: OneOrMore) -> Self {
        match buses {
            OneOrMore::One(bus) => bus.into(),
            OneOrMore::More(buses) => buses.into(),
        }
    }
}

impl From<AudioBus> for BusSet {
    fn from(bus: AudioBus) -> Self {
        Self::NONE.with(bus, true)
    }
}

impl From<Vec<AudioBus>> for BusSet {
    fn from(buses: Vec<AudioBus>) -> Self {
        buses
            .into_iter()
            .fold(Self::NONE, |set, b| set.with(b, true))
    }
}

impl From<BusSet> for Vec<AudioBus> {
    fn from(set: BusSet) -> Self {
        set.iter().collect()
    }
}

/// Where a bus is played on this computer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BusDevice {
    /// The master bus uses the computer's own choice; the others are not played.
    #[default]
    Auto,
    Off,
    /// The output chosen in the computer's sound settings.
    System,
    Named(String),
}

/// The fader of a bus and where it is played.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BusSettings {
    /// Same range as an input's fader.
    pub gain_db: f32,
    pub muted: bool,
    pub device: BusDevice,
    /// Channels of the device, counted from one: a left and a right, one for mono, or none for
    /// the device's usual ones.
    pub channels: Vec<u8>,
    /// Carries what the master does except this input, whatever the inputs choose.
    pub without: Option<InputId>,
}

impl BusSettings {
    /// Whether `bus` can have these settings in a show of `inputs`.
    pub(crate) fn suit(&self, bus: AudioBus, inputs: &[Input]) -> bool {
        let known = |id| inputs.iter().any(|i| i.id == id);
        (AudioChannel::MIN_GAIN_DB..=AudioChannel::MAX_GAIN_DB).contains(&self.gain_db)
            && self
                .without
                .is_none_or(|id| bus != AudioBus::Master && known(id))
            && !matches!(&self.device, BusDevice::Named(name) if name.trim().is_empty())
            && are_channels(&self.channels)
    }

    /// Amplitude factor after the fader and mute.
    pub fn gain(&self) -> f32 {
        let fader = AudioChannel {
            gain_db: self.gain_db,
            ..AudioChannel::UNITY
        };
        if self.muted { 0.0 } else { fader.fader_gain() }
    }
}

/// Whether a sound device can be asked for these channels.
pub(crate) fn are_channels(channels: &[u8]) -> bool {
    channels.iter().all(|c| (1..=64).contains(c))
        && match channels {
            [] | [_] => true,
            [left, right] => left != right,
            _ => false,
        }
}

/// Buses that differ from the default settings.
pub(crate) type Buses = BTreeMap<AudioBus, BusSettings>;

/// Something that carries program away and needs sound.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioOutput {
    Recording,
    Streaming,
    Replay,
}

/// Which buses each output takes its sound from, each as a track of its own.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct OutputBuses {
    pub recording: BusSet,
    pub streaming: BusSet,
    pub replay: BusSet,
}

impl Show {
    pub fn bus(&self, bus: AudioBus) -> BusSettings {
        self.buses.get(&bus).cloned().unwrap_or_default()
    }

    /// The buses `input` is really heard on.
    pub fn buses_of(&self, input: &Input) -> BusSet {
        let on_master = input.audio.buses.contains(AudioBus::Master);
        self.buses
            .iter()
            .filter_map(|(bus, settings)| Some((*bus, settings.without?)))
            .fold(input.audio.buses, |set, (bus, without)| {
                set.with(bus, on_master && without != input.id)
            })
    }

    /// Buses that left out `removed` go back to the inputs' own choices.
    pub(crate) fn end_mixes_without(&mut self, removed: InputId) -> Vec<Event> {
        let mut events = Vec::new();
        for (&bus, settings) in &mut self.buses {
            if settings.without == Some(removed) {
                settings.without = None;
                let settings = settings.clone();
                events.push(Event::BusChanged { bus, settings });
            }
        }
        self.buses.retain(|_, s| *s != BusSettings::default());
        events
    }

    pub fn output_buses(&self) -> OutputBuses {
        self.output_buses
    }

    pub(crate) fn set_bus(
        &mut self,
        bus: AudioBus,
        settings: BusSettings,
    ) -> Result<Vec<Event>, ActionError> {
        if !settings.suit(bus, &self.inputs) {
            return Err(ActionError::InvalidBus);
        }
        if self.bus(bus) == settings {
            return Ok(Vec::new());
        }
        if settings == BusSettings::default() {
            self.buses.remove(&bus);
        } else {
            self.buses.insert(bus, settings.clone());
        }
        Ok(vec![Event::BusChanged { bus, settings }])
    }

    pub(crate) fn set_output_bus(&mut self, output: AudioOutput, bus: BusSet) -> Vec<Event> {
        let current = match output {
            AudioOutput::Recording => &mut self.output_buses.recording,
            AudioOutput::Streaming => &mut self.output_buses.streaming,
            AudioOutput::Replay => &mut self.output_buses.replay,
        };
        if *current == bus {
            return Vec::new();
        }
        *current = bus;
        vec![Event::OutputBusChanged { output, bus }]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Action, InputSource, Rgba, VideoFormat};

    fn show() -> Show {
        Show::new(VideoFormat::default()).unwrap()
    }

    fn quiet() -> BusSettings {
        BusSettings {
            gain_db: -6.0,
            muted: false,
            device: BusDevice::Named("Headphones".into()),
            channels: vec![3, 4],
            without: None,
        }
    }

    #[test]
    fn inputs_start_on_master_and_list_their_buses() {
        let audio: AudioChannel = serde_json::from_str("{}").unwrap();
        assert_eq!(audio.buses, BusSet::MASTER);
        let audio: AudioChannel = serde_json::from_str(r#"{"buses": ["g", "a"]}"#).unwrap();
        assert!(!audio.buses.contains(AudioBus::Master));
        let text = serde_json::to_value(audio.buses).unwrap();
        assert_eq!(text, serde_json::json!(["a", "g"]));
        let none: AudioChannel = serde_json::from_str(r#"{"buses": []}"#).unwrap();
        assert_eq!(none.buses.iter().count(), 0);
        let one: BusSet = serde_json::from_str(r#""b""#).unwrap();
        assert_eq!(one, AudioBus::B.into());
    }

    #[test]
    fn a_bus_changes_once_and_leaves_the_others_alone() {
        let mut show = show();
        let action = Action::SetBus {
            bus: AudioBus::A,
            settings: quiet(),
        };
        assert_eq!(show.apply(action.clone()).unwrap().len(), 1);
        assert_eq!(show.apply(action).unwrap(), []);
        assert_eq!(show.bus(AudioBus::A), quiet());
        assert_eq!(show.bus(AudioBus::Master), BusSettings::default());
        assert!((quiet().gain() - 0.501).abs() < 1e-3);
    }

    #[test]
    fn out_of_range_buses_are_refused() {
        let mut show = show();
        for bad in [
            r#"{"gain_db": 12.5}"#,
            r#"{"gain_db": -97}"#,
            r#"{"device": {"named": " "}}"#,
            r#"{"channels": [0]}"#,
            r#"{"channels": [65]}"#,
            r#"{"channels": [2, 2]}"#,
            r#"{"channels": [1, 2, 3]}"#,
        ] {
            let settings = serde_json::from_str(bad).unwrap();
            let bus = AudioBus::Master;
            show.apply(Action::SetBus { bus, settings }).unwrap_err();
        }
        assert_eq!(show, self::show());
    }

    #[test]
    fn a_bus_can_carry_the_master_without_one_input() {
        let mut show = show();
        for name in ["Caller", "Music", "Notes"] {
            let source = InputSource::Color { color: Rgba::BLACK };
            let name = name.into();
            show.apply(Action::AddInput { name, source }).unwrap();
        }
        let [caller, music, notes] = [1, 2, 3].map(InputId);
        let audio = AudioChannel {
            buses: AudioBus::A.into(),
            ..AudioChannel::UNITY
        };
        let input = notes;
        show.apply(Action::SetAudio { input, audio }).unwrap();
        let without = |bus, input| Action::SetBus {
            bus,
            settings: BusSettings {
                without: Some(input),
                ..BusSettings::default()
            },
        };
        show.apply(without(AudioBus::Master, caller)).unwrap_err();
        show.apply(without(AudioBus::A, InputId(9))).unwrap_err();
        show.apply(without(AudioBus::A, caller)).unwrap();
        let on_a = |show: &Show| {
            let on = |i: &&Input| show.buses_of(i).contains(AudioBus::A);
            show.inputs()
                .iter()
                .filter(on)
                .map(|i| i.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(on_a(&show), [music]);
        let text = show.to_show_file();
        assert_eq!(Show::from_show_file(&text).unwrap(), show);

        let events = show.apply(Action::RemoveInput { input: caller }).unwrap();
        assert!(events.iter().any(|e| matches!(e, Event::BusChanged { .. })));
        assert_eq!(on_a(&show), [notes]);
        assert_eq!(show.bus(AudioBus::A), BusSettings::default());
    }

    #[test]
    fn a_show_file_keeps_buses_and_refuses_bad_ones() {
        let mut show = show();
        assert!(!show.to_show_file().contains("buses"));
        show.apply(Action::SetBus {
            bus: AudioBus::B,
            settings: quiet(),
        })
        .unwrap();
        show.apply(Action::SetOutputBus {
            output: AudioOutput::Recording,
            bus: BusSet::MASTER.with(AudioBus::B, true),
        })
        .unwrap();
        let text = show.to_show_file();
        assert_eq!(Show::from_show_file(&text).unwrap(), show);
        assert!(Show::from_show_file(&text.replace("-6.0", "-600.0")).is_err());
    }
}

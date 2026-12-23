use mixora_core::{Action, AudioBus, AudioChannel, InputId, Show, TransitionKind};
use serde::Deserialize;

/// What the pads, knobs and faders of a MIDI controller do.
#[derive(Debug, Clone, Default)]
pub struct MidiMap(Vec<Binding>);

#[derive(Debug, Clone)]
struct Binding {
    device: Option<String>,
    channel: Option<u8>,
    source: Source,
    target: Target,
    light: u8,
    /// A knob used as a button acts once, on the way up.
    down: bool,
    /// The end the T-bar started from, once it has been moved.
    from_top: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    Note(u8),
    Control(u8),
    PitchBend,
}

#[derive(Debug, Clone)]
enum Target {
    Action(Box<Action>),
    Fader(Fader),
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Fader {
    TBar(TransitionKind),
    Input(InputId),
    Bus(AudioBus),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Move {
    Press,
    Level(f32),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    device: Option<String>,
    channel: Option<u8>,
    note: Option<u8>,
    control: Option<u8>,
    #[serde(default)]
    pitch_bend: bool,
    action: Option<Action>,
    fader: Option<Fader>,
    light: Option<u8>,
}

impl Entry {
    fn binding(self) -> Result<Binding, &'static str> {
        let source = match (self.note, self.control, self.pitch_bend) {
            (Some(n), None, false) => Source::Note(n),
            (None, Some(n), false) => Source::Control(n),
            (None, None, true) => Source::PitchBend,
            _ => return Err("needs one of note, control or pitch_bend"),
        };
        if let Source::Note(128..) | Source::Control(128..) = source {
            return Err("note and control go from 0 to 127");
        }
        if self.channel.is_some_and(|c| !(1..=16).contains(&c)) {
            return Err("channel goes from 1 to 16");
        }
        let light = self.light.unwrap_or(127);
        if light > 127 {
            return Err("light goes from 0 to 127");
        }
        let target = match (self.action, self.fader) {
            (Some(action), None) => Target::Action(Box::new(action)),
            (None, Some(fader)) => Target::Fader(fader),
            _ => return Err("needs either action or fader"),
        };
        match (source, &target) {
            (Source::Note(_), Target::Fader(_)) => return Err("a note cannot be a fader"),
            (Source::PitchBend, Target::Action(_)) => return Err("pitch_bend needs a fader"),
            _ => {}
        }
        Ok(Binding {
            device: self.device.map(|d| d.to_lowercase()),
            channel: self.channel,
            source,
            target,
            light,
            down: false,
            from_top: None,
        })
    }
}

impl MidiMap {
    pub fn load(path: &std::path::Path) -> Result<Self, String> {
        Self::parse(&std::fs::read_to_string(path).map_err(|e| e.to_string())?)
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let entries: Vec<Entry> = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let bindings = entries.into_iter().zip(1..).map(|(entry, n)| {
            let binding = entry.binding();
            binding.map_err(|e| format!("Entry {n} {e}"))
        });
        bindings.collect::<Result<_, _>>().map(Self)
    }

    /// The entries a message moves.
    pub(super) fn moves(&mut self, device: &str, message: &[u8]) -> Vec<(usize, Move)> {
        let Some((channel, source, level)) = decode(message) else {
            return Vec::new();
        };
        let mut moves = Vec::new();
        for (i, binding) in self.0.iter_mut().enumerate() {
            if binding.source != source
                || binding.channel.is_some_and(|c| c != channel)
                || !binding.is_on(device)
            {
                continue;
            }
            if let Target::Fader(_) = binding.target {
                moves.push((i, Move::Level(level)));
                continue;
            }
            let down = match source {
                Source::Note(_) => level > 0.0,
                _ => level >= 0.5,
            };
            // Some pads repeat the note while held, but each one is a new press.
            if down && (!binding.down || matches!(source, Source::Note(_))) {
                moves.push((i, Move::Press));
            }
            binding.down = down;
        }
        moves
    }

    /// What to do for a move from [`MidiMap::moves`].
    pub(super) fn action(&mut self, entry: usize, moved: Move, show: &Show) -> Option<Action> {
        let binding = self.0.get_mut(entry)?;
        let fader = match (&binding.target, moved) {
            (Target::Action(action), _) => return Some((**action).clone()),
            (Target::Fader(_), Move::Press) => return None,
            (Target::Fader(fader), Move::Level(level)) => (*fader, level),
        };
        Some(match fader {
            (Fader::TBar(kind), level) => {
                let from_top = binding.from_top.get_or_insert(level > 0.5);
                let position = if *from_top { 1.0 - level } else { level };
                // The far end becomes the start of the next transition.
                if position >= 1.0 {
                    *from_top = !*from_top;
                }
                Action::SetTransitionPosition { kind, position }
            }
            (Fader::Input(input), level) => {
                let mut audio = show.input(input)?.audio;
                audio.gain_db = level_db(level);
                Action::SetAudio { input, audio }
            }
            (Fader::Bus(bus), level) => {
                let mut settings = show.bus(bus);
                settings.gain_db = level_db(level);
                Action::SetBus { bus, settings }
            }
        })
    }

    /// The messages that light the pads of what is on air on a device.
    pub(super) fn lights(&self, device: &str, show: &Show) -> Vec<[u8; 3]> {
        let mut lights = Vec::<[u8; 3]>::new();
        for binding in self.0.iter().filter(|b| b.is_on(device)) {
            let Target::Action(action) = &binding.target else {
                continue;
            };
            let Some(on) = is_on(action, show) else {
                continue;
            };
            let (kind, number) = match binding.source {
                Source::Note(n) => (0x90, n),
                Source::Control(n) => (0xB0, n),
                Source::PitchBend => continue,
            };
            let status = kind | (binding.channel.unwrap_or(1) - 1);
            let level = if on { binding.light } else { 0 };
            match lights.iter_mut().find(|l| l[..2] == [status, number]) {
                Some(light) => light[2] = light[2].max(level),
                None => lights.push([status, number, level]),
            }
        }
        lights
    }
}

impl Binding {
    fn is_on(&self, device: &str) -> bool {
        let wanted = self.device.as_ref();
        wanted.is_none_or(|d| device.to_lowercase().contains(d))
    }
}

/// Channel, what moved and how far, from 0.0 to 1.0.
fn decode(message: &[u8]) -> Option<(u8, Source, f32)> {
    let &[status, first, second] = message else {
        return None;
    };
    let level = f32::from(second) / 127.0;
    let (source, level) = match status & 0xF0 {
        0x80 => (Source::Note(first), 0.0),
        0x90 => (Source::Note(first), level),
        0xB0 => (Source::Control(first), level),
        0xE0 => {
            let value = u16::from(second) << 7 | u16::from(first);
            (Source::PitchBend, f32::from(value) / 16383.0)
        }
        _ => return None,
    };
    Some(((status & 0x0F) + 1, source, level))
}

/// What a message is called in the map, such as `note 36 on channel 10`.
pub(super) fn describe(message: &[u8]) -> Option<String> {
    let (channel, source, level) = decode(message)?;
    Some(match source {
        Source::Note(n) => format!("note {n} on channel {channel}"),
        Source::Control(n) => {
            format!("control {n} on channel {channel}, at {:.0}%", level * 100.0)
        }
        Source::PitchBend => {
            format!("pitch_bend on channel {channel}, at {:.0}%", level * 100.0)
        }
    })
}

/// The same curve as other mixers: halfway is about -24 dB, the top is 0 dB.
fn level_db(level: f32) -> f32 {
    (80.0 * level.log10()).max(AudioChannel::MIN_GAIN_DB)
}

fn is_on(action: &Action, show: &Show) -> Option<bool> {
    Some(match action {
        Action::SetProgram { input } | Action::QuickPlay { input, .. } => {
            show.program() == Some(*input)
        }
        Action::SetPreview { input } => show.preview() == Some(*input),
        Action::SetOverlay {
            channel,
            input: Some(input),
        } => {
            let place = channel.checked_sub(1)?;
            show.overlays().get(place).copied().flatten() == Some(*input)
        }
        Action::StartRecording { .. } => show.outputs().recording.is_some(),
        Action::StartStreaming { .. } => !show.outputs().streaming.is_empty(),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use mixora_core::{InputSource, Rgba, VideoFormat};

    use super::*;

    fn show() -> Show {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        for name in ["One", "Two"] {
            let source = InputSource::Color { color: Rgba::BLACK };
            let name = name.into();
            show.apply(Action::AddInput { name, source }).unwrap();
        }
        show
    }

    fn act(map: &mut MidiMap, show: &mut Show, device: &str, message: [u8; 3]) -> usize {
        let moves = map.moves(device, &message);
        for &(entry, moved) in &moves {
            let action = map.action(entry, moved, show).unwrap();
            show.apply(action).unwrap();
        }
        moves.len()
    }

    #[test]
    fn pads_press_once_on_their_device_and_channel() {
        let mut show = show();
        let mut map = MidiMap::parse(
            r#"[{"device": "pad", "channel": 10, "note": 36,
                 "action": {"action": "set_program", "input": 2}},
                {"control": 20, "action": {"action": "cut"}}]"#,
        )
        .unwrap();
        for (device, message, count) in [
            ("Launch Pad", [0x99, 36, 90], 1),
            ("Launch Pad", [0x99, 36, 0], 0),
            ("Launch Pad", [0x89, 36, 64], 0),
            ("Launch Pad", [0x90, 36, 90], 0),
            ("Keys", [0x99, 36, 90], 0),
            ("Launch Pad", [0x99, 37, 90], 0),
        ] {
            assert_eq!(act(&mut map, &mut show, device, message), count);
        }
        assert_eq!(show.program(), Some(InputId(2)));
        show.apply(Action::SetPreview { input: InputId(1) })
            .unwrap();
        let turn =
            |map: &mut MidiMap, show: &mut Show, value| act(map, show, "x", [0xB3, 20, value]);
        assert_eq!(turn(&mut map, &mut show, 70), 1);
        assert_eq!(turn(&mut map, &mut show, 127), 0);
        assert_eq!(turn(&mut map, &mut show, 0), 0);
        assert_eq!(turn(&mut map, &mut show, 127), 1);
    }

    #[test]
    fn the_t_bar_works_in_both_directions() {
        let mut show = show();
        show.apply(Action::SetProgram { input: InputId(1) })
            .unwrap();
        show.apply(Action::SetPreview { input: InputId(2) })
            .unwrap();
        let mut map = MidiMap::parse(r#"[{"control": 1, "fader": {"t_bar": "wipe"}}]"#).unwrap();
        for (value, program, moving) in [
            (0, 1, false),
            (64, 1, true),
            (127, 2, false),
            (64, 2, true),
            (127, 2, false),
            (30, 2, true),
            (0, 1, false),
            (127, 2, false),
        ] {
            act(&mut map, &mut show, "x", [0xB0, 1, value]);
            assert_eq!(show.program(), Some(InputId(program)), "{value}");
            assert_eq!(show.transition().is_some(), moving, "{value}");
        }
    }

    #[test]
    fn faders_set_levels_and_keep_the_rest() {
        let mut show = show();
        let mut audio = AudioChannel::UNITY;
        audio.muted = true;
        let input = InputId(1);
        show.apply(Action::SetAudio { input, audio }).unwrap();
        let mut map = MidiMap::parse(
            r#"[{"control": 7, "fader": {"input": 1}},
                {"channel": 9, "pitch_bend": true, "fader": {"bus": "master"}}]"#,
        )
        .unwrap();
        let near = |a: f32, b: f32| (a - b).abs() < 0.1;
        act(&mut map, &mut show, "x", [0xB0, 7, 0]);
        let audio = show.input(input).unwrap().audio;
        assert!(audio.muted && near(audio.gain_db, AudioChannel::MIN_GAIN_DB));
        act(&mut map, &mut show, "x", [0xB0, 7, 127]);
        assert!(near(show.input(input).unwrap().audio.gain_db, 0.0));
        act(&mut map, &mut show, "x", [0xE8, 0, 64]);
        assert!(near(show.bus(AudioBus::Master).gain_db, -24.1));
        act(&mut map, &mut show, "x", [0xE8, 127, 127]);
        assert!(near(show.bus(AudioBus::Master).gain_db, 0.0));
    }

    #[test]
    fn pads_light_up_for_what_is_on_air() {
        let mut show = show();
        let map = MidiMap::parse(
            r#"[{"note": 1, "light": 5, "action": {"action": "set_program", "input": 1}},
                {"channel": 2, "note": 2, "action": {"action": "set_overlay", "channel": 1, "input": 2}},
                {"control": 3, "action": {"action": "set_preview", "input": 2}},
                {"device": "other", "note": 4, "action": {"action": "set_program", "input": 1}},
                {"note": 5, "action": {"action": "cut"}}]"#,
        )
        .unwrap();
        let dark = vec![[0x90, 1, 0], [0x91, 2, 0], [0xB0, 3, 0]];
        assert_eq!(map.lights("pad", &show), dark);
        let (one, two) = (InputId(1), InputId(2));
        show.apply(Action::SetProgram { input: one }).unwrap();
        show.apply(Action::SetPreview { input: two }).unwrap();
        show.apply(Action::SetOverlay {
            channel: 1,
            input: Some(two),
        })
        .unwrap();
        let lit = vec![[0x90, 1, 5], [0x91, 2, 127], [0xB0, 3, 127]];
        assert_eq!(map.lights("pad", &show), lit);
    }

    #[test]
    fn wrong_entries_are_refused() {
        assert!(MidiMap::parse("[]").is_ok());
        for entry in [
            r#"{"note": 1}"#,
            r#"{"note": 128, "action": {"action": "cut"}}"#,
            r#"{"note": 1, "control": 2, "action": {"action": "cut"}}"#,
            r#"{"note": 1, "channel": 0, "action": {"action": "cut"}}"#,
            r#"{"note": 1, "fader": {"input": 1}}"#,
            r#"{"pitch_bend": true, "action": {"action": "cut"}}"#,
            r#"{"note": 1, "oops": 2, "action": {"action": "cut"}}"#,
        ] {
            let error = MidiMap::parse(&format!("[{entry}]"));
            assert!(error.is_err(), "{entry}");
        }
    }

    #[test]
    fn messages_are_named_as_in_the_map() {
        let named = |message: &[u8]| describe(message).unwrap();
        assert_eq!(named(&[0x99, 36, 90]), "note 36 on channel 10");
        assert_eq!(named(&[0xB0, 7, 127]), "control 7 on channel 1, at 100%");
        assert!(describe(&[0xF8]).is_none());
    }
}

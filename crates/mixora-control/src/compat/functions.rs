use std::path::{Path, PathBuf};

use mixora_core::{
    Action, AudioBus, AudioChannel, Codec, Count, InputId, InputSource, Mix, Playback, Show,
    Ticker, Title, TitleItem, TransitionButton, TransitionKind,
};

use super::request::Request;
use super::state::{bus_letter, gain, playback};

type Plan = Result<Vec<Action>, String>;

const DEFAULT_MS: u32 = 1000;

/// The actions that do what a function asks. `folder` is where files without a path go.
pub(super) fn plan(show: &Show, request: &Request, folder: &Path) -> Plan {
    let mix = match request.get("mix") {
        None | Some("") => 0,
        Some(number) => parse::<usize>(number)?,
    };
    if let Some(index) = mix.checked_sub(1) {
        let (id, mix) = mixes(show).nth(index).ok_or("there is no such mix")?;
        return mixing(show, request, id, mix);
    }
    let groups = [
        switching, overlays, audio, buses, media, titles, data, outputs,
    ];
    groups
        .iter()
        .find_map(|group| group(show, request, folder))
        .unwrap_or_else(|| Err(format!("{} is not supported", request.name)))
}

/// The mix inputs in order. Clients call the first one mix 2, as the main switcher is mix 1.
pub(super) fn mixes(show: &Show) -> impl Iterator<Item = (InputId, &Mix)> {
    let inputs = show.inputs().iter();
    inputs.filter_map(|i| Some((i.id, i.source.mix()?)))
}

fn mixing(show: &Show, request: &Request, mix: InputId, state: &Mix) -> Plan {
    let name = request.name.as_str();
    let input = || request.input_of(show, state.preview, state.program);
    let change = match name {
        "cut" => Action::CutMix { mix },
        "cutdirect" | "activeinput" => {
            return input().map(|input| vec![Action::SetMixProgram { mix, input }]);
        }
        "previewinput" => {
            return input().map(|input| vec![Action::SetMixPreview { mix, input }]);
        }
        _ => {
            let button = numbered(name, "transition").map(|n| button(show, n));
            let (kind, duration_ms) = match (kind(name), button) {
                (Some(kind), _) => (kind, duration(request)?),
                (None, Some(button)) => button.map(|b| (b.kind, b.duration_ms))?,
                (None, None) => return Err(format!("{} does not work in a mix", request.name)),
            };
            Action::MixTransition {
                mix,
                kind,
                duration_ms,
            }
        }
    };
    if !request.names_input() {
        return Ok(vec![change]);
    }
    let input = input()?;
    if state.program == Some(input) {
        return Ok(Vec::new());
    }
    Ok(vec![Action::SetMixPreview { mix, input }, change])
}

fn switching(show: &Show, request: &Request, _: &Path) -> Option<Plan> {
    let name = request.name.as_str();
    if let Some(kind) = kind(name) {
        return Some(duration(request).and_then(|ms| transition(show, request, kind, ms)));
    }
    if let Some(slot) = numbered(name, "stinger") {
        let kind = u8::try_from(slot).map(TransitionKind::Stinger);
        return Some(match kind {
            Ok(kind) => transition(show, request, kind, DEFAULT_MS),
            Err(_) => Err("a stinger slot is 1 to 8".into()),
        });
    }
    if let Some(n) = numbered(name, "transition") {
        return Some(
            button(show, n).and_then(|b| transition(show, request, b.kind, b.duration_ms)),
        );
    }
    if let Some(n) = numbered(name, "settransitioneffect") {
        return Some(change_button(show, n, |b| {
            b.kind = kind(&request.value()?.to_ascii_lowercase()).ok_or("unknown effect")?;
            Ok(())
        }));
    }
    if let Some(n) = numbered(name, "settransitionduration") {
        return Some(change_button(show, n, |b| {
            b.duration_ms = parse(request.value()?)?;
            Ok(())
        }));
    }
    let input = || request.input(show);
    Some(match name {
        "cut" => take(show, request, Action::Cut),
        "cutdirect" | "activeinput" => input().map(|input| vec![Action::SetProgram { input }]),
        "previewinput" => input().map(|input| vec![Action::SetPreview { input }]),
        "previewinputnext" => step_preview(show, 1),
        "previewinputprevious" => step_preview(show, show.inputs().len().saturating_sub(1)),
        "quickplay" => input().map(|input| {
            vec![Action::QuickPlay {
                input,
                kind: TransitionKind::Fade,
                duration_ms: 0,
            }]
        }),
        "setfader" => request.value().and_then(parse::<u8>).map(|value| {
            vec![Action::SetTransitionPosition {
                kind: TransitionKind::Fade,
                position: f32::from(value) / 255.0,
            }]
        }),
        _ => return None,
    })
}

fn kind(name: &str) -> Option<TransitionKind> {
    Some(match name {
        "fade" => TransitionKind::Fade,
        "alphafade" => TransitionKind::AlphaFade,
        "wipe" => TransitionKind::Wipe,
        "slide" => TransitionKind::Slide,
        "zoom" => TransitionKind::Zoom,
        "fly" => TransitionKind::Fly,
        "merge" => TransitionKind::Merge,
        _ => return None,
    })
}

fn duration(request: &Request) -> Result<u32, String> {
    match request.get("duration") {
        None | Some("" | "0") => Ok(DEFAULT_MS),
        Some(ms) => parse(ms),
    }
}

fn transition(show: &Show, request: &Request, kind: TransitionKind, duration_ms: u32) -> Plan {
    take(show, request, Action::Transition { kind, duration_ms })
}

/// Takes the named input to program, or preview without one.
fn take(show: &Show, request: &Request, action: Action) -> Plan {
    if !request.names_input() {
        return Ok(vec![action]);
    }
    let input = request.input(show)?;
    if show.program() == Some(input) {
        return Ok(Vec::new());
    }
    Ok(vec![Action::SetPreview { input }, action])
}

fn step_preview(show: &Show, step: usize) -> Plan {
    let inputs = show.inputs();
    let place = inputs.iter().position(|i| Some(i.id) == show.preview());
    let next = place.map_or(0, |i| (i + step) % inputs.len());
    let input = inputs.get(next).ok_or("the show has no inputs")?.id;
    Ok(vec![Action::SetPreview { input }])
}

/// Controllers expect four transition buttons; missing ones are fades.
pub fn buttons(show: &Show) -> Vec<TransitionButton> {
    let mut buttons = show.transition_buttons().to_vec();
    let fade = TransitionButton {
        kind: TransitionKind::Fade,
        duration_ms: DEFAULT_MS,
    };
    buttons.resize(buttons.len().max(4), fade);
    buttons
}

fn button(show: &Show, n: usize) -> Result<TransitionButton, String> {
    let index = n.checked_sub(1);
    index
        .and_then(|i| buttons(show).get(i).copied())
        .ok_or_else(|| format!("there is no transition button {n}"))
}

fn change_button(
    show: &Show,
    n: usize,
    change: impl FnOnce(&mut TransitionButton) -> Result<(), String>,
) -> Plan {
    let mut changed = button(show, n)?;
    change(&mut changed)?;
    let mut buttons = buttons(show);
    buttons[n - 1] = changed;
    Ok(vec![Action::SetTransitionButtons { buttons }])
}

fn overlays(show: &Show, request: &Request, _: &Path) -> Option<Plan> {
    let rest = request.name.strip_prefix("overlayinput")?;
    let set = |channel, input| Action::SetOverlay { channel, input };
    if rest == "alloff" {
        let on = show.overlays().iter().zip(1..).filter(|(i, _)| i.is_some());
        return Some(Ok(on.map(|(_, channel)| set(channel, None)).collect()));
    }
    let end = rest.find(|c: char| !c.is_ascii_digit());
    let (channel, what) = rest.split_at(end.unwrap_or(rest.len()));
    let channel: usize = channel.parse().ok()?;
    let current = channel
        .checked_sub(1)
        .and_then(|i| show.overlays().get(i).copied().flatten());
    Some(match what {
        "" => request.input(show).map(|input| {
            let next = (current != Some(input)).then_some(input);
            vec![set(channel, next)]
        }),
        "in" => request
            .input(show)
            .map(|input| vec![set(channel, Some(input))]),
        "out" | "off" => Ok(vec![set(channel, None)]),
        _ => return None,
    })
}

fn audio(show: &Show, request: &Request, _: &Path) -> Option<Plan> {
    let change = |change: &dyn Fn(&mut AudioChannel) -> Result<(), String>| {
        let input = request.input(show)?;
        let mut audio = show.input(input).ok_or("there is no such input")?.audio;
        change(&mut audio)?;
        Ok(vec![Action::SetAudio { input, audio }])
    };
    let name = request.name.as_str();
    if name == "setvolume" {
        return Some(change(&|a| {
            a.gain_db = fader(a.gain_db, request.value()?)?;
            Ok(())
        }));
    }
    for (prefix, field) in [
        ("audiobus", None),
        ("audioauto", Some(auto as Flag)),
        ("audio", Some(audible as Flag)),
        ("solo", Some(solo as Flag)),
    ] {
        let Some(switch) = name.strip_prefix(prefix).and_then(Switch::parse) else {
            continue;
        };
        return Some(change(&|a| {
            if let Some(field) = field {
                let on = switch.apply(field(a, None));
                field(a, Some(on));
                return Ok(());
            }
            let bus = bus(request.value()?)?;
            a.buses = a.buses.with(bus, switch.apply(a.buses.contains(bus)));
            Ok(())
        }));
    }
    None
}

/// Reads a switch of a channel, after setting it if there is a new value.
type Flag = fn(&mut AudioChannel, Option<bool>) -> bool;

fn auto(audio: &mut AudioChannel, on: Option<bool>) -> bool {
    audio.follow_video = on.unwrap_or(audio.follow_video);
    audio.follow_video
}

fn audible(audio: &mut AudioChannel, on: Option<bool>) -> bool {
    audio.muted = on.map_or(audio.muted, |on| !on);
    !audio.muted
}

fn solo(audio: &mut AudioChannel, on: Option<bool>) -> bool {
    audio.solo = on.unwrap_or(audio.solo);
    audio.solo
}

#[derive(Debug, Clone, Copy)]
enum Switch {
    On,
    Off,
    Toggle,
}

impl Switch {
    fn parse(suffix: &str) -> Option<Self> {
        match suffix {
            "" => Some(Self::Toggle),
            "on" => Some(Self::On),
            "off" => Some(Self::Off),
            _ => None,
        }
    }

    fn apply(self, current: bool) -> bool {
        match self {
            Self::On => true,
            Self::Off => false,
            Self::Toggle => !current,
        }
    }
}

fn buses(show: &Show, request: &Request, _: &Path) -> Option<Plan> {
    let name = request.name.as_str();
    if let Some(rest) = name.strip_prefix("set")
        && let Some(target) = rest.strip_suffix("volume")
    {
        let target = match target {
            "master" => "m",
            other => other.strip_prefix("bus")?,
        };
        return Some(bus(target).and_then(|bus| {
            let mut settings = show.bus(bus);
            settings.gain_db = fader(settings.gain_db, request.value()?)?;
            Ok(vec![Action::SetBus { bus, settings }])
        }));
    }
    let (master, suffix) = match name.strip_prefix("masteraudio") {
        Some(suffix) => (true, suffix),
        None => (false, name.strip_prefix("busxaudio")?),
    };
    let switch = Switch::parse(suffix)?;
    let bus = if master {
        Ok(AudioBus::Master)
    } else {
        request.value().and_then(bus)
    };
    Some(bus.map(|bus| {
        let mut settings = show.bus(bus);
        settings.muted = !switch.apply(!settings.muted);
        vec![Action::SetBus { bus, settings }]
    }))
}

fn bus(name: &str) -> Result<AudioBus, String> {
    AudioBus::ALL
        .into_iter()
        .find(|b| bus_letter(*b).eq_ignore_ascii_case(name) || b.name().eq_ignore_ascii_case(name))
        .ok_or_else(|| format!("there is no bus {name}"))
}

/// A fader from 0 to 100 is the fourth root of the amplitude, so 50 is about -24 dB.
fn fader(gain_db: f32, value: &str) -> Result<f32, String> {
    let current = 100.0 * gain(gain_db).powf(0.25);
    let level = relative(current, value)?.clamp(0.0, current.max(100.0));
    Ok((80.0 * (level / 100.0).log10()).max(AudioChannel::MIN_GAIN_DB))
}

/// `+=5` and `-=5` change the current value; anything else replaces it.
fn relative(current: f32, value: &str) -> Result<f32, String> {
    let value = value.trim();
    let number: f32 = parse(value.trim_start_matches(['+', '-', '=']))?;
    let result = match value.get(..2) {
        Some("+=") => current + number,
        Some("-=") => current - number,
        _ => parse(value)?,
    };
    if result.is_finite() {
        Ok(result)
    } else {
        Err(format!("{value} is not a number"))
    }
}

fn media(show: &Show, request: &Request, _: &Path) -> Option<Plan> {
    let name = request.name.as_str();
    let play = |change: fn(&mut Playback)| {
        let input = request.input(show)?;
        let source = show.input(input).map(|i| &i.source);
        let mut playback = source.and_then(playback).ok_or("the input cannot play")?;
        change(&mut playback);
        Ok(vec![Action::SetPlayback { input, playback }])
    };
    let on_input =
        |action: fn(InputId) -> Action| request.input(show).map(|input| vec![action(input)]);
    Some(match name {
        "play" => play(|p| p.playing = true),
        "pause" => play(|p| p.playing = false),
        "playpause" => play(|p| p.playing = !p.playing),
        "loopon" => play(|p| p.looping = true),
        "loopoff" => play(|p| p.looping = false),
        "loop" => play(|p| p.looping = !p.looping),
        "restart" => on_input(|input| Action::Seek {
            input,
            position_ms: 0,
        }),
        "setposition" => request.input(show).and_then(|input| {
            let position_ms = parse(request.value()?)?;
            Ok(vec![Action::Seek { input, position_ms }])
        }),
        "nextitem" | "nextpicture" => on_input(|input| Action::NextItem { input }),
        "previousitem" | "previouspicture" => on_input(|input| Action::PreviousItem { input }),
        "selectindex" => request.input(show).and_then(|input| {
            let item = parse(request.value()?)?;
            Ok(vec![Action::SetItem { input, item }])
        }),
        "setinputname" => request.input(show).and_then(|input| {
            let name = request.value()?.to_owned();
            Ok(vec![Action::RenameInput { input, name }])
        }),
        "removeinput" => on_input(|input| Action::RemoveInput { input }),
        "addinput" => request.value().and_then(add_input),
        _ => return None,
    })
}

/// `Video|/clips/intro.mp4`
fn add_input(value: &str) -> Plan {
    let (kind, path) = value.split_once('|').ok_or("expected Type|file")?;
    let path = PathBuf::from(path);
    let name = path.file_stem().ok_or("the file is missing")?;
    let name = name.to_string_lossy().into_owned();
    let playback = Playback::default();
    let source = match kind.to_ascii_lowercase().as_str() {
        "video" => InputSource::Video { path, playback },
        "image" => InputSource::Image { path },
        "audiofile" => InputSource::Audio { path, playback },
        _ => return Err(format!("{kind} inputs cannot be added this way")),
    };
    Ok(vec![Action::AddInput { name, source }])
}

fn titles(show: &Show, request: &Request, _: &Path) -> Option<Plan> {
    let title = || {
        let input = request.input(show)?;
        match show.input(input).map(|i| &i.source) {
            Some(InputSource::Title { title }) => Ok((input, title.clone())),
            _ => Err("the input is not a title".to_owned()),
        }
    };
    let timer = |action: fn(InputId) -> Action| title().map(|(input, _)| vec![action(input)]);
    let start = |input| Action::StartTimer { input };
    let stop = |input| Action::StopTimer { input };
    Some(match request.name.as_str() {
        "settext" => set_field(show, request, false),
        "setimage" => set_field(show, request, true),
        "startcountdown" => timer(start),
        "suspendcountdown" => timer(stop),
        "stopcountdown" => timer(|input| Action::ResetTimer { input }),
        "pausecountdown" => title().map(|(input, _)| {
            let running = show.timers().iter().any(|t| t.input == input && t.running);
            vec![if running { stop(input) } else { start(input) }]
        }),
        "setcountdown" => title().and_then(|(input, mut title)| {
            title.timer.count = Count::Down;
            title.timer.length_ms = clock(request.value()?)?;
            Ok(vec![Action::SetTitle { input, title }])
        }),
        _ => return None,
    })
}

fn data(show: &Show, request: &Request, _: &Path) -> Option<Plan> {
    let name = |value: &str| {
        let is = |name: &str| {
            let name = name.trim().to_lowercase();
            let mut names = show.data().iter().map(|data| &data.source.name);
            names.find(|known| known.to_lowercase() == name).cloned()
        };
        // The table after the comma is part of a source here.
        is(value)
            .or_else(|| is(value.split_once(',')?.0))
            .ok_or_else(|| format!("there is no data source {value}"))
    };
    let named = |action: fn(String) -> Action| {
        let name = request.value().and_then(name);
        name.map(|name| vec![action(name)])
    };
    Some(match request.name.as_str() {
        "datasourcenextrow" => named(|name| Action::NextDataRow { name }),
        "datasourcepreviousrow" => named(|name| Action::PreviousDataRow { name }),
        "datasourceselectrow" => request.value().and_then(|value| {
            let (source, row) = value.rsplit_once(',').ok_or("give a name and a row")?;
            // These rows count from zero.
            let row = parse::<usize>(row)?.saturating_add(1);
            let name = name(source)?;
            Ok(vec![Action::SetDataRow { name, row }])
        }),
        _ => return None,
    })
}

/// `01:30:00`, `90:00` or a number of seconds, in milliseconds.
fn clock(value: &str) -> Result<u32, String> {
    let wrong = || format!("{value} is not a time such as 00:10:00");
    let parts: Vec<_> = value.trim().split(':').collect();
    if parts.len() > 3 {
        return Err(wrong());
    }
    let mut seconds = 0u32;
    for part in parts {
        let part: u32 = part.parse().map_err(|_| wrong())?;
        let next = seconds.checked_mul(60).and_then(|s| s.checked_add(part));
        seconds = next.ok_or_else(wrong)?;
    }
    seconds.checked_mul(1000).ok_or_else(wrong)
}

/// Which text or picture of a title a request means.
enum Field<'a> {
    Index(usize),
    Name(&'a str),
}

fn set_field(show: &Show, request: &Request, image: bool) -> Plan {
    let input = request.input(show)?;
    let value = request.value()?;
    let field = match request.get("selectedname") {
        Some(name) if !name.is_empty() => Field::Name(
            name.strip_suffix(".Text")
                .or_else(|| name.strip_suffix(".Source"))
                .unwrap_or(name),
        ),
        _ => Field::Index(match request.get("selectedindex") {
            None | Some("") => 0,
            Some(index) => parse(index)?,
        }),
    };
    match show.input(input).map(|i| &i.source) {
        Some(InputSource::Title { title }) => {
            let mut title = title.clone();
            fill(&mut title, &field, image, value)?;
            Ok(vec![Action::SetTitle { input, title }])
        }
        Some(InputSource::Graphic { graphic }) => {
            let mut graphic = graphic.clone();
            let name = match field {
                Field::Index(i) => graphic.data.keys().nth(i).cloned().ok_or("no such text")?,
                Field::Name(name) => {
                    let same = |key: &&String| key.eq_ignore_ascii_case(name);
                    let known = graphic.data.keys().find(same).cloned();
                    known.unwrap_or_else(|| name.to_owned())
                }
            };
            let text = graphic.data.entry(name).or_default();
            *text = adjusted(text, value);
            Ok(vec![Action::SetGraphic { input, graphic }])
        }
        _ => Err("the input is not a title or graphic".into()),
    }
}

fn fill(title: &mut Title, field: &Field, image: bool, value: &str) -> Result<(), String> {
    let kind = if image { "Image" } else { "Text" };
    let wanted = |i: usize| match field {
        Field::Index(index) => i == *index,
        Field::Name(name) => name.eq_ignore_ascii_case(&format!("{kind}{}", i + 1)),
    };
    let mut items = title
        .items
        .iter_mut()
        .filter(|item| match item {
            TitleItem::Text { .. } | TitleItem::Ticker(_) => !image,
            TitleItem::Image { .. } => image,
            TitleItem::Box { .. } => false,
        })
        .enumerate();
    match items.find(|(i, _)| wanted(*i)) {
        Some((_, TitleItem::Text { text, .. } | TitleItem::Ticker(Ticker { text, .. }))) => {
            *text = adjusted(text, value);
        }
        Some((_, TitleItem::Image { path, .. })) => *path = value.into(),
        _ => return Err(format!("the title has no such {}", kind.to_lowercase())),
    }
    Ok(())
}

/// Lets `+=1` count a score up; other text replaces the old one.
fn adjusted(text: &str, value: &str) -> String {
    let relative = value.starts_with("+=") || value.starts_with("-=");
    let sum = || {
        let change: f64 = value[2..].trim().parse().ok()?;
        let current: f64 = text.trim().parse().ok()?;
        let sum = if value.starts_with('+') {
            current + change
        } else {
            current - change
        };
        sum.is_finite().then(|| sum.to_string())
    };
    relative
        .then(sum)
        .flatten()
        .unwrap_or_else(|| value.to_owned())
}

fn outputs(show: &Show, request: &Request, folder: &Path) -> Option<Plan> {
    let outputs = show.outputs();
    let record = || Action::StartRecording {
        path: folder.join(format!("Mixora {}.mp4", now("%Y-%m-%d %H-%M-%S"))),
        codec: Codec::default(),
    };
    let stream = || Action::StartStreaming {
        destinations: Vec::new(),
    };
    if request.name == "stopmulticorder" {
        let inputs = outputs.inputs.keys();
        let stop = |&input| Action::StopInputRecording { input };
        return Some(Ok(inputs.map(stop).collect()));
    }
    if request.name == "scriptstopall" {
        let scripts = show.scripts().iter().map(|s| &s.name);
        let running = scripts.filter(|name| show.script_run(name).is_some_and(|r| r.running));
        let stop = |name: &String| Action::StopScript { name: name.clone() };
        return Some(Ok(running.map(stop).collect()));
    }
    Some(Ok(vec![match request.name.as_str() {
        "stoprecording" => Action::StopRecording,
        "startstoprecording" if outputs.recording.is_some() => Action::StopRecording,
        "startrecording" | "startstoprecording" => record(),
        "startstreaming" => stream(),
        "startstopstreaming" if outputs.streaming.is_empty() => stream(),
        "stopstreaming" | "startstopstreaming" => Action::StopStreaming,
        "snapshot" => Action::Snapshot {
            path: match request.get("value") {
                None | Some("") => {
                    folder.join(format!("Mixora {}.png", now("%Y-%m-%d %H-%M-%S%.3f")))
                }
                Some(file) => folder.join(file),
            },
        },
        "scriptstart" => match request.value() {
            Ok(name) if show.scripts().iter().any(|s| s.name == name) => {
                Action::RunScript { name: name.into() }
            }
            Ok(name) => Action::RunTrigger { name: name.into() },
            Err(e) => return Some(Err(e)),
        },
        "scriptstop" => match request.value() {
            Ok(name) => Action::StopScript { name: name.into() },
            Err(e) => return Some(Err(e)),
        },
        _ => return None,
    }]))
}

fn now(format: &str) -> String {
    chrono::Local::now().format(format).to_string()
}

fn numbered(name: &str, prefix: &str) -> Option<usize> {
    name.strip_prefix(prefix)?.parse().ok()
}

fn parse<T: std::str::FromStr>(value: &str) -> Result<T, String> {
    let wrong = |_| format!("{value} is not a number that fits here");
    value.trim().parse().map_err(wrong)
}

#[cfg(test)]
mod tests {
    use mixora_core::{Graphic, Playlist, Rgba, Script, ScriptLanguage, VideoFormat};

    use super::*;

    /// Two colours, a clip, a title, a graphic and a playlist, with 1 on program and 2 in preview.
    fn sample() -> Show {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        let color = || InputSource::Color { color: Rgba::BLACK };
        let playback = Playback::default();
        let graphic = Graphic {
            page: "score.html".into(),
            data: [("home".into(), "0".into())].into(),
            leave_ms: 0,
        };
        for (name, source) in [
            ("One", color()),
            ("My name", color()),
            (
                "Clip",
                InputSource::Video {
                    path: "clip.mp4".into(),
                    playback,
                },
            ),
            (
                "Score",
                InputSource::Title {
                    title: Title::scoreboard("Lions", "Bears"),
                },
            ),
            ("Graphic", InputSource::Graphic { graphic }),
            (
                "List",
                InputSource::Playlist {
                    playlist: Playlist::new(vec!["a.mp4".into(), "b.mp4".into()]),
                    playback,
                },
            ),
        ] {
            let name = name.into();
            show.apply(Action::AddInput { name, source }).unwrap();
        }
        let (one, two) = (InputId(1), InputId(2));
        show.apply(Action::SetProgram { input: one }).unwrap();
        show.apply(Action::SetPreview { input: two }).unwrap();
        show
    }

    fn ask(show: &Show, line: &str) -> Plan {
        let (name, query) = line.split_once(' ').unwrap_or((line, ""));
        plan(show, &Request::new(name, query), Path::new("/videos"))
    }

    fn run(show: &mut Show, line: &str) {
        for action in ask(show, line).unwrap_or_else(|e| panic!("{line}: {e}")) {
            show.apply(action).unwrap_or_else(|e| panic!("{line}: {e}"));
        }
    }

    #[test]
    fn inputs_are_found_by_number_title_or_key() {
        let show = sample();
        for (input, id) in [
            ("3", 3),
            ("0", 2),
            ("", 2),
            ("-1", 1),
            ("My name", 2),
            ("clip", 3),
            ("00000000-0000-0000-0000-000000000004", 4),
        ] {
            assert_eq!(
                ask(&show, &format!("PreviewInput Input={input}")),
                Ok(vec![Action::SetPreview { input: InputId(id) }]),
                "{input}"
            );
        }
        assert!(ask(&show, "PreviewInput Input=99").is_err());
    }

    #[test]
    fn switching_follows_the_named_input() {
        let mut show = sample();
        run(&mut show, "cut input=3&mix=0");
        assert_eq!(show.program(), Some(InputId(3)));
        run(&mut show, "Cut Input=3");
        assert_eq!(show.program(), Some(InputId(3)));
        run(&mut show, "CutDirect Input=1");
        assert_eq!(show.program(), Some(InputId(1)));
        run(&mut show, "PreviewInput Input=6");
        run(&mut show, "PreviewInputNext");
        assert_eq!(show.preview(), Some(InputId(1)));
        run(&mut show, "PreviewInputPrevious");
        assert_eq!(show.preview(), Some(InputId(6)));
        let fade = |duration_ms| Action::Transition {
            kind: TransitionKind::Fade,
            duration_ms,
        };
        assert_eq!(ask(&show, "Fade Duration=250"), Ok(vec![fade(250)]));
        assert_eq!(ask(&show, "FADE"), Ok(vec![fade(1000)]));
        run(&mut show, "SetTransitionEffect1 Value=Wipe");
        run(&mut show, "SetTransitionDuration1 Value=700");
        let wipe = Action::Transition {
            kind: TransitionKind::Wipe,
            duration_ms: 700,
        };
        assert_eq!(ask(&show, "Transition1"), Ok(vec![wipe]));
        assert_eq!(ask(&show, "Transition4"), Ok(vec![fade(1000)]));
        for refused in [
            "Transition99",
            "Cut Mix=1",
            "Cut Mix=x",
            "FadeToBlack",
            "Fade Duration=x",
        ] {
            assert!(ask(&show, refused).is_err(), "{refused}");
        }
    }

    #[test]
    fn each_mix_is_switched_by_its_number() {
        let mut show = sample();
        for preview in [None, Some(InputId(2))] {
            let mix = Mix {
                preview,
                program: Some(InputId(1)),
                transition: None,
            };
            let source = InputSource::Mix { mix };
            let name = "Mix".into();
            show.apply(Action::AddInput { name, source }).unwrap();
        }
        let mix = InputId(8);
        let state = |show: &Show| {
            let (_, mix) = mixes(show).nth(1).unwrap();
            (mix.preview.unwrap().0, mix.program.unwrap().0)
        };
        for (line, after) in [
            ("Cut Mix=2", (1, 2)),
            ("Cut Mix=2&Input=3", (2, 3)),
            ("Cut Mix=2&Input=3", (2, 3)),
            ("ActiveInput Mix=2&Input=1", (2, 1)),
            ("PreviewInput Mix=2&Input=4", (4, 1)),
            ("CutDirect Mix=2&Input=0", (4, 4)),
        ] {
            run(&mut show, line);
            assert_eq!(state(&show), after, "{line}");
        }
        assert_eq!(show.program(), Some(InputId(1)));
        let light = |query: &str| crate::compat::acts::answer(&show, query);
        assert_eq!(light("InputMix3 4"), "ACTS OK InputMix3 4 1\r\n");
        assert_eq!(
            light("InputPreviewMix2 2"),
            "ACTS OK InputPreviewMix2 2 0\r\n"
        );
        let mut xml = String::new();
        crate::compat::state::state(&show, &mixora_engine::Meters::default()).write(&mut xml);
        let sides = "<mix number=\"3\"><preview>4</preview><active>4</active></mix>";
        assert!(xml.contains(sides), "{xml}");
        let fade = |duration_ms| Action::MixTransition {
            mix,
            kind: TransitionKind::Fade,
            duration_ms,
        };
        assert_eq!(ask(&show, "Fade Mix=2&Duration=250"), Ok(vec![fade(250)]));
        assert_eq!(ask(&show, "Transition4 Mix=2"), Ok(vec![fade(1000)]));
        for refused in ["Cut Mix=3", "Stinger1 Mix=2", "OverlayInput1 Mix=2"] {
            assert!(ask(&show, refused).is_err(), "{refused}");
        }
    }

    #[test]
    fn overlays_toggle_and_clear() {
        let mut show = sample();
        run(&mut show, "OverlayInput1 Input=3");
        run(&mut show, "OverlayInput12In Input=4");
        assert_eq!(show.overlays()[0], Some(InputId(3)));
        assert_eq!(show.overlays()[11], Some(InputId(4)));
        run(&mut show, "OverlayInput1 Input=3");
        assert_eq!(show.overlays()[0], None);
        run(&mut show, "OverlayInputAllOff");
        assert!(show.overlays().iter().all(Option::is_none));
    }

    #[test]
    fn sound_uses_the_published_volume_curve() {
        let mut show = sample();
        let audio = |show: &Show| show.input(InputId(3)).unwrap().audio;
        run(&mut show, "SetVolume Input=3&Value=50");
        assert!((audio(&show).fader_gain() - 0.0625).abs() < 0.0001);
        run(&mut show, "SetVolume Input=3&Value=%2b%3d25");
        assert!((audio(&show).fader_gain() - 0.75f32.powi(4)).abs() < 0.0001);
        run(&mut show, "SetVolume Input=3&Value=-%3d100");
        assert!(audio(&show).fader_gain().abs() < f32::EPSILON);
        run(&mut show, "SetVolume Input=3&Value=%2b%3d50");
        assert!((audio(&show).fader_gain() - 0.0625).abs() < 0.0001);
        run(&mut show, "Audio Input=3");
        run(&mut show, "SoloOn Input=3");
        run(&mut show, "AudioAuto Input=3");
        run(&mut show, "AudioBus Input=3&Value=M");
        run(&mut show, "AudioBusOn Input=3&Value=B");
        let now = audio(&show);
        assert!(now.muted && now.solo && now.follow_video);
        assert_eq!(now.buses.iter().collect::<Vec<_>>(), [AudioBus::B]);
        run(&mut show, "SetBusAVolume Value=0");
        run(&mut show, "BusXAudioOff Value=A");
        run(&mut show, "MasterAudio");
        assert!(show.bus(AudioBus::A).muted && show.bus(AudioBus::Master).muted);
        assert!(show.bus(AudioBus::A).gain_db <= AudioChannel::MIN_GAIN_DB);
        run(&mut show, "MasterAudioON");
        assert!(!show.bus(AudioBus::Master).muted);
        assert!(ask(&show, "SetMasterVolume Value=nan").is_err());
    }

    #[test]
    fn clips_and_playlists_are_controlled() {
        let mut show = sample();
        run(&mut show, "PlayPause Input=3");
        run(&mut show, "LoopOn Input=3");
        let source = &show.input(InputId(3)).unwrap().source;
        let on = Playback {
            playing: true,
            looping: true,
        };
        assert_eq!(playback(source), Some(on));
        run(&mut show, "SetPosition Input=3&Value=1500");
        run(&mut show, "SelectIndex Input=6&Value=2");
        run(&mut show, "SetInputName Input=6&Value=Openers");
        assert_eq!(show.input(InputId(6)).unwrap().name, "Openers");
        run(&mut show, "AddInput Value=Image|/art/logo.png");
        assert_eq!(show.inputs()[6].name, "logo");
        run(&mut show, "RemoveInput Input=logo");
        assert_eq!(show.inputs().len(), 6);
        assert!(ask(&show, "Play Input=1").is_err());
    }

    #[test]
    fn rows_of_data_are_picked_by_name() {
        let mut show = sample();
        let name = "Team List".to_owned();
        let source = mixora_core::DataSource {
            name: name.clone(),
            from: "teams.csv".into(),
            ..mixora_core::DataSource::default()
        };
        show.apply(Action::SetDataSource { source }).unwrap();
        let table = mixora_core::Table {
            columns: vec!["Team".into()],
            rows: ["Lions", "Bears", "Tigers"]
                .map(|t| vec![t.into()])
                .to_vec(),
        };
        show.data_read(&name, Ok(table));
        for (line, row) in [
            ("DataSourceNextRow Value=team list", 2),
            ("DataSourceNextRow Value=Team List,Sheet1", 3),
            ("DataSourcePreviousRow Value=Team List", 2),
            ("DataSourceSelectRow Value=Team List,Sheet1,0", 1),
            ("DataSourceSelectRow Value=Team List,2", 3),
        ] {
            run(&mut show, line);
            assert_eq!(show.data()[0].row(), row, "{line}");
        }
        for refused in [
            "DataSourceNextRow Value=x",
            "DataSourceSelectRow Value=Team List",
        ] {
            assert!(ask(&show, refused).is_err(), "{refused}");
        }
    }

    #[test]
    fn titles_and_graphics_are_filled_in() {
        let mut show = sample();
        let text = |show: &Show, n: usize| {
            let Some(InputSource::Title { title }) = show.input(InputId(4)).map(|i| &i.source)
            else {
                panic!("not a title");
            };
            let mut texts = title.items.iter().filter_map(|item| match item {
                TitleItem::Text { text, .. } => Some(text.clone()),
                _ => None,
            });
            (texts.nth(n).unwrap(), title.timer.length_ms)
        };
        run(&mut show, "SetText Input=4&SelectedIndex=0&Value=Home team");
        run(
            &mut show,
            "SetText Input=4&SelectedName=text2.Text&Value=%2b%3d3",
        );
        run(&mut show, "SetText Input=4&SelectedName=Text2&Value=-%3d1");
        run(&mut show, "SetCountdown Input=4&Value=00:10:00");
        assert_eq!(text(&show, 0), ("Home team".into(), 600_000));
        assert_eq!(text(&show, 1).0, "2");
        run(&mut show, "PauseCountdown Input=4");
        assert!(show.timers()[0].running);
        run(&mut show, "PauseCountdown Input=4");
        assert!(!show.timers()[0].running);
        run(&mut show, "SetText Input=5&SelectedName=Home.Text&Value=7");
        let InputSource::Graphic { graphic } = &show.input(InputId(5)).unwrap().source else {
            panic!("not a graphic");
        };
        assert_eq!(graphic.data["home"], "7");
        for refused in [
            "SetText Input=4&SelectedIndex=40&Value=x",
            "SetText Input=1&Value=x",
            "SetCountdown Input=4&Value=1:2:3:4",
            "SetCountdown Input=4&Value=99999999:00:00",
        ] {
            assert!(ask(&show, refused).is_err(), "{refused}");
        }
    }

    #[test]
    fn files_without_a_folder_go_to_the_videos_folder() {
        let mut show = sample();
        let start = ask(&show, "StartStopRecording");
        let Ok([Action::StartRecording { path, .. }]) = start.as_deref() else {
            panic!("no recording");
        };
        assert!(path.starts_with("/videos") && path.extension().unwrap() == "mp4");
        run(&mut show, "StartRecording");
        assert_eq!(
            ask(&show, "StartStopRecording"),
            Ok(vec![Action::StopRecording])
        );
        let snapshot = Action::Snapshot {
            path: Path::new("/videos").join("now.png"),
        };
        assert_eq!(ask(&show, "Snapshot Value=now.png"), Ok(vec![snapshot]));
        for (input, path) in [(InputId(1), "one.mp4"), (InputId(3), "three.mp4")] {
            show.apply(Action::StartInputRecording {
                input,
                path: path.into(),
                codec: Codec::default(),
            })
            .unwrap();
        }
        let stop = |input| Action::StopInputRecording {
            input: InputId(input),
        };
        assert_eq!(ask(&show, "StopMultiCorder"), Ok(vec![stop(1), stop(3)]));
        let name = "Open".into();
        assert_eq!(
            ask(&show, "ScriptStart Value=Open"),
            Ok(vec![Action::RunTrigger { name }])
        );
    }

    #[test]
    fn scripts_are_started_and_stopped() {
        let mut show = sample();
        for name in ["Open", "Close"] {
            let script = Script {
                name: name.into(),
                language: ScriptLanguage::Lua,
                code: String::new(),
            };
            show.apply(Action::SetScript { script }).unwrap();
        }
        let running = |show: &Show| {
            let names = ["Open", "Close"];
            names.map(|name| show.script_run(name).is_some_and(|run| run.running))
        };
        run(&mut show, "ScriptStart Value=Open");
        run(&mut show, "ScriptStart Value=Close");
        assert_eq!(running(&show), [true, true]);
        run(&mut show, "ScriptStop Value=Close");
        assert_eq!(running(&show), [true, false]);
        run(&mut show, "ScriptStart Value=Close");
        run(&mut show, "ScriptStopAll");
        assert_eq!(running(&show), [false, false]);
        assert_eq!(ask(&show, "ScriptStopAll"), Ok(vec![]));
    }
}
